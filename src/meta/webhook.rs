use crate::signature::{bounded, Key};
use crate::{
    Attachment, AttachmentKind, DeliveryStatus, DeliveryUpdate, DeliveryWebhook, InboundMessage,
    InboundWebhook, Webhook, WebhookError, DEFAULT_MAX_BODY,
};
use serde::Deserialize;
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;

/// The header Meta signs a webhook request in: `sha256=` and the hex
/// HMAC-SHA256 of the body under the app secret.
pub const SIGNATURE_HEADER: &str = "X-Hub-Signature-256";

/// The webhook of a Meta app subscribed to its WhatsApp Business Account's
/// `messages`: a [`DeliveryWebhook`] and an [`InboundWebhook`], and the
/// answer to Meta's subscription check.
///
/// ```
/// use magic_channels::meta::MetaWebhook;
/// use magic_channels::{InboundWebhook, Webhook};
///
/// # fn run(signature: Option<&str>, body: &[u8]) -> Result<(), magic_channels::WebhookError> {
/// let webhook = MetaWebhook::builder("<app secret>")
///     .verify_token("<verify token>")
///     .build()?;
/// // `signature` is the request's `webhook.signature_header()`, `body` its raw bytes.
/// for message in webhook.parse_inbound(signature, body)? {
///     println!("{} says {:?}", message.from, message.text);
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct MetaWebhook {
    app_secret: Key,
    verify_token: Option<Key>,
    max_body: usize,
}

/// How a [`MetaWebhook`] is made.
pub struct MetaWebhookBuilder {
    app_secret: String,
    verify_token: Option<String>,
    max_body: usize,
}

impl fmt::Debug for MetaWebhookBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MetaWebhookBuilder")
            .field("max_body", &self.max_body)
            .finish_non_exhaustive()
    }
}

impl MetaWebhook {
    /// A webhook checking requests against the app's `app_secret`, reading
    /// bodies of up to [`DEFAULT_MAX_BODY`] unless told.
    pub fn builder(app_secret: impl Into<String>) -> MetaWebhookBuilder {
        MetaWebhookBuilder {
            app_secret: app_secret.into(),
            verify_token: None,
            max_body: DEFAULT_MAX_BODY,
        }
    }

    /// The answer to Meta's subscription check, a `GET` with `hub.mode`,
    /// `hub.verify_token` and `hub.challenge` in its query: the challenge,
    /// for the receiver to answer with `200`, when the mode is `subscribe`
    /// and the token is the webhook's; [`WebhookError::Unauthenticated`]
    /// otherwise, and [`WebhookError::NotConfigured`] for a webhook built
    /// without a verify token.
    pub fn verify_subscription<'a>(
        &self,
        mode: Option<&str>,
        verify_token: Option<&str>,
        challenge: Option<&'a str>,
    ) -> Result<&'a str, WebhookError> {
        let expected = self.verify_token.as_ref().ok_or_else(|| {
            WebhookError::NotConfigured("the Meta webhook's verify token is not set".into())
        })?;
        if mode != Some("subscribe") {
            return Err(WebhookError::Unauthenticated(
                "the subscription check's mode is not `subscribe`".into(),
            ));
        }
        let given = verify_token.unwrap_or_default().as_bytes();
        if !bool::from(given.ct_eq(expected.bytes())) {
            return Err(WebhookError::Unauthenticated(
                "the verify token is not the webhook's".into(),
            ));
        }
        challenge.ok_or_else(|| {
            WebhookError::Unauthenticated("the subscription check has no challenge".into())
        })
    }

    /// The notification in `body`, once its signature is the app's.
    fn read(&self, signature: Option<&str>, body: &[u8]) -> Result<Notification, WebhookError> {
        bounded(body, self.max_body)?;
        let signature = signature.ok_or_else(|| {
            WebhookError::Unauthenticated(format!("no {SIGNATURE_HEADER} header"))
        })?;
        let tag = signature
            .trim()
            .strip_prefix("sha256=")
            .and_then(hex)
            .ok_or_else(|| {
                WebhookError::Unauthenticated(format!("{SIGNATURE_HEADER} is not sha256=<hex>"))
            })?;
        if !self.app_secret.signed(body, &tag) {
            return Err(WebhookError::Unauthenticated(
                "the signature is not the app secret's".into(),
            ));
        }
        serde_json::from_slice(body).map_err(|e| WebhookError::Malformed(e.to_string()))
    }
}

impl MetaWebhookBuilder {
    /// The token Meta's subscription check must bring, as set in the app's
    /// webhook configuration.
    pub fn verify_token(mut self, token: impl Into<String>) -> Self {
        self.verify_token = Some(token.into());
        self
    }

    /// The largest body the webhook reads, in bytes.
    pub fn max_body(mut self, bytes: usize) -> Self {
        self.max_body = bytes;
        self
    }

    /// The webhook, or [`WebhookError::NotConfigured`] naming what it lacks.
    pub fn build(self) -> Result<MetaWebhook, WebhookError> {
        Ok(MetaWebhook {
            app_secret: Key::new(&self.app_secret, "the Meta app secret")?,
            verify_token: self
                .verify_token
                .map(|t| Key::new(&t, "the Meta webhook's verify token"))
                .transpose()?,
            max_body: self.max_body,
        })
    }
}

impl Webhook for MetaWebhook {
    fn signature_header(&self) -> &'static str {
        SIGNATURE_HEADER
    }
}

impl DeliveryWebhook for MetaWebhook {
    /// Every status in the notification: `sent`, `delivered`, `read`,
    /// `played` (a voice message, which is read) and `failed`, the reason
    /// of a failure in Meta's words.
    fn parse_status(
        &self,
        signature: Option<&str>,
        body: &[u8],
    ) -> Result<Vec<DeliveryUpdate>, WebhookError> {
        Ok(self
            .read(signature, body)?
            .values()
            .flat_map(|value| value.statuses.iter())
            .filter_map(Status::update)
            .collect())
    }
}

impl InboundWebhook for MetaWebhook {
    /// Every message in the notification with text, a caption, a chosen
    /// button or list entry, or a file: from the sender's phone number, or
    /// their business-scoped user id when Meta withholds the number.
    fn parse_inbound(
        &self,
        signature: Option<&str>,
        body: &[u8],
    ) -> Result<Vec<InboundMessage>, WebhookError> {
        Ok(self
            .read(signature, body)?
            .values()
            .flat_map(|value| {
                value
                    .messages
                    .iter()
                    .filter_map(move |message| message.inbound(value))
            })
            .collect())
    }
}

/// The bytes `text` writes in hex, of either case.
fn hex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    text.as_bytes()
        .chunks(2)
        .map(|pair| {
            let digit = |b: u8| (b as char).to_digit(16);
            Some((digit(pair[0])? * 16 + digit(pair[1])?) as u8)
        })
        .collect()
}

/// `number` in E.164 when it is a phone number's digits, as Meta writes
/// them; anything else as it is.
fn e164(number: &str) -> String {
    if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) {
        format!("+{number}")
    } else {
        number.to_string()
    }
}

/// The time Meta writes as Unix seconds.
fn unix(seconds: Option<&str>) -> Option<SystemTime> {
    let seconds = seconds?.parse::<u64>().ok()?;
    UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
}

#[derive(Deserialize)]
struct Notification {
    #[serde(default)]
    object: String,
    #[serde(default)]
    entry: Vec<Entry>,
}

impl Notification {
    /// The `messages` changes of a WhatsApp Business Account's notification.
    fn values(&self) -> impl Iterator<Item = &ChangeValue> {
        self.entry
            .iter()
            .filter(|_| self.object == "whatsapp_business_account")
            .flat_map(|entry| entry.changes.iter())
            .filter(|change| change.field == "messages")
            .filter_map(|change| change.value.as_ref())
    }
}

#[derive(Deserialize)]
struct Entry {
    #[serde(default)]
    changes: Vec<Change>,
}

#[derive(Deserialize)]
struct Change {
    #[serde(default)]
    field: String,
    value: Option<ChangeValue>,
}

#[derive(Deserialize)]
struct ChangeValue {
    metadata: Option<Metadata>,
    #[serde(default)]
    contacts: Vec<Contact>,
    #[serde(default)]
    messages: Vec<Incoming>,
    #[serde(default)]
    statuses: Vec<Status>,
}

#[derive(Deserialize)]
struct Metadata {
    display_phone_number: Option<String>,
}

#[derive(Deserialize)]
struct Contact {
    profile: Option<Profile>,
    wa_id: Option<String>,
    user_id: Option<String>,
}

#[derive(Deserialize)]
struct Profile {
    name: Option<String>,
}

#[derive(Deserialize)]
struct Status {
    id: Option<String>,
    status: Option<String>,
    timestamp: Option<String>,
    recipient_id: Option<String>,
    recipient_user_id: Option<String>,
    recipient_type: Option<String>,
    recipient_participant_id: Option<String>,
    biz_opaque_callback_data: Option<String>,
    #[serde(default)]
    errors: Vec<StatusError>,
}

#[derive(Deserialize)]
struct StatusError {
    code: Option<i64>,
    title: Option<String>,
    message: Option<String>,
    error_data: Option<ErrorData>,
}

#[derive(Deserialize)]
struct ErrorData {
    details: Option<String>,
}

impl Status {
    fn update(&self) -> Option<DeliveryUpdate> {
        let status = match self.status.as_deref()? {
            "sent" => DeliveryStatus::Sent,
            "delivered" => DeliveryStatus::Delivered,
            "read" | "played" => DeliveryStatus::Read,
            "failed" => DeliveryStatus::Failed,
            _ => return None,
        };
        let recipient = if self.recipient_type.as_deref() == Some("group") {
            self.recipient_participant_id.as_deref()
        } else {
            self.recipient_id.as_deref()
        }
        .or(self.recipient_user_id.as_deref())
        .map(e164);
        Some(DeliveryUpdate {
            message_id: self.id.clone()?,
            reference: self.biz_opaque_callback_data.clone(),
            recipient,
            status,
            at: unix(self.timestamp.as_deref()),
            reason: self.errors.first().map(StatusError::reason),
        })
    }
}

impl StatusError {
    fn reason(&self) -> String {
        let said = self
            .error_data
            .as_ref()
            .and_then(|d| d.details.clone())
            .or_else(|| self.message.clone())
            .or_else(|| self.title.clone())
            .unwrap_or_default();
        match self.code {
            Some(code) => format!("{code}: {said}"),
            None => said,
        }
    }
}

#[derive(Deserialize)]
struct Incoming {
    id: Option<String>,
    from: Option<String>,
    from_user_id: Option<String>,
    timestamp: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    context: Option<Context>,
    text: Option<Text>,
    image: Option<Media>,
    audio: Option<Media>,
    video: Option<Media>,
    document: Option<Media>,
    sticker: Option<Media>,
    button: Option<Button>,
    interactive: Option<Interactive>,
}

#[derive(Deserialize)]
struct Context {
    id: Option<String>,
}

#[derive(Deserialize)]
struct Text {
    body: Option<String>,
}

#[derive(Deserialize)]
struct Media {
    id: Option<String>,
    mime_type: Option<String>,
    filename: Option<String>,
    caption: Option<String>,
    url: Option<String>,
}

#[derive(Deserialize)]
struct Button {
    text: Option<String>,
}

#[derive(Deserialize)]
struct Interactive {
    button_reply: Option<Reply>,
    list_reply: Option<Reply>,
}

#[derive(Deserialize)]
struct Reply {
    title: Option<String>,
}

impl Incoming {
    fn inbound(&self, value: &ChangeValue) -> Option<InboundMessage> {
        let from = self
            .from
            .as_deref()
            .or(self.from_user_id.as_deref())
            .filter(|f| !f.is_empty())?;
        let (text, attachment) = match self.kind.as_deref()? {
            "text" => (self.text.as_ref().and_then(|t| t.body.clone()), None),
            "button" => (self.button.as_ref().and_then(|b| b.text.clone()), None),
            "interactive" => (
                self.interactive.as_ref().and_then(|i| {
                    i.button_reply
                        .as_ref()
                        .or(i.list_reply.as_ref())
                        .and_then(|r| r.title.clone())
                }),
                None,
            ),
            "image" => self.media(&self.image, AttachmentKind::Image),
            "audio" => self.media(&self.audio, AttachmentKind::Audio),
            "video" => self.media(&self.video, AttachmentKind::Video),
            "document" => self.media(&self.document, AttachmentKind::Document),
            "sticker" => self.media(&self.sticker, AttachmentKind::Sticker),
            _ => return None,
        };
        if text.is_none() && attachment.is_none() {
            return None;
        }
        let name = value
            .contacts
            .iter()
            .find(|c| c.wa_id.as_deref() == Some(from) || c.user_id.as_deref() == Some(from))
            .and_then(|c| c.profile.as_ref())
            .and_then(|p| p.name.clone());
        Some(InboundMessage {
            id: self.id.clone()?,
            from: e164(from),
            name,
            to: value
                .metadata
                .as_ref()
                .and_then(|m| m.display_phone_number.as_deref())
                .map(e164),
            text,
            attachments: attachment.into_iter().collect(),
            reply_to: self.context.as_ref().and_then(|c| c.id.clone()),
            at: unix(self.timestamp.as_deref()),
        })
    }

    fn media(
        &self,
        media: &Option<Media>,
        kind: AttachmentKind,
    ) -> (Option<String>, Option<Attachment>) {
        let Some(media) = media else {
            return (None, None);
        };
        let attachment = media.id.clone().map(|id| Attachment {
            kind,
            id,
            mime_type: media.mime_type.clone(),
            filename: media.filename.clone(),
            url: media.url.clone(),
        });
        (media.caption.clone(), attachment)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn webhook() -> MetaWebhook {
        MetaWebhook::builder("app-secret")
            .verify_token("verify-me")
            .max_body(64 * 1024)
            .build()
            .unwrap()
    }

    fn signed(body: &str) -> String {
        let tag = Key::new("app-secret", "k").unwrap().sign(body.as_bytes());
        let hex: String = tag.iter().map(|b| format!("{b:02x}")).collect();
        format!("sha256={hex}")
    }

    #[test]
    fn hex_reads_either_case_and_refuses_anything_else() {
        assert_eq!(hex("00ffA0"), Some(vec![0, 255, 160]));
        assert_eq!(hex("abc"), None);
        assert_eq!(hex("zz"), None);
        assert_eq!(hex("é1"), None);
        assert_eq!(hex(""), Some(vec![]));
    }

    #[test]
    fn a_read_status_is_read_and_a_voice_message_played_is_read_too() {
        let body = r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"messages","value":{"statuses":[
            {"id":"wamid.1","status":"read","timestamp":"1750030073","recipient_id":"16505551234"},
            {"id":"wamid.2","status":"played","recipient_id":"16505551234"},
            {"id":"wamid.3","status":"deleted"},
            {"status":"read"}]}}]}]}"#;
        let updates = webhook()
            .parse_status(Some(&signed(body)), body.as_bytes())
            .unwrap();
        assert_eq!(updates.len(), 2);
        assert_eq!(updates[0].status, DeliveryStatus::Read);
        assert_eq!(updates[0].recipient.as_deref(), Some("+16505551234"));
        assert_eq!(
            updates[0].at,
            UNIX_EPOCH.checked_add(Duration::from_secs(1_750_030_073))
        );
        assert_eq!(updates[1].status, DeliveryStatus::Read);
    }

    #[test]
    fn a_status_carries_back_the_reference_the_message_was_sent_with() {
        let body = r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"messages","value":{"statuses":[
            {"id":"wamid.1","status":"delivered","recipient_id":"16505551234","biz_opaque_callback_data":"order-42"}]}}]}]}"#;
        let updates = webhook()
            .parse_status(Some(&signed(body)), body.as_bytes())
            .unwrap();
        assert_eq!(updates[0].reference.as_deref(), Some("order-42"));
    }

    #[test]
    fn another_object_or_field_carries_nothing() {
        let body = r#"{"object":"page","entry":[{"changes":[{"field":"messages","value":{"statuses":[{"id":"w","status":"read"}]}}]}]}"#;
        assert!(webhook()
            .parse_status(Some(&signed(body)), body.as_bytes())
            .unwrap()
            .is_empty());
        let body = r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"account_update","value":{"statuses":[{"id":"w","status":"read"}]}}]}]}"#;
        assert!(webhook()
            .parse_status(Some(&signed(body)), body.as_bytes())
            .unwrap()
            .is_empty());
    }

    #[test]
    fn hostile_bodies_are_refused_without_a_panic() {
        let webhook = webhook();
        let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
        let huge_time = r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"messages","value":{"statuses":[{"id":"w","status":"read","timestamp":"18446744073709551615"}]}}]}]}"#;
        for body in [
            "",
            "null",
            "{",
            r#"{"entry":7}"#,
            r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"messages","value":{"statuses":[{"id":1}]}}]}]}"#,
            deep.as_str(),
        ] {
            let result = webhook.parse_status(Some(&signed(body)), body.as_bytes());
            assert!(
                matches!(result, Err(WebhookError::Malformed(_))),
                "{body:.40}: {result:?}"
            );
        }
        assert_eq!(webhook.parse_status(Some(&signed("[]")), b"[]"), Ok(vec![]));
        let updates = webhook
            .parse_status(Some(&signed(huge_time)), huge_time.as_bytes())
            .unwrap();
        assert_eq!(updates[0].at, None);
        let big = "x".repeat(64 * 1024 + 1);
        assert_eq!(
            webhook.parse_status(Some(&signed(&big)), big.as_bytes()),
            Err(WebhookError::TooLarge(64 * 1024))
        );
    }

    #[test]
    fn the_subscription_check_answers_its_challenge_to_the_right_token_only() {
        let webhook = webhook();
        assert_eq!(
            webhook.verify_subscription(Some("subscribe"), Some("verify-me"), Some("1158201444")),
            Ok("1158201444")
        );
        for (mode, token, challenge) in [
            (Some("subscribe"), Some("verify-you"), Some("1")),
            (Some("subscribe"), Some("verify-m"), Some("1")),
            (Some("subscribe"), None, Some("1")),
            (Some("unsubscribe"), Some("verify-me"), Some("1")),
            (None, Some("verify-me"), Some("1")),
            (Some("subscribe"), Some("verify-me"), None),
        ] {
            assert!(
                matches!(
                    webhook.verify_subscription(mode, token, challenge),
                    Err(WebhookError::Unauthenticated(_))
                ),
                "{mode:?} {token:?} {challenge:?}"
            );
        }
        let without = MetaWebhook::builder("app-secret").build().unwrap();
        assert!(matches!(
            without.verify_subscription(Some("subscribe"), Some("verify-me"), Some("1")),
            Err(WebhookError::NotConfigured(_))
        ));
    }

    #[test]
    fn a_webhook_without_its_secret_is_not_built_and_never_prints_it() {
        assert_eq!(
            MetaWebhook::builder(" ").build().unwrap_err(),
            WebhookError::NotConfigured("the Meta app secret is not set".into())
        );
        let builder = MetaWebhook::builder("s3cr3t").verify_token("t0k3n");
        assert!(!format!("{builder:?}").contains("s3cr3t"));
        let webhook = builder.build().unwrap();
        let printed = format!("{webhook:?}");
        assert!(!printed.contains("s3cr3t") && !printed.contains("t0k3n"));
    }
}
