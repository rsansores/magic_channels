//! Each provider against a local HTTP server standing in for it: the request
//! it makes, and what each kind of answer is.

#![cfg(any(feature = "zoho", feature = "meta", feature = "mattermost"))]

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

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

/// A server that answers one request, one connection each, with each of
/// `answers` in turn — a status and a body, where `{url}` is the server's
/// own address — and hands back each request it read.
async fn serve(answers: &[(u16, &'static str)]) -> (String, mpsc::UnboundedReceiver<Request>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let answers: Vec<(u16, String)> = answers
        .iter()
        .map(|(status, body)| (*status, body.replace("{url}", &url)))
        .collect();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        for (status, body) in answers {
            let (mut socket, _) = listener.accept().await.unwrap();
            let request = read(&mut socket).await;
            let answer = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(answer.as_bytes()).await.unwrap();
            let _ = tx.send(request);
        }
    });
    (url, rx)
}

async fn read(socket: &mut TcpStream) -> Request {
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
    Request {
        line,
        headers,
        body: serde_json::from_slice(&raw[head_end..]).unwrap_or(serde_json::Value::Null),
    }
}

#[cfg(feature = "zoho")]
mod zoho {
    use super::*;
    use magic_channels::zoho::{ZohoMail, ZohoWhatsApp};
    use magic_channels::{
        Body, Mailer, Message, Refusal, RefusalKind, SendError, SettingsCheck, Template, WhatsApp,
    };
    use serde_json::json;

    const MISSING_FIELD: &str = include_str!("fixtures/zoho/check_missing_field.json");
    const INVALID_KEY: &str = include_str!("fixtures/zoho/check_invalid_key.json");
    const UNVERIFIED: &str = include_str!("fixtures/zoho/check_sender_unverified.json");
    const SEND_UNVERIFIED: &str = include_str!("fixtures/zoho/send_sender_unverified.json");
    const SEND_UNAPPROVED: &str = include_str!("fixtures/zoho/send_account_unapproved.json");

    fn mailer(url: String) -> ZohoMail {
        ZohoMail::builder("k3y", "notices@example.com")
            .url(url)
            .build()
            .unwrap()
    }

    #[tokio::test]
    async fn a_key_zoho_takes_is_answered_a_missing_field_and_nothing_goes() {
        let (url, mut seen) = serve(&[(400, MISSING_FIELD)]).await;
        let mailer = ZohoMail::builder("k3y", "notices@example.com")
            .from_name("Notices")
            .url(url)
            .build()
            .unwrap();
        mailer.check().await.unwrap();
        let request = seen.recv().await.unwrap();
        assert_eq!(request.line, "POST /v1.1/email HTTP/1.1");
        assert_eq!(request.header("authorization"), Some("Zoho-enczapikey k3y"));
        assert_eq!(
            request.body,
            json!({ "from": { "address": "notices@example.com", "name": "Notices" } })
        );

        let (url, mut seen) = serve(&[(400, MISSING_FIELD)]).await;
        let whatsapp = ZohoWhatsApp::builder("k3y", "+15550142")
            .url(url)
            .build()
            .unwrap();
        whatsapp.check().await.unwrap();
        let request = seen.recv().await.unwrap();
        assert_eq!(request.line, "POST /v1.1/whatsapp HTTP/1.1");
        assert_eq!(request.body, json!({ "from": "+15550142" }));
    }

    /// Any objection past the key means Zoho took it, whichever field it
    /// names first.
    #[tokio::test]
    async fn any_objection_of_zohos_past_the_key_takes_the_key() {
        let invalid = r#"{"error":{"code":"TM_3004","message":"Invalid request"}}"#;
        let (url, _seen) = serve(&[(422, invalid)]).await;
        mailer(url).check().await.unwrap();
    }

    #[tokio::test]
    async fn a_key_or_a_sender_zoho_denies_is_refused_in_its_words() {
        for (status, answer, words, kind) in [
            (
                401,
                INVALID_KEY,
                "Invalid API Token found",
                RefusalKind::KeyUnknown,
            ),
            (
                400,
                UNVERIFIED,
                "Sender address domain not verified",
                RefusalKind::SenderNotVerified,
            ),
        ] {
            let (url, _seen) = serve(&[(status, answer)]).await;
            let err = mailer(url).check().await.unwrap_err();
            let refusal = err.refusal().expect("refused");
            assert!(refusal.said.contains(words), "{err:?}");
            assert_eq!(refusal.kind, kind);
            assert!(!err.is_transient());
        }
    }

    /// A send always checks the sender: a sender Zoho has not verified for
    /// the key's agent, or an account it has not approved, refuses the mail,
    /// and the refusal says which, in Zoho's words.
    #[tokio::test]
    async fn a_mail_zoho_refuses_says_what_it_refused() {
        for (answer, kind, said) in [
            (
                SEND_UNVERIFIED,
                RefusalKind::SenderNotVerified,
                "HTTP 401 Unauthorized: Sender address not verified (SM_111)",
            ),
            (
                SEND_UNAPPROVED,
                RefusalKind::AccountNotApproved,
                "HTTP 401 Unauthorized: Account not yet approved (SM_128)",
            ),
        ] {
            let (url, _seen) = serve(&[(401, answer)]).await;
            let mail = Message::new("ana@example.com", Body::text("Hi").subject("Hi"));
            let err = mailer(url).send(&mail).await.unwrap_err();
            assert_eq!(err.refusal(), Some(&Refusal::new(kind, said)), "{err:?}");
            assert!(!err.is_transient());
        }
    }

    /// A URL that is not Zoho's answers in no shape of Zoho's: no check
    /// passes on it.
    #[tokio::test]
    async fn an_answer_not_in_zohos_shape_is_refused() {
        let (url, _seen) = serve(&[(404, "<html>Not Found</html>")]).await;
        let err = mailer(url).check().await.unwrap_err();
        assert!(matches!(err, SendError::Refused(_)), "{err:?}");
    }

    /// Zoho's answer is the verdict: one that stalls before its body is
    /// read is no answer, never a refusal.
    #[tokio::test]
    async fn an_objection_that_stalls_halfway_is_a_timeout_not_a_refusal() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            read(&mut socket).await;
            let head = "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: 1000\r\n\r\n{\"error\":";
            socket.write_all(head.as_bytes()).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        });
        let mailer = ZohoMail::builder("k3y", "notices@example.com")
            .url(url)
            .timeout(std::time::Duration::from_millis(300))
            .build()
            .unwrap();
        assert_eq!(mailer.check().await.unwrap_err(), SendError::Timeout);
    }

    #[tokio::test]
    async fn zoho_failing_during_a_check_is_transient_not_a_refusal() {
        let (url, _seen) = serve(&[(503, MISSING_FIELD)]).await;
        let whatsapp = ZohoWhatsApp::builder("k3y", "+15550142")
            .url(url)
            .build()
            .unwrap();
        let err = whatsapp.check().await.unwrap_err();
        assert!(matches!(err, SendError::Failed(_)) && err.is_transient());
    }

    #[tokio::test]
    async fn a_mail_is_posted_with_the_agent_key() {
        let (url, mut seen) = serve(&[(201, "{}")]).await;
        let mailer = ZohoMail::builder("k3y", "notices@example.com")
            .url(format!("{url}/"))
            .build()
            .unwrap();
        let message = Message::new("ana@example.com", Body::text("Hi").subject("Hello"));
        mailer.send(&message).await.unwrap();
        let request = seen.recv().await.unwrap();
        assert_eq!(request.line, "POST /v1.1/email HTTP/1.1");
        assert_eq!(request.header("authorization"), Some("Zoho-enczapikey k3y"));
        assert_eq!(request.body["subject"], "Hello");
    }

    #[tokio::test]
    async fn a_whatsapp_template_is_posted_and_a_busy_provider_is_transient() {
        let (url, mut seen) = serve(&[(429, r#"{"message":"slow down"}"#)]).await;
        let whatsapp = ZohoWhatsApp::builder("k3y", "+15550142")
            .url(url)
            .build()
            .unwrap();
        let message =
            Message::new("+15550100", Template::new("hello").uses(["name"])).with("name", "Ana");
        let err = whatsapp.send(&message).await.unwrap_err();
        assert!(matches!(&err, SendError::Failed(said) if said.contains("slow down")));
        assert!(err.is_transient());
        let request = seen.recv().await.unwrap();
        assert_eq!(request.line, "POST /v1.1/whatsapp HTTP/1.1");
        assert_eq!(request.body["merge_info"], json!({ "name": "Ana" }));
    }
}

#[cfg(feature = "meta")]
mod meta {
    use super::*;
    use magic_channels::meta::MetaWhatsApp;
    use magic_channels::{
        Message, NewTemplate, Refusal, RefusalKind, SendError, SettingsCheck, Template,
        TemplateCatalog, WhatsApp,
    };

    fn sender(url: String, account: Option<&str>) -> MetaWhatsApp {
        let builder = MetaWhatsApp::builder("t0ken", "1055").graph_url(url);
        match account {
            Some(account) => builder.business_account(account),
            None => builder,
        }
        .build()
        .unwrap()
    }

    #[tokio::test]
    async fn a_check_reads_the_phone_number_by_bearer() {
        let (url, mut seen) = serve(&[(200, r#"{"id":"1055"}"#)]).await;
        sender(url, None).check().await.unwrap();
        let request = seen.recv().await.unwrap();
        assert_eq!(request.line, "GET /1055?fields=id HTTP/1.1");
        assert_eq!(request.header("authorization"), Some("Bearer t0ken"));
    }

    #[tokio::test]
    async fn given_an_account_a_check_finds_the_number_among_its_numbers() {
        let first =
            r#"{"data":[{"id":"1001"}],"paging":{"next":"{url}/77/phone_numbers?after=x"}}"#;
        let last = r#"{"data":[{"id":"1055"}]}"#;
        let (url, mut seen) = serve(&[(200, first), (200, last)]).await;
        sender(url, Some("77")).check().await.unwrap();
        assert_eq!(
            seen.recv().await.unwrap().line,
            "GET /77/phone_numbers?fields=id&limit=100 HTTP/1.1"
        );
        let second = seen.recv().await.unwrap();
        assert_eq!(second.line, "GET /77/phone_numbers?after=x HTTP/1.1");
        assert_eq!(second.header("authorization"), Some("Bearer t0ken"));
    }

    #[tokio::test]
    async fn a_number_not_the_accounts_is_refused() {
        let (url, _seen) = serve(&[(200, r#"{"data":[{"id":"1001"}]}"#)]).await;
        assert_eq!(
            sender(url, Some("77")).check().await.unwrap_err(),
            SendError::Refused(Refusal::other(
                "the phone number 1055 is not one of the business account 77's"
            ))
        );
    }

    #[tokio::test]
    async fn a_token_meta_does_not_take_is_refused_a_meta_failing_is_transient() {
        let expired = r#"{"error":{"message":"Error validating access token: Session has expired","type":"OAuthException","code":190}}"#;
        let (url, _seen) = serve(&[(401, expired)]).await;
        let err = sender(url, None).check().await.unwrap_err();
        assert!(
            matches!(&err, SendError::Refused(refusal) if refusal.said.contains("Session has expired")),
            "{err:?}"
        );
        assert_eq!(err.refusal().map(|r| r.kind), Some(RefusalKind::KeyUnknown));

        let foreign = r#"{"error":{"message":"Unsupported get request. Object with ID '77' does not exist, cannot be loaded due to missing permissions, or does not support this operation.","type":"GraphMethodException","code":100}}"#;
        let (url, _seen) = serve(&[(400, foreign)]).await;
        assert!(matches!(
            sender(url, Some("77")).check().await.unwrap_err(),
            SendError::Refused(_)
        ));

        let limited = r#"{"error":{"message":"(#80007) Rate limit issues","code":80007}}"#;
        for (status, answer) in [(500, "{}"), (400, limited)] {
            let (url, _seen) = serve(&[(status, answer)]).await;
            let err = sender(url, None).check().await.unwrap_err();
            assert!(
                matches!(err, SendError::Failed(_)) && err.is_transient(),
                "{err:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_template_is_sent_from_the_phone_number_by_bearer() {
        let (url, mut seen) = serve(&[(200, r#"{"messages":[{"id":"wamid"}]}"#)]).await;
        let whatsapp = MetaWhatsApp::builder("t0ken", "1055")
            .graph_url(url)
            .build()
            .unwrap();
        let message = Message::new("+15550100", Template::new("hello").language("en_US"));
        whatsapp.send(&message).await.unwrap();
        let request = seen.recv().await.unwrap();
        assert_eq!(request.line, "POST /1055/messages HTTP/1.1");
        assert_eq!(request.header("authorization"), Some("Bearer t0ken"));
        assert_eq!(request.body["to"], "15550100");
    }

    #[tokio::test]
    async fn a_refusal_is_told_in_metas_words_and_is_not_transient() {
        let (url, _seen) = serve(&[(400, r#"{"error":{"message":"(#132001) Template name does not exist","error_user_msg":"No such template"}}"#)])
        .await;
        let whatsapp = MetaWhatsApp::builder("t0ken", "1055")
            .graph_url(url)
            .build()
            .unwrap();
        let message = Message::new("+15550100", Template::new("nope").language("en_US"));
        let err = whatsapp.send(&message).await.unwrap_err();
        assert_eq!(
            err,
            SendError::Refused(Refusal::other("HTTP 400 Bad Request: No such template"))
        );
        assert!(!err.is_transient());
    }

    #[tokio::test]
    async fn the_catalogue_reads_and_creates_the_accounts_templates() {
        let (url, mut seen) = serve(&[(200, r#"{"data":[{"id":"9","name":"hello","language":"en_US","status":"APPROVED","category":"UTILITY","components":[{"type":"BODY","text":"Hi {{name}}"}],"rejected_reason":"NONE"}]}"#)])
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
            .recv()
            .await
            .unwrap()
            .line
            .starts_with("GET /77/message_templates?"));

        let (url, mut seen) = serve(&[(200, r#"{"id":"10","status":"PENDING"}"#)]).await;
        let catalog = MetaWhatsApp::builder("t0ken", "1055")
            .business_account("77")
            .graph_url(url)
            .build()
            .unwrap();
        let created = catalog
            .create(NewTemplate::new("bye", "en_US", "Bye {{name}}.").example("name", "Ana"))
            .await
            .unwrap();
        assert_eq!(
            (created.id.as_str(), created.status.as_str()),
            ("10", "PENDING")
        );
        assert_eq!(seen.recv().await.unwrap().body["name"], "bye");
    }
}

#[cfg(feature = "meta")]
mod meta_paging {
    use super::*;
    use magic_channels::meta::MetaWhatsApp;
    use magic_channels::{Refusal, SendError, TemplateCatalog};

    const PAGE: &str = r#"{"data":[{"id":"1","name":"a","language":"en_US","status":"APPROVED"}],"paging":{"next":"{url}/77/message_templates?after=x"}}"#;
    const LAST: &str = r#"{"data":[{"id":"2","name":"b","language":"en_US","status":"APPROVED"}]}"#;

    fn catalog(url: String) -> MetaWhatsApp {
        MetaWhatsApp::builder("t0ken", "1055")
            .business_account("77")
            .graph_url(url)
            .build()
            .unwrap()
    }

    #[tokio::test]
    async fn the_listing_follows_the_next_page_until_there_is_none() {
        let (url, mut seen) = serve(&[(200, PAGE), (200, LAST)]).await;
        let names: Vec<String> = catalog(url)
            .list()
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert_eq!(names, vec!["a", "b"]);
        seen.recv().await.unwrap();
        let second = seen.recv().await.unwrap();
        assert_eq!(second.line, "GET /77/message_templates?after=x HTTP/1.1");
        assert_eq!(second.header("authorization"), Some("Bearer t0ken"));
    }

    /// Meta answers, then stalls halfway through the body: the read timing
    /// out is a timeout like any other, never worth asking again.
    #[tokio::test]
    async fn an_answer_that_stalls_halfway_is_a_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            read(&mut socket).await;
            let head = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 1000\r\n\r\n{\"data\":[";
            socket.write_all(head.as_bytes()).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        });
        let catalog = MetaWhatsApp::builder("t0ken", "1055")
            .business_account("77")
            .graph_url(url)
            .timeout(std::time::Duration::from_millis(300))
            .build()
            .unwrap();
        let err = catalog.list().await.unwrap_err();
        assert_eq!(err, SendError::Timeout);
        assert!(!err.is_transient());
    }

    #[tokio::test]
    async fn a_next_page_on_another_host_is_refused_not_followed() {
        let away =
            r#"{"data":[],"paging":{"next":"http://198.51.100.7/77/message_templates?after=x"}}"#;
        let (url, _seen) = serve(&[(200, away)]).await;
        let err = catalog(url).list().await.unwrap_err();
        assert!(matches!(err, SendError::Refused(_)), "{err:?}");
    }

    #[tokio::test]
    async fn a_listing_that_never_ends_is_refused_not_cut_short() {
        let (url, _seen) = serve(&[(200, PAGE); 100]).await;
        let err = catalog(url).list().await.unwrap_err();
        assert_eq!(
            err,
            SendError::Refused(Refusal::other(
                "the template listing did not end within 100 pages"
            ))
        );
    }
}

#[cfg(feature = "mattermost")]
mod mattermost {
    use super::*;
    use magic_channels::mattermost::Mattermost;
    use magic_channels::{Body, Chat, Message, SendError, SettingsCheck};

    #[tokio::test]
    async fn a_check_reads_the_bot_itself_and_a_token_unknown_is_refused() {
        let (url, mut seen) = serve(&[(200, r#"{"id":"bot"}"#), (401, "{}")]).await;
        let chat = Mattermost::builder("b0t", url).build().unwrap();
        chat.check().await.unwrap();
        let request = seen.recv().await.unwrap();
        assert_eq!(request.line, "GET /api/v4/users/me HTTP/1.1");
        assert_eq!(request.header("authorization"), Some("Bearer b0t"));
        let err = chat.check().await.unwrap_err();
        assert!(matches!(err, SendError::Refused(_)), "{err:?}");
    }

    #[tokio::test]
    async fn a_redirect_is_refused_not_followed() {
        let (url, mut seen) = serve(&[(301, "{}")]).await;
        let chat = Mattermost::builder("b0t", url).build().unwrap();
        let err = chat
            .post(&Message::new("ch1", Body::text("hi")))
            .await
            .unwrap_err();
        assert!(matches!(err, SendError::Refused(_)), "{err:?}");
        seen.recv().await.unwrap();
        assert!(seen.try_recv().is_err());
    }

    #[tokio::test]
    async fn a_post_goes_to_the_channel_as_the_bot() {
        let (url, mut seen) = serve(&[(201, "{}")]).await;
        let chat = Mattermost::builder("b0t", url).build().unwrap();
        chat.post(&Message::new("ch1", Body::text("hi")))
            .await
            .unwrap();
        let request = seen.recv().await.unwrap();
        assert_eq!(request.line, "POST /api/v4/posts HTTP/1.1");
        assert_eq!(request.header("authorization"), Some("Bearer b0t"));
        assert_eq!(request.body["channel_id"], "ch1");
    }

    #[tokio::test]
    async fn a_server_failing_is_transient() {
        let (url, _seen) = serve(&[(503, "down")]).await;
        let chat = Mattermost::builder("b0t", url).build().unwrap();
        let err = chat
            .post(&Message::new("ch1", Body::text("hi")))
            .await
            .unwrap_err();
        assert!(matches!(err, SendError::Failed(_)) && err.is_transient());
    }
}
