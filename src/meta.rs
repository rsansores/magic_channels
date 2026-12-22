//! Meta's WhatsApp Cloud API: `POST /{phone-number-id}/messages`, and the
//! business account's templates at `/{business-account-id}/message_templates`;
//! bearer-authorised. The app's webhook, read by [`MetaWebhook`], tells how
//! messages fared and brings the ones people send in.
//!
//! A template submitted for approval is refused before Meta is asked when it
//! breaks one of Meta's rules [`check_template`] reads — its name, a variable
//! at either end of its body — as [`SendError::Invalid`].
//!
//! A refusal whose error code is `190`, a token Meta does not know or that
//! expired, is [`RefusalKind::KeyUnknown`]; any other is
//! [`RefusalKind::Other`].
//!
//! ```no_run
//! use magic_channels::meta::MetaWhatsApp;
//! use magic_channels::{Message, Template, WhatsApp};
//!
//! # async fn run() -> Result<(), magic_channels::SendError> {
//! let whatsapp = MetaWhatsApp::builder("<access token>", "<phone number id>").build()?;
//! let message = Message::new(
//!     "+15550100",
//!     Template::new("order_ready").language("en_US").uses(["order"]),
//! )
//! .with("order", "A-1042");
//! whatsapp.send(&message).await?;
//! # Ok(())
//! # }
//! ```

mod webhook;

pub use webhook::{MetaWebhook, MetaWebhookBuilder, SIGNATURE_HEADER};

use crate::http::{
    answered, base_url, client, exchange, plain, refused_as, required, start_of, transport, Secret,
};
use crate::message::variable_at_edge;
use crate::{
    Content, Message, NewTemplate, RefusalKind, RemoteTemplate, SendError, SettingsCheck, Template,
    TemplateCatalog, WhatsApp, DEFAULT_TIMEOUT,
};
use async_trait::async_trait;
use reqwest::header::{HeaderValue, AUTHORIZATION};
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

/// The Graph API the WhatsApp Cloud API is reached through unless told. Meta
/// retires a Graph version about two years after it ships: a caller pins the
/// one it has tested with [`MetaWhatsAppBuilder::graph_url`].
pub const DEFAULT_GRAPH_URL: &str = "https://graph.facebook.com/v24.0";

/// The most pages of a listing — templates, phone numbers — read, a hundred
/// entries each: far more than an account holds, so the bound only keeps a
/// cursor that loops from holding the caller.
const MOST_PAGES: usize = 100;

/// Meta's codes for a refusal that is no refusal: Meta down or overloaded
/// (2, 131016, 133004), or a rate limit reached (4, 80007, 130429, 131056) —
/// answered with a 4xx, they are [`SendError::Failed`] like a 5xx or a 429.
/// From the Cloud API's error codes, retrieved 2026-12-07.
const TRANSIENT: [i64; 7] = [2, 4, 80007, 130429, 131016, 131056, 133004];

/// Meta's code for an access token it does not take: unknown, expired or
/// revoked (`OAuthException`).
const TOKEN_REFUSED: i64 = 190;

/// The longest `biz_opaque_callback_data` Meta keeps.
const MOST_REFERENCE: usize = 512;

/// The longest template name Meta takes.
const MOST_NAME: usize = 512;

/// A rule of Meta's a template submitted for approval breaks: what
/// [`check_template`] finds, and what [`MetaWhatsApp`]'s
/// [`create`](TemplateCatalog::create) refuses as [`SendError::Invalid`],
/// in these words, before Meta is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
pub enum TemplateRule {
    /// Its name is not 1 to 512 of lowercase ASCII letters, digits and
    /// underscores.
    #[error("Meta takes a template name of 1 to 512 lowercase letters, digits and underscores")]
    Name,
    /// Its body, trimmed, starts or ends with a variable, as
    /// [`variables_of`](crate::variables_of) reads one.
    #[error("Meta takes no variable at the start or the end of a template's body")]
    VariableAtEdge,
}

/// The first of Meta's rules `template` breaks, its name's before its
/// body's, or `Ok` when it breaks none of them: what an application asks
/// before it keeps a template it will submit, to name the field at fault.
/// Meta has rules this does not read (how many variables for how many
/// words, a body's length); those it refuses itself.
///
/// ```
/// use magic_channels::meta::{check_template, TemplateRule};
/// use magic_channels::NewTemplate;
///
/// let ready = NewTemplate::new("order_ready", "en_US", "Order {{order}} is ready.");
/// assert_eq!(check_template(&ready), Ok(()));
/// let named = NewTemplate::new("Order ready", "en_US", "Order {{order}} is ready.");
/// assert_eq!(check_template(&named), Err(TemplateRule::Name));
/// let edge = NewTemplate::new("order_ready", "en_US", "Ready: {{order}}");
/// assert_eq!(check_template(&edge), Err(TemplateRule::VariableAtEdge));
/// ```
pub fn check_template(template: &NewTemplate) -> Result<(), TemplateRule> {
    let name = &template.name;
    let name_fits = (1..=MOST_NAME).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !name_fits {
        return Err(TemplateRule::Name);
    }
    if variable_at_edge(&template.body) {
        return Err(TemplateRule::VariableAtEdge);
    }
    Ok(())
}

/// WhatsApp through Meta's Cloud API: a [`WhatsApp`], and the
/// [`TemplateCatalog`] of its business account when it is given one.
#[derive(Debug, Clone)]
pub struct MetaWhatsApp {
    http: reqwest::Client,
    graph_url: String,
    authorization: HeaderValue,
    phone_number_id: String,
    business_account_id: Option<String>,
}

/// How a [`MetaWhatsApp`] is made.
#[derive(Debug)]
pub struct MetaWhatsAppBuilder {
    token: Secret,
    phone_number_id: String,
    business_account_id: Option<String>,
    graph_url: String,
    timeout: Duration,
}

impl MetaWhatsApp {
    /// A sender from the phone number `phone_number_id` with the access
    /// `token`, at [`DEFAULT_GRAPH_URL`] and [`DEFAULT_TIMEOUT`] unless told.
    pub fn builder(
        token: impl Into<String>,
        phone_number_id: impl Into<String>,
    ) -> MetaWhatsAppBuilder {
        MetaWhatsAppBuilder {
            token: Secret::new(token.into()),
            phone_number_id: phone_number_id.into(),
            business_account_id: None,
            graph_url: DEFAULT_GRAPH_URL.into(),
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

impl MetaWhatsAppBuilder {
    /// The WhatsApp Business Account whose templates the
    /// [`TemplateCatalog`] lists and creates.
    pub fn business_account(mut self, id: impl Into<String>) -> Self {
        self.business_account_id = Some(id.into());
        self
    }

    /// The Graph API, with its version (`https://graph.facebook.com/v24.0`).
    pub fn graph_url(mut self, url: impl Into<String>) -> Self {
        self.graph_url = url.into();
        self
    }

    /// How long a request waits for Meta before it gives up.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The sender, or [`SendError::NotConfigured`] naming what it lacks.
    pub fn build(self) -> Result<MetaWhatsApp, SendError> {
        Ok(MetaWhatsApp {
            http: client(self.timeout)?,
            graph_url: base_url(self.graph_url, "the Graph API URL")?,
            authorization: self
                .token
                .authorization("Bearer", "the WhatsApp access token")?,
            phone_number_id: required(self.phone_number_id, "the WhatsApp phone number id")?,
            business_account_id: self
                .business_account_id
                .map(|id| required(id, "the WhatsApp Business Account"))
                .transpose()?,
        })
    }
}

impl MetaWhatsApp {
    fn account(&self) -> Result<&str, SendError> {
        self.business_account_id.as_deref().ok_or_else(|| {
            SendError::NotConfigured("the WhatsApp Business Account is not set".into())
        })
    }

    /// `next`, a page Meta points to, when it is on the Graph API's own
    /// scheme, host and port.
    fn same_host(&self, next: String, what: &str) -> Result<String, SendError> {
        let origin = |url: &str| reqwest::Url::parse(url).map(|u| u.origin()).ok();
        match (origin(&next), origin(&self.graph_url)) {
            (Some(theirs), Some(ours)) if theirs == ours => Ok(next),
            _ => Err(SendError::refused(
                RefusalKind::Other,
                format!("Meta pointed the next page of the {what} listing away from the Graph API"),
            )),
        }
    }

    /// Every entry of the listing at `url`, page after page. A listing that
    /// does not end within [`MOST_PAGES`], or whose next page is not on the
    /// Graph API's host, is [`SendError::Refused`]: never a partial list,
    /// and never the token sent elsewhere.
    async fn listing<T: DeserializeOwned>(
        &self,
        mut url: String,
        what: &str,
    ) -> Result<Vec<T>, SendError> {
        let mut all = Vec::new();
        for _ in 0..MOST_PAGES {
            let page: Page<T> = self
                .exchange(self.http.get(&url))
                .await?
                .json()
                .await
                .map_err(transport)?;
            all.extend(page.data);
            match page.paging.and_then(|p| p.next) {
                None => return Ok(all),
                Some(next) => url = self.same_host(next, what)?,
            }
        }
        Err(SendError::refused(
            RefusalKind::Other,
            format!("the {what} listing did not end within {MOST_PAGES} pages"),
        ))
    }

    async fn exchange(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, SendError> {
        exchange(
            request.header(AUTHORIZATION, self.authorization.clone()),
            refusal,
        )
        .await
    }
}

#[async_trait]
impl WhatsApp for MetaWhatsApp {
    /// Sends the message's template, each variable it uses given by name
    /// (or by position, for a template whose variables are numbers); or its
    /// body as text, which Meta delivers only inside a conversation the
    /// recipient opened in the last 24 hours.
    async fn send(&self, message: &Message) -> Result<(), SendError> {
        let body = send_body(message)?;
        let url = format!("{}/{}/messages", self.graph_url, self.phone_number_id);
        self.exchange(self.http.post(url).json(&body))
            .await
            .map(drop)
    }
}

#[async_trait]
impl SettingsCheck for MetaWhatsApp {
    /// Reads the phone number with the token, `GET /{phone-number-id}`; or,
    /// when the sender has a business account, the account's phone numbers,
    /// `GET /{business-account-id}/phone_numbers`, and refuses the settings
    /// when the sender's number is not among them — its templates would be
    /// another account's. Meta refuses a token it does not know, one
    /// expired, or one not granted the number or the account:
    /// [`SendError::Refused`]. The token must be allowed to read what the
    /// check reads.
    async fn check(&self) -> Result<(), SendError> {
        let Some(account) = &self.business_account_id else {
            let number = format!("{}/{}?fields=id", self.graph_url, self.phone_number_id);
            return self.exchange(self.http.get(number)).await.map(drop);
        };
        let url = format!(
            "{}/{account}/phone_numbers?fields=id&limit=100",
            self.graph_url
        );
        let numbers: Vec<Id> = self.listing(url, "phone number").await?;
        if numbers.iter().any(|n| n.id == self.phone_number_id) {
            Ok(())
        } else {
            Err(SendError::refused(
                RefusalKind::Other,
                format!(
                    "the phone number {} is not one of the business account {account}'s",
                    self.phone_number_id
                ),
            ))
        }
    }
}

#[async_trait]
impl TemplateCatalog for MetaWhatsApp {
    /// Every template of the business account, page after page. A listing
    /// that does not end within a hundred pages, or whose next page is not on
    /// the Graph API's host, is [`SendError::Refused`]: never a partial list,
    /// and never the token sent elsewhere.
    async fn list(&self) -> Result<Vec<RemoteTemplate>, SendError> {
        let url = format!(
            "{}/{}/message_templates?fields=id,name,language,status,category,components,rejected_reason&limit=100",
            self.graph_url,
            self.account()?
        );
        let rows: Vec<TemplateRow> = self.listing(url, "template").await?;
        Ok(rows.into_iter().map(TemplateRow::remote).collect())
    }

    /// Submits `template`, with named variables, to the business account
    /// for approval; one that breaks a rule [`check_template`] reads is
    /// [`SendError::Invalid`], and Meta is not asked.
    async fn create(&self, template: NewTemplate) -> Result<RemoteTemplate, SendError> {
        let url = format!("{}/{}/message_templates", self.graph_url, self.account()?);
        check_template(&template).map_err(|rule| SendError::Invalid(rule.to_string()))?;
        let created: Created = self
            .exchange(self.http.post(url).json(&create_body(&template)))
            .await?
            .json()
            .await
            .map_err(transport)?;
        Ok(RemoteTemplate {
            id: created.id,
            name: template.name,
            language: template.language,
            status: created.status.unwrap_or_else(|| "PENDING".into()),
            category: created.category,
            body: template.body,
            rejected_reason: None,
        })
    }
}

/// The request that sends `message`.
fn send_body(message: &Message) -> Result<Value, SendError> {
    let to = message.recipient()?.trim_start_matches('+');
    let mut body = match &message.content {
        Content::Template(template) => json!({
            "messaging_product": "whatsapp",
            "to": to,
            "type": "template",
            "template": template_part(template, message)?,
        }),
        Content::Body(body) => json!({
            "messaging_product": "whatsapp",
            "to": to,
            "type": "text",
            "text": { "body": body.render(&message.variables)?.text },
        }),
    };
    if let Some(reference) = message.reference_within(MOST_REFERENCE)? {
        body["biz_opaque_callback_data"] = json!(reference);
    }
    Ok(body)
}

fn template_part(template: &Template, message: &Message) -> Result<Value, SendError> {
    let language = template
        .language
        .as_deref()
        .ok_or_else(|| SendError::Invalid("a Meta template needs a language".into()))?;
    let mut values = message.values_for(template)?;
    let positional = !values.is_empty()
        && values
            .iter()
            .all(|(name, _)| name.chars().all(|c| c.is_ascii_digit()));
    if positional {
        values.sort_by_key(|(name, _)| name.parse::<u32>().unwrap_or(u32::MAX));
    }
    let parameters: Vec<Value> = values
        .into_iter()
        .map(|(name, text)| {
            if positional {
                json!({ "type": "text", "text": text })
            } else {
                json!({ "type": "text", "parameter_name": name, "text": text })
            }
        })
        .collect();
    let components = if parameters.is_empty() {
        json!([])
    } else {
        json!([{ "type": "body", "parameters": parameters }])
    };
    Ok(json!({
        "name": template.name,
        "language": { "code": language },
        "components": components,
    }))
}

fn create_body(template: &NewTemplate) -> Value {
    let mut body = json!({ "type": "BODY", "text": template.body });
    if !template.examples.is_empty() {
        let named: Vec<_> = template
            .examples
            .iter()
            .map(|(name, example)| json!({ "param_name": name, "example": example }))
            .collect();
        body["example"] = json!({ "body_text_named_params": named });
    }
    json!({
        "name": template.name,
        "language": template.language,
        "category": template.category.word(),
        "parameter_format": "NAMED",
        "components": [body],
    })
}

/// Meta's answer `body`, with `status`, told apart: [`SendError::Failed`]
/// for a code in [`TRANSIENT`], else by its status; in Meta's words — the
/// message it writes for a person when it has one, else its technical one,
/// else the start of the body.
fn refusal(status: StatusCode, body: &str) -> SendError {
    let Ok(ErrorAnswer { error }) = serde_json::from_str::<ErrorAnswer>(body) else {
        return plain(status, body);
    };
    let transient = error.code.is_some_and(|code| TRANSIENT.contains(&code));
    let said = error
        .error_user_msg
        .or(error.message)
        .unwrap_or_else(|| start_of(body));
    if transient {
        SendError::Failed(answered(status, &said))
    } else {
        refused_as(status, kind_of(error.code), &said)
    }
}

/// What Meta refused, read from its error's code: [`TOKEN_REFUSED`] a token
/// it does not know or that expired.
fn kind_of(code: Option<i64>) -> RefusalKind {
    match code {
        Some(TOKEN_REFUSED) => RefusalKind::KeyUnknown,
        _ => RefusalKind::Other,
    }
}

#[derive(Deserialize)]
struct ErrorAnswer {
    error: RefusalBody,
}

#[derive(Deserialize)]
struct RefusalBody {
    code: Option<i64>,
    message: Option<String>,
    error_user_msg: Option<String>,
}

#[derive(Deserialize)]
struct Page<T> {
    #[serde(default = "Vec::new")]
    data: Vec<T>,
    paging: Option<Paging>,
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

#[derive(Deserialize)]
struct Paging {
    next: Option<String>,
}

#[derive(Deserialize)]
struct TemplateRow {
    id: String,
    name: String,
    language: String,
    status: String,
    category: Option<String>,
    #[serde(default)]
    components: Vec<Component>,
    rejected_reason: Option<String>,
}

#[derive(Deserialize)]
struct Component {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
}

impl TemplateRow {
    fn remote(self) -> RemoteTemplate {
        let body = self
            .components
            .into_iter()
            .find(|c| c.kind.eq_ignore_ascii_case("BODY"))
            .and_then(|c| c.text)
            .unwrap_or_default();
        RemoteTemplate {
            id: self.id,
            name: self.name,
            language: self.language,
            status: self.status,
            category: self.category,
            body,
            // Meta says `NONE` for a template it did not reject.
            rejected_reason: self.rejected_reason.filter(|r| r != "NONE"),
        }
    }
}

#[derive(Deserialize)]
struct Created {
    id: String,
    status: Option<String>,
    category: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Body;

    fn order(template: Template) -> Message {
        Message::new("+15550100", template)
            .with("order", "A-1042")
            .with("name", "Ana")
            .with("item", "Widgets")
            .with("date", "2026-12-10")
            .with("date_label", "pickup date")
    }

    #[test]
    fn a_send_names_each_variable_its_template_uses() {
        let template = Template::new("order_ready")
            .language("en_US")
            .uses(["date", "order"]);
        let body = send_body(&order(template)).unwrap();
        assert_eq!(body["to"], "15550100");
        let params = &body["template"]["components"][0]["parameters"];
        assert_eq!(params[0]["parameter_name"], "date");
        assert_eq!(params[0]["text"], "2026-12-10");
        assert_eq!(params[1]["parameter_name"], "order");
        assert_eq!(params.as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn a_template_without_variables_is_sent_without_parameters() {
        let body = send_body(&order(Template::new("hello").language("en_US"))).unwrap();
        assert_eq!(body["template"]["components"], json!([]));
    }

    #[test]
    fn a_positional_template_is_sent_in_order_without_names() {
        let message = Message::new(
            "+15550100",
            Template::new("t").language("en_US").uses(["2", "1"]),
        )
        .with("1", "first")
        .with("2", "second");
        let body = send_body(&message).unwrap();
        assert_eq!(
            body["template"]["components"][0]["parameters"],
            json!([{ "type": "text", "text": "first" }, { "type": "text", "text": "second" }])
        );
    }

    #[test]
    fn a_template_without_a_language_or_a_value_is_invalid() {
        let no_language = order(Template::new("t"));
        assert!(matches!(
            send_body(&no_language),
            Err(SendError::Invalid(_))
        ));
        let unfilled = order(Template::new("t").language("en_US").uses(["code"]));
        assert_eq!(
            send_body(&unfilled).unwrap_err(),
            SendError::Invalid("no value for `code`".into())
        );
    }

    #[test]
    fn a_reference_goes_as_the_callback_data_up_to_512_characters() {
        let message = Message::new("+15550100", Body::text("Hi")).reference("order-42");
        assert_eq!(
            send_body(&message).unwrap()["biz_opaque_callback_data"],
            "order-42"
        );
        let long = Message::new("+15550100", Body::text("Hi")).reference("x".repeat(513));
        assert!(matches!(send_body(&long), Err(SendError::Invalid(_))));
        let none = Message::new("+15550100", Body::text("Hi"));
        assert!(send_body(&none)
            .unwrap()
            .get("biz_opaque_callback_data")
            .is_none());
    }

    #[test]
    fn a_body_is_sent_as_rendered_text() {
        let message = Message::new("+15550100", Body::text("Hi {{name}}")).with("name", "Ana");
        let body = send_body(&message).unwrap();
        assert_eq!(body["type"], "text");
        assert_eq!(body["text"]["body"], "Hi Ana");
    }

    #[test]
    fn a_new_template_is_a_named_utility_with_its_examples() {
        let body = create_body(
            &NewTemplate::new("order_ready", "en_US", "Order {{order}} is ready")
                .example("order", "A-1042"),
        );
        assert_eq!(body["category"], "UTILITY");
        assert_eq!(body["parameter_format"], "NAMED");
        assert_eq!(
            body["components"][0]["example"]["body_text_named_params"][0]["param_name"],
            "order"
        );
    }

    #[test]
    fn a_template_row_reads_its_body_and_drops_a_rejection_of_none() {
        let row: TemplateRow = serde_json::from_value(json!({
            "id": "1", "name": "n", "language": "en_US", "status": "APPROVED",
            "components": [{ "type": "HEADER", "text": "h" }, { "type": "BODY", "text": "b {{x}}" }],
            "rejected_reason": "NONE",
        }))
        .unwrap();
        let remote = row.remote();
        assert_eq!(remote.body, "b {{x}}");
        assert_eq!(remote.rejected_reason, None);
    }

    #[test]
    fn a_rate_limit_or_meta_down_answered_with_a_4xx_is_transient() {
        let limited = r#"{"error":{"message":"(#130429) Rate limit hit","code":130429}}"#;
        let err = refusal(StatusCode::BAD_REQUEST, limited);
        assert_eq!(
            err,
            SendError::Failed("HTTP 400 Bad Request: (#130429) Rate limit hit".into())
        );
        assert!(err.is_transient());
        let unknown = r#"{"error":{"message":"Template name does not exist","code":132001}}"#;
        assert!(matches!(
            refusal(StatusCode::BAD_REQUEST, unknown),
            SendError::Refused(_)
        ));
        assert!(matches!(
            refusal(StatusCode::BAD_GATEWAY, "<html>"),
            SendError::Failed(said) if said == "HTTP 502 Bad Gateway: <html>"
        ));
    }

    fn new(name: &str, body: &str) -> NewTemplate {
        NewTemplate::new(name, "en_US", body)
    }

    #[test]
    fn a_name_is_lowercase_letters_digits_and_underscores_up_to_512() {
        for name in ["notice", "subscription_notice", "order_2", "_", "9"] {
            assert_eq!(check_template(&new(name, "Hi.")), Ok(()), "{name}");
        }
        assert_eq!(check_template(&new(&"a".repeat(512), "Hi.")), Ok(()));
        for name in [
            "",
            "Notice",
            "subscription notice",
            " notice",
            "notice-x",
            "café",
            "NOTICE",
            &"a".repeat(513),
        ] {
            assert_eq!(
                check_template(&new(name, "Hi.")),
                Err(TemplateRule::Name),
                "{name}"
            );
        }
    }

    #[test]
    fn a_body_has_no_variable_at_either_end() {
        for body in [
            "Notice of {{notice}}.",
            "Notice: {{date}} pending",
            "Hi.",
            "",
            "{ x }",
            "}} first",
            "last {{",
            "{{ not closed, then text.",
            "Total 5}}",
            "Order {{id}}}",
        ] {
            assert_eq!(check_template(&new("notice", body)), Ok(()), "{body}");
        }
        for body in [
            "{{notice}} pending.",
            "Notice: {{date}}",
            "  {{notice}} pending",
            "Notice: {{date}}\n",
            "{{1}}",
            "{{a}}{{b}}",
        ] {
            assert_eq!(
                check_template(&new("notice", body)),
                Err(TemplateRule::VariableAtEdge),
                "{body}"
            );
        }
        assert_eq!(
            check_template(&new("Notice", "{{notice}}")),
            Err(TemplateRule::Name),
            "the name first"
        );
    }

    #[tokio::test]
    async fn a_template_breaking_a_rule_is_invalid_and_meta_is_not_asked() {
        // Nothing listens on the port: asking Meta would be `Unreachable`.
        let meta = MetaWhatsApp::builder("token", "1")
            .business_account("2")
            .graph_url("http://127.0.0.1:9")
            .build()
            .unwrap();
        assert_eq!(
            meta.create(new("Notice", "Notice of {{notice}}.")).await,
            Err(SendError::Invalid(
                "Meta takes a template name of 1 to 512 lowercase letters, digits and underscores"
                    .into()
            ))
        );
        assert_eq!(
            meta.create(new("notice", "{{notice}} pending.")).await,
            Err(SendError::Invalid(
                "Meta takes no variable at the start or the end of a template's body".into()
            ))
        );
        assert!(matches!(
            meta.create(new("notice", "Notice of {{notice}}.")).await,
            Err(SendError::Unreachable(_))
        ));
    }

    #[tokio::test]
    async fn a_catalogue_without_a_business_account_is_not_configured() {
        let meta = MetaWhatsApp::builder("token", "1").build().unwrap();
        assert_eq!(
            meta.list().await.unwrap_err(),
            SendError::NotConfigured("the WhatsApp Business Account is not set".into())
        );
    }
}
