//! Each provider against a local HTTP server standing in for it: the request
//! it makes, and what each kind of answer is.

#![cfg(any(feature = "zoho", feature = "meta", feature = "mattermost"))]

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

/// A request as the server read it.
#[derive(Debug)]
struct Request {
    line: String,
    headers: Vec<(String, String)>,
    body: serde_json::Value,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A server that answers one request with `status` and `body`, and hands
/// back the request.
async fn server(status: u16, body: &'static str) -> (String, oneshot::Receiver<Request>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        let (head_end, length) = loop {
            let n = socket.read(&mut buf).await.unwrap();
            raw.extend_from_slice(&buf[..n]);
            if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&raw[..end]).to_string();
                let length = head
                    .lines()
                    .find_map(|l| {
                        let (n, v) = l.split_once(':')?;
                        n.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                break (end + 4, length);
            }
        };
        while raw.len() < head_end + length {
            let n = socket.read(&mut buf).await.unwrap();
            raw.extend_from_slice(&buf[..n]);
        }
        let head = String::from_utf8_lossy(&raw[..head_end - 4]).to_string();
        let mut lines = head.lines();
        let line = lines.next().unwrap_or_default().to_string();
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(n, v)| (n.trim().to_string(), v.trim().to_string()))
            .collect();
        let sent = serde_json::from_slice(&raw[head_end..]).unwrap_or(serde_json::Value::Null);
        let answer = format!(
            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(answer.as_bytes()).await.unwrap();
        let _ = tx.send(Request {
            line,
            headers,
            body: sent,
        });
    });
    (url, rx)
}

#[cfg(feature = "zoho")]
mod zoho {
    use super::*;
    use magic_channels::zoho::{ZohoMail, ZohoWhatsApp};
    use magic_channels::{Body, Mailer, Message, SendError, Template, WhatsApp};
    use serde_json::json;

    #[tokio::test]
    async fn a_mail_is_posted_with_the_agent_key() {
        let (url, seen) = server(201, "{}").await;
        let mailer = ZohoMail::builder("k3y", "notices@example.com")
            .url(format!("{url}/"))
            .build()
            .unwrap();
        let message = Message::new("ana@example.com", Body::text("Hi").subject("Hello"));
        mailer.send(&message).await.unwrap();
        let request = seen.await.unwrap();
        assert_eq!(request.line, "POST /v1.1/email HTTP/1.1");
        assert_eq!(request.header("authorization"), Some("Zoho-enczapikey k3y"));
        assert_eq!(request.body["subject"], "Hello");
    }

    #[tokio::test]
    async fn a_whatsapp_template_is_posted_and_a_busy_provider_is_transient() {
        let (url, seen) = server(429, r#"{"message":"slow down"}"#).await;
        let whatsapp = ZohoWhatsApp::builder("k3y", "+15550142")
            .url(url)
            .build()
            .unwrap();
        let message =
            Message::new("+15550100", Template::new("hello").uses(["name"])).with("name", "Ana");
        let err = whatsapp.send(&message).await.unwrap_err();
        assert!(matches!(&err, SendError::Failed(said) if said.contains("slow down")));
        assert!(err.is_transient());
        let request = seen.await.unwrap();
        assert_eq!(request.line, "POST /v1.1/whatsapp HTTP/1.1");
        assert_eq!(request.body["merge_info"], json!({ "name": "Ana" }));
    }
}

#[cfg(feature = "meta")]
mod meta {
    use super::*;
    use magic_channels::meta::MetaWhatsApp;
    use magic_channels::{Message, NewTemplate, SendError, Template, TemplateCatalog, WhatsApp};

    #[tokio::test]
    async fn a_template_is_sent_from_the_phone_number_by_bearer() {
        let (url, seen) = server(200, r#"{"messages":[{"id":"wamid"}]}"#).await;
        let whatsapp = MetaWhatsApp::builder("t0ken", "1055")
            .graph_url(url)
            .build()
            .unwrap();
        let message = Message::new("+15550100", Template::new("hello").language("en_US"));
        whatsapp.send(&message).await.unwrap();
        let request = seen.await.unwrap();
        assert_eq!(request.line, "POST /1055/messages HTTP/1.1");
        assert_eq!(request.header("authorization"), Some("Bearer t0ken"));
        assert_eq!(request.body["to"], "15550100");
    }

    #[tokio::test]
    async fn a_refusal_is_told_in_metas_words_and_is_not_transient() {
        let (url, _seen) = server(
            400,
            r#"{"error":{"message":"(#132001) Template name does not exist","error_user_msg":"No such template"}}"#,
        )
        .await;
        let whatsapp = MetaWhatsApp::builder("t0ken", "1055")
            .graph_url(url)
            .build()
            .unwrap();
        let message = Message::new("+15550100", Template::new("nope").language("en_US"));
        let err = whatsapp.send(&message).await.unwrap_err();
        assert_eq!(
            err,
            SendError::Refused("HTTP 400 Bad Request: No such template".into())
        );
        assert!(!err.is_transient());
    }

    #[tokio::test]
    async fn the_catalogue_reads_and_creates_the_accounts_templates() {
        let (url, seen) = server(
            200,
            r#"{"data":[{"id":"9","name":"hello","language":"en_US","status":"APPROVED","category":"UTILITY","components":[{"type":"BODY","text":"Hi {{name}}"}],"rejected_reason":"NONE"}]}"#,
        )
        .await;
        let catalog = MetaWhatsApp::builder("t0ken", "1055")
            .business_account("77")
            .graph_url(url)
            .build()
            .unwrap();
        let templates = catalog.list().await.unwrap();
        assert_eq!(templates.len(), 1);
        assert_eq!(templates[0].template().variables, vec!["name"]);
        assert!(seen
            .await
            .unwrap()
            .line
            .starts_with("GET /77/message_templates?"));

        let (url, seen) = server(200, r#"{"id":"10","status":"PENDING"}"#).await;
        let catalog = MetaWhatsApp::builder("t0ken", "1055")
            .business_account("77")
            .graph_url(url)
            .build()
            .unwrap();
        let created = catalog
            .create(NewTemplate::new("bye", "en_US", "Bye {{name}}").example("name", "Ana"))
            .await
            .unwrap();
        assert_eq!(
            (created.id.as_str(), created.status.as_str()),
            ("10", "PENDING")
        );
        assert_eq!(seen.await.unwrap().body["name"], "bye");
    }
}

#[cfg(feature = "mattermost")]
mod mattermost {
    use super::*;
    use magic_channels::mattermost::Mattermost;
    use magic_channels::{Body, Chat, Message, SendError};

    #[tokio::test]
    async fn a_post_goes_to_the_channel_as_the_bot() {
        let (url, seen) = server(201, "{}").await;
        let chat = Mattermost::builder(url, "b0t").build().unwrap();
        chat.post(&Message::new("ch1", Body::text("hi")))
            .await
            .unwrap();
        let request = seen.await.unwrap();
        assert_eq!(request.line, "POST /api/v4/posts HTTP/1.1");
        assert_eq!(request.header("authorization"), Some("Bearer b0t"));
        assert_eq!(request.body["channel_id"], "ch1");
    }

    #[tokio::test]
    async fn a_server_failing_is_transient() {
        let (url, _seen) = server(503, "down").await;
        let chat = Mattermost::builder(url, "b0t").build().unwrap();
        let err = chat
            .post(&Message::new("ch1", Body::text("hi")))
            .await
            .unwrap_err();
        assert!(matches!(err, SendError::Failed(_)) && err.is_transient());
    }
}
