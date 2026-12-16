//! Zoho: email through ZeptoMail or Zoho CPaaS, at `POST {url}/v1.1/email`,
//! and WhatsApp through Zoho CPaaS, at `POST {url}/v1.1/whatsapp`; both
//! authorised with `Authorization: Zoho-enczapikey <key>`, one key and one
//! host per channel. How they fared comes back through the agent's webhook,
//! read by [`ZohoWebhook`].
//!
//! A refusal says its [`RefusalKind`] from the code in Zoho's details:
//! `SERR_157` a key Zoho does not know ([`RefusalKind::KeyUnknown`]),
//! `SM_111` a sender whose domain the agent has not verified
//! ([`RefusalKind::SenderNotVerified`]), `SM_128` an account Zoho has not
//! approved yet ([`RefusalKind::AccountNotApproved`]); any other is
//! [`RefusalKind::Other`].
//!
//! ```no_run
//! use magic_channels::zoho::ZohoMail;
//! use magic_channels::{Body, Mailer, Message};
//!
//! # async fn run() -> Result<(), magic_channels::SendError> {
//! let mailer = ZohoMail::builder("<the agent's API key>", "notices@example.com")
//!     .from_name("Example notices")
//!     .build()?;
//! let message = Message::new(
//!     "ana@example.com",
//!     Body::text("Hello {{name}}").subject("Welcome"),
//! )
//! .with("name", "Ana");
//! mailer.send(&message).await?;
//! # Ok(())
//! # }
//! ```

mod webhook;

pub use webhook::{ZohoWebhook, ZohoWebhookBuilder, DEFAULT_TOLERANCE, SIGNATURE_HEADER};

use crate::http::{
    answer, base_url, client, exchange, plain, refused_as, required, start_of, Answer, Secret,
};
use crate::{
    Content, Mailer, Message, RefusalKind, SendError, SettingsCheck, Template, WhatsApp,
    DEFAULT_TIMEOUT,
};
use async_trait::async_trait;
use reqwest::header::{HeaderValue, AUTHORIZATION};
use reqwest::StatusCode;
use serde_json::{json, Value};
use std::time::Duration;

/// Where Zoho takes email and WhatsApp unless told: Zoho CPaaS, US data
/// center. ZeptoMail is `https://api.zeptomail.com`; another data center has
/// its own host.
pub const DEFAULT_URL: &str = "https://cpaas.zoho.com";

const SCHEME: &str = "Zoho-enczapikey";

/// Zoho's code for a request it denies access to: a key it does not know
/// (`SERR_157`), a sender whose domain the agent has not verified
/// (`SM_111`), an account not yet approved (`SM_128`).
const ACCESS_DENIED: &str = "TM_4001";

/// The longest `client_reference` Zoho keeps.
const MOST_REFERENCE: usize = 100;

/// Email through Zoho: a [`Mailer`].
#[derive(Debug, Clone)]
pub struct ZohoMail {
    http: reqwest::Client,
    url: String,
    authorization: HeaderValue,
    from: String,
    from_name: Option<String>,
}

/// How a [`ZohoMail`] is made.
#[derive(Debug)]
pub struct ZohoMailBuilder {
    key: Secret,
    from: String,
    from_name: Option<String>,
    url: String,
    timeout: Duration,
}

impl ZohoMail {
    /// A mailer sending from the address `from` with the email agent's
    /// `api_key`, at [`DEFAULT_URL`] and [`DEFAULT_TIMEOUT`] unless told.
    pub fn builder(api_key: impl Into<String>, from: impl Into<String>) -> ZohoMailBuilder {
        ZohoMailBuilder {
            key: Secret::new(api_key.into()),
            from: from.into(),
            from_name: None,
            url: DEFAULT_URL.into(),
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

impl ZohoMailBuilder {
    /// The name the mail is from, beside its address.
    pub fn from_name(mut self, name: impl Into<String>) -> Self {
        self.from_name = Some(name.into());
        self
    }

    /// Where Zoho takes email: Zoho CPaaS or the ZeptoMail API, of the data
    /// center the key belongs to.
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }

    /// How long a send waits for Zoho before it gives up.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The mailer, or [`SendError::NotConfigured`] naming what it lacks.
    pub fn build(self) -> Result<ZohoMail, SendError> {
        Ok(ZohoMail {
            http: client(self.timeout)?,
            url: base_url(self.url, "the Zoho email URL")?,
            authorization: self.key.authorization(SCHEME, "the Zoho email API key")?,
            from: required(self.from, "the email sender")?,
            from_name: self.from_name,
        })
    }
}

#[async_trait]
impl Mailer for ZohoMail {
    async fn send(&self, message: &Message) -> Result<(), SendError> {
        let body = mail_body(&self.from, self.from_name.as_deref(), message)?;
        post(
            &self.http,
            &format!("{}/v1.1/email", self.url),
            &self.authorization,
            body,
        )
        .await
    }
}

#[async_trait]
impl SettingsCheck for ZohoMail {
    /// Posts a mail with a sender and nothing else — no recipient, no
    /// subject — where a mail goes, which Zoho cannot send. Zoho's sending
    /// key has no read it may make, and Zoho checks the key before the
    /// request, so its answer tells the key apart:
    ///
    /// - a 401 or a 403, or a 4xx denying access (`TM_4001`: the key, or the
    ///   sender when Zoho checks it before the missing recipient), is
    ///   [`SendError::Refused`];
    /// - any other 4xx in Zoho's shape (`TM_3201`, a field missing, is the
    ///   one expected) means Zoho took the key, and is `Ok`;
    /// - a 4xx not in Zoho's shape is no answer of Zoho's — a URL that is not
    ///   Zoho's — and is [`SendError::Refused`];
    /// - a 5xx or a 429 is [`SendError::Failed`].
    ///
    /// The key is checked; the sender only if Zoho checks it before the
    /// missing recipient.
    async fn check(&self) -> Result<(), SendError> {
        probe(
            &self.http,
            &format!("{}/v1.1/email", self.url),
            &self.authorization,
            json!({ "from": sender(&self.from, self.from_name.as_deref()) }),
        )
        .await
    }
}

/// WhatsApp through Zoho CPaaS, from an approved template: a [`WhatsApp`].
#[derive(Debug, Clone)]
pub struct ZohoWhatsApp {
    http: reqwest::Client,
    url: String,
    authorization: HeaderValue,
    from: String,
}

/// How a [`ZohoWhatsApp`] is made.
#[derive(Debug)]
pub struct ZohoWhatsAppBuilder {
    key: Secret,
    from: String,
    url: String,
    timeout: Duration,
}

impl ZohoWhatsApp {
    /// A sender from the WhatsApp number `from` with the WhatsApp agent's
    /// `api_key`, at [`DEFAULT_URL`] and [`DEFAULT_TIMEOUT`] unless told.
    pub fn builder(api_key: impl Into<String>, from: impl Into<String>) -> ZohoWhatsAppBuilder {
        ZohoWhatsAppBuilder {
            key: Secret::new(api_key.into()),
            from: from.into(),
            url: DEFAULT_URL.into(),
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

impl ZohoWhatsAppBuilder {
    /// Where Zoho CPaaS takes WhatsApp, by data center.
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }

    /// How long a send waits for Zoho before it gives up.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The sender, or [`SendError::NotConfigured`] naming what it lacks.
    pub fn build(self) -> Result<ZohoWhatsApp, SendError> {
        Ok(ZohoWhatsApp {
            http: client(self.timeout)?,
            url: base_url(self.url, "the Zoho WhatsApp URL")?,
            authorization: self
                .key
                .authorization(SCHEME, "the Zoho WhatsApp API key")?,
            from: required(self.from, "the WhatsApp sender")?,
        })
    }
}

#[async_trait]
impl WhatsApp for ZohoWhatsApp {
    /// Sends the message's template, each variable it uses in the merge info
    /// by name. A template named by its key — a UUID in its hyphenated form,
    /// `d0109d00-b191-11f1-95b1-aaa8828ce996`, as Zoho writes keys — goes as
    /// `template_key`, any other name as `template_alias`. Zoho CPaaS sends
    /// templates only: a body is [`SendError::Invalid`].
    async fn send(&self, message: &Message) -> Result<(), SendError> {
        let Content::Template(template) = &message.content else {
            return Err(SendError::Invalid(
                "Zoho CPaaS sends WhatsApp templates only".into(),
            ));
        };
        let body = whatsapp_body(&self.from, template, message)?;
        post(
            &self.http,
            &format!("{}/v1.1/whatsapp", self.url),
            &self.authorization,
            body,
        )
        .await
    }
}

#[async_trait]
impl SettingsCheck for ZohoWhatsApp {
    /// Posts a message with a sender and nothing else — no recipient, no
    /// template — where a message goes, and reads Zoho's answer as
    /// [`ZohoMail`'s check](ZohoMail::check) does. Nothing is sent.
    async fn check(&self) -> Result<(), SendError> {
        probe(
            &self.http,
            &format!("{}/v1.1/whatsapp", self.url),
            &self.authorization,
            json!({ "from": self.from }),
        )
        .await
    }
}

/// Posts `body`, a request with no recipient, and reads Zoho's answer as
/// [`ZohoMail::check`] says.
async fn probe(
    http: &reqwest::Client,
    url: &str,
    authorization: &HeaderValue,
    body: Value,
) -> Result<(), SendError> {
    let request = http
        .post(url)
        .header(AUTHORIZATION, authorization.clone())
        .json(&body);
    match answer(request).await? {
        Answer::Success(_) => Ok(()),
        Answer::Other(status, body) => {
            // The body is the verdict: one that cannot be read is no answer.
            let body = body?;
            let objection = status.is_client_error()
                && !matches!(status.as_u16(), 401 | 403 | 429)
                && objects_past_the_key(&body);
            if objection {
                Ok(())
            } else {
                Err(refusal(status, &body))
            }
        }
    }
}

/// Whether `body` is Zoho's objection to a request whose key it took: an
/// error in Zoho's shape, `{"error":{"code":"TM_3201",…}}`, whose code is
/// not [`ACCESS_DENIED`].
fn objects_past_the_key(body: &str) -> bool {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|answer| {
            let code = answer.pointer("/error/code")?.as_str()?;
            Some(code != ACCESS_DENIED)
        })
        .unwrap_or(false)
}

async fn post(
    http: &reqwest::Client,
    url: &str,
    authorization: &HeaderValue,
    body: Value,
) -> Result<(), SendError> {
    let request = http
        .post(url)
        .header(AUTHORIZATION, authorization.clone())
        .json(&body);
    exchange(request, refusal).await.map(drop)
}

/// Zoho's non-2xx answer told apart as every provider's is ([`refused_as`]): a
/// refusal of the kind its details' code says, in Zoho's words — each
/// detail's message and code, else its error's message; an answer not in
/// Zoho's shape is [`plain`].
fn refusal(status: StatusCode, body: &str) -> SendError {
    let Ok(answer) = serde_json::from_str::<Value>(body) else {
        return plain(status, body);
    };
    let details: Vec<(&str, &str)> = answer
        .pointer("/error/details")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|detail| {
            let field = |name| detail.get(name).and_then(Value::as_str).unwrap_or("");
            (field("code"), field("message"))
        })
        .collect();
    let said = details
        .iter()
        .filter_map(|&(code, message)| match (code, message) {
            ("", "") => None,
            (code, "") => Some(code.to_owned()),
            ("", message) => Some(message.to_owned()),
            (code, message) => Some(format!("{message} ({code})")),
        })
        .collect::<Vec<_>>()
        .join("; ");
    let said = Some(said)
        .filter(|said| !said.is_empty())
        .or_else(|| {
            answer
                .pointer("/error/message")?
                .as_str()
                .map(str::to_owned)
        })
        .unwrap_or_else(|| start_of(body));
    let kind = details
        .iter()
        .find_map(|(code, _)| kind_of(code))
        .unwrap_or(RefusalKind::Other);
    refused_as(status, kind, &said)
}

/// What Zoho refused, by the code of one of its answer's details,
/// `{"error":{"code":"TM_4001","details":[{"code":"SM_111",…}]}}`.
fn kind_of(code: &str) -> Option<RefusalKind> {
    match code {
        "SERR_157" => Some(RefusalKind::KeyUnknown),
        "SM_111" => Some(RefusalKind::SenderNotVerified),
        "SM_128" => Some(RefusalKind::AccountNotApproved),
        _ => None,
    }
}

fn mail_body(from: &str, from_name: Option<&str>, message: &Message) -> Result<Value, SendError> {
    let Content::Body(body) = &message.content else {
        return Err(SendError::Invalid(
            "a Zoho mail is a body, not a template".into(),
        ));
    };
    let body = body.render(&message.variables)?;
    let subject = body
        .subject
        .ok_or_else(|| SendError::Invalid("a mail needs a subject".into()))?;
    let mut mail = json!({
        "from": sender(from, from_name),
        "to": [{ "email_address": { "address": message.recipient()? } }],
        "subject": subject,
        "textbody": body.text,
    });
    if let Some(html) = body.html {
        mail["htmlbody"] = json!(html);
    }
    if let Some(reference) = message.reference_within(MOST_REFERENCE)? {
        mail["client_reference"] = json!(reference);
    }
    Ok(mail)
}

/// The sender of a mail: its address, and its name when it has one.
fn sender(from: &str, from_name: Option<&str>) -> Value {
    let mut sender = json!({ "address": from });
    if let Some(name) = from_name {
        sender["name"] = json!(name);
    }
    sender
}

fn whatsapp_body(from: &str, template: &Template, message: &Message) -> Result<Value, SendError> {
    let merge_info: serde_json::Map<String, Value> = message
        .values_for(template)?
        .into_iter()
        .map(|(name, value)| (name, Value::String(value)))
        .collect();
    let by = if is_key(&template.name) {
        "template_key"
    } else {
        "template_alias"
    };
    let mut body = json!({
        "from": from,
        "to": message.recipient()?,
        by: template.name,
        "merge_info": merge_info,
    });
    if let Some(reference) = message.reference_within(MOST_REFERENCE)? {
        body["client_reference"] = json!(reference);
    }
    Ok(body)
}

/// Whether `name` is a template key: a UUID, hyphenated (8-4-4-4-12 hex).
fn is_key(name: &str) -> bool {
    name.len() == 36
        && name.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Body;

    fn order(template: &str) -> Message {
        Message::new("+15550100", Template::new(template).uses(["name", "date"]))
            .with("order", "A-1042")
            .with("name", "Ana")
            .with("item", "Widgets")
            .with("date", "2026-12-15")
            .with("date_label", "pickup date")
    }

    #[test]
    fn a_template_goes_by_key_or_by_alias_with_its_variables_by_name() {
        let message = order("d0109d00-b191-11f1-95b1-aaa8828ce996");
        let Content::Template(template) = &message.content else {
            unreachable!()
        };
        let by_key = whatsapp_body("+15550142", template, &message).unwrap();
        assert_eq!(
            by_key["template_key"],
            "d0109d00-b191-11f1-95b1-aaa8828ce996"
        );
        assert_eq!(
            by_key["merge_info"],
            json!({ "name": "Ana", "date": "2026-12-15" })
        );
        let message = order("order_ready");
        let Content::Template(template) = &message.content else {
            unreachable!()
        };
        let by_alias = whatsapp_body("+15550142", template, &message).unwrap();
        assert_eq!(by_alias["template_alias"], "order_ready");
        assert!(by_alias.get("template_key").is_none());
    }

    #[test]
    fn only_a_hyphenated_uuid_is_a_key() {
        assert!(is_key("d0109d00-b191-11f1-95b1-aaa8828ce996"));
        assert!(is_key("D0109D00-B191-11F1-95B1-AAA8828CE996"));
        for alias in [
            "d0109d00b19111f195b1aaa8828ce996",
            "{d0109d00-b191-11f1-95b1-aaa8828ce996}",
            "urn:uuid:d0109d00-b191-11f1-95b1-aaa8828ce996",
            "d0109d00-b191-11f1-95b1-aaa8828ce99g",
            "order_ready",
        ] {
            assert!(!is_key(alias), "{alias}");
        }
    }

    #[test]
    fn a_template_variable_the_message_lacks_is_refused_before_sending() {
        let message = Message::new("+15550100", Template::new("t").uses(["date"]));
        let Content::Template(template) = &message.content else {
            unreachable!()
        };
        let err = whatsapp_body("+15550142", template, &message).unwrap_err();
        assert_eq!(err, SendError::Invalid("no value for `date`".into()));
    }

    #[test]
    fn a_mail_is_its_rendered_body_from_the_sender() {
        let message = Message::new(
            "ana@example.com",
            Body::text("Hi {{name}}")
                .subject("For {{name}}")
                .html("<b>{{name}}</b>"),
        )
        .with("name", "Ana");
        let mail = mail_body("notices@example.com", Some("Notices"), &message).unwrap();
        assert_eq!(
            mail,
            json!({
                "from": { "address": "notices@example.com", "name": "Notices" },
                "to": [{ "email_address": { "address": "ana@example.com" } }],
                "subject": "For Ana",
                "textbody": "Hi Ana",
                "htmlbody": "<b>Ana</b>",
            })
        );
    }

    #[test]
    fn a_reference_goes_as_the_client_reference_up_to_a_hundred_characters() {
        let mail = Message::new("ana@example.com", Body::text("Hi").subject("Hi")).reference("r-1");
        assert_eq!(
            mail_body("a@example.com", None, &mail).unwrap()["client_reference"],
            "r-1"
        );
        let message = order("order_ready").reference("é".repeat(100));
        let Content::Template(template) = &message.content else {
            unreachable!()
        };
        assert!(whatsapp_body("+15550142", template, &message).is_ok());
        let message = order("order_ready").reference("x".repeat(101));
        assert_eq!(
            whatsapp_body("+15550142", template, &message).unwrap_err(),
            SendError::Invalid("a reference is at most 100 characters".into())
        );
        let blank = Message::new("ana@example.com", Body::text("Hi").subject("Hi")).reference(" ");
        assert_eq!(
            mail_body("a@example.com", None, &blank).unwrap_err(),
            SendError::Invalid("a reference cannot be blank".into())
        );
        let unreferenced = Message::new("ana@example.com", Body::text("Hi").subject("Hi"));
        assert!(mail_body("a@example.com", None, &unreferenced)
            .unwrap()
            .get("client_reference")
            .is_none());
    }

    #[test]
    fn a_mail_without_a_subject_or_as_a_template_is_invalid() {
        let no_subject = Message::new("ana@example.com", Body::text("Hi"));
        assert!(matches!(
            mail_body("a@example.com", None, &no_subject),
            Err(SendError::Invalid(_))
        ));
        let template = Message::new("ana@example.com", Template::new("t"));
        assert!(matches!(
            mail_body("a@example.com", None, &template),
            Err(SendError::Invalid(_))
        ));
    }

    #[test]
    fn only_an_error_in_zohos_shape_other_than_access_denied_objects_past_the_key() {
        assert!(objects_past_the_key(
            r#"{"error":{"code":"TM_3201","details":[]}}"#
        ));
        assert!(!objects_past_the_key(
            r#"{"error":{"code":"TM_4001","details":[]}}"#
        ));
        assert!(!objects_past_the_key(
            r#"{"error":{"details":[{"code":"TM_3201"}]}}"#
        ));
        assert!(!objects_past_the_key("<html>Not Found</html>"));
    }

    #[test]
    fn a_refusal_says_the_kind_its_details_code_names() {
        let denied = |code: &str| {
            format!(r#"{{"error":{{"code":"TM_4001","details":[{{"code":"{code}"}}]}}}}"#)
        };
        for (code, kind) in [
            ("SERR_157", RefusalKind::KeyUnknown),
            ("SM_111", RefusalKind::SenderNotVerified),
            ("SM_128", RefusalKind::AccountNotApproved),
            ("SM_999", RefusalKind::Other),
        ] {
            let err = refusal(StatusCode::UNAUTHORIZED, &denied(code));
            assert_eq!(err.refusal().map(|r| r.kind), Some(kind), "{code}");
            assert!(err.to_string().contains(code), "{err}");
        }
        let refused = refusal(
            StatusCode::UNAUTHORIZED,
            r#"{"error":{"code":"TM_4001","details":[{"code":"SM_111","message":"Sender address not verified"}],"message":"Access Denied"}}"#,
        );
        assert_eq!(
            refused.refusal().map(|r| r.said.as_str()),
            Some("HTTP 401 Unauthorized: Sender address not verified (SM_111)")
        );
        let general = refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            r#"{"error":{"code":"TM_3004","message":"Invalid request"}}"#,
        );
        assert_eq!(
            general.refusal().map(|r| r.said.as_str()),
            Some("HTTP 422 Unprocessable Entity: Invalid request")
        );
        let unshaped = refusal(StatusCode::NOT_FOUND, "<html>Not Found</html>");
        assert_eq!(unshaped.refusal().map(|r| r.kind), Some(RefusalKind::Other));
        assert!(matches!(
            refusal(StatusCode::SERVICE_UNAVAILABLE, &denied("SM_111")),
            SendError::Failed(_)
        ));
    }

    #[test]
    fn a_provider_lacking_a_secret_or_a_sender_is_not_built() {
        let err = ZohoMail::builder("", "a@example.com").build().unwrap_err();
        assert_eq!(
            err,
            SendError::NotConfigured("the Zoho email API key is not set".into())
        );
        let err = ZohoWhatsApp::builder("key", " ").build().unwrap_err();
        assert_eq!(
            err,
            SendError::NotConfigured("the WhatsApp sender is not set".into())
        );
        let builder = ZohoMail::builder("s3cr3t", "a@example.com");
        assert!(!format!("{builder:?}").contains("s3cr3t"));
        let mailer = builder.build().unwrap();
        assert!(!format!("{mailer:?}").contains("s3cr3t"));
    }
}
