use crate::signature::{bounded, Key};
use crate::{
    Attachment, AttachmentKind, DeliveryStatus, DeliveryUpdate, DeliveryWebhook, InboundMessage,
    InboundWebhook, WebhookError, WebhookRequest, DEFAULT_MAX_BODY,
};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;

/// The header Meta signs a webhook request in: `sha256=` and the hex
/// HMAC-SHA256 of the body under the app secret.
pub const SIGNATURE_HEADER: &str = "X-Hub-Signature-256";

/// The webhook of a Meta app subscribed to its WhatsApp Business Accounts'
/// `messages`: a [`DeliveryWebhook`] and an [`InboundWebhook`], and the
/// answer to Meta's subscription check.
///
/// One app's webhook receives the events of every phone number it is
/// subscribed for: each update and message names its number's id as
/// `account`, the `phone_number_id` a [`MetaWhatsApp`](super::MetaWhatsApp)
/// is built with.
///
/// ```
/// use magic_channels::meta::{MetaWebhook, SIGNATURE_HEADER};
/// use magic_channels::{InboundWebhook, WebhookRequest};
///
/// # fn run(signature: &str, body: &[u8]) -> Result<(), magic_channels::WebhookError> {
/// let webhook = MetaWebhook::builder("<app secret>")
///     .verify_token("<verify token>")
///     .build()?;
/// let request = WebhookRequest::new(body).header(SIGNATURE_HEADER, signature);
/// for message in webhook.parse_inbound(&request)? {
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
    numbers: Numbers,
}

/// How a [`MetaWebhook`] is made.
pub struct MetaWebhookBuilder {
    app_secret: String,
    verify_token: Option<String>,
    max_body: usize,
    numbers: Numbers,
}

/// How the webhook writes the phone numbers Meta gives as digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Numbers {
    /// `+` and Meta's digits.
    AsMetaWrites,
    /// The same, but a Mexican mobile number without the `1` after `52`.
    MexicoAsDialled,
}

impl fmt::Debug for MetaWebhookBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MetaWebhookBuilder")
            .field("max_body", &self.max_body)
            .field("numbers", &self.numbers)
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
            numbers: Numbers::AsMetaWrites,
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
        // Digests, so the comparison takes as long whatever the lengths.
        let given = Sha256::digest(verify_token.unwrap_or_default().as_bytes());
        if !bool::from(given.ct_eq(&Sha256::digest(expected.bytes()))) {
            return Err(WebhookError::Unauthenticated(
                "the verify token is not the webhook's".into(),
            ));
        }
        challenge.ok_or_else(|| {
            WebhookError::Unauthenticated("the subscription check has no challenge".into())
        })
    }

    /// The notification `request` carries, once its signature is the app's.
    fn read(&self, request: &WebhookRequest<'_>) -> Result<Notification, WebhookError> {
        let body = request.body();
        bounded(body, self.max_body)?;
        let tag = request
            .get(SIGNATURE_HEADER)
            .ok_or_else(|| WebhookError::Unauthenticated(format!("no {SIGNATURE_HEADER} header")))?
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

    /// Writes Mexico's mobile numbers as Mexico dials them since 2019, `+52`
    /// and their ten digits: WhatsApp still gives them with the `1` that once
    /// marked a mobile after the country code, `5218112345678`, which the
    /// webhook then writes `+528112345678` — in an inbound message's sender
    /// and the number it reached, and in a delivery update's recipient. A
    /// number of `+521` and any other count of digits is left as it is. Off
    /// unless asked: the number with the `1` is the one WhatsApp knows the
    /// person by, and an application matching senders to the numbers it
    /// keeps, as people write them, asks for this.
    pub fn mexico_as_dialled(mut self) -> Self {
        self.numbers = Numbers::MexicoAsDialled;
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
            numbers: self.numbers,
        })
    }
}

impl DeliveryWebhook for MetaWebhook {
    /// Every status the notification carries: `sent`, `delivered`, `read`,
    /// `played` (a voice message, which is read) and `failed`, the reason
    /// of a failure in Meta's words.
    fn parse_status(
        &self,
        request: &WebhookRequest<'_>,
    ) -> Result<Vec<DeliveryUpdate>, WebhookError> {
        Ok(self
            .read(request)?
            .values()
            .flat_map(|value| {
                let account = value.account();
                value
                    .statuses
                    .iter()
                    .filter_map(|status| Status::deserialize(status).ok())
                    .filter_map(move |status| status.update(account.clone(), self.numbers))
            })
            .collect())
    }
}

impl InboundWebhook for MetaWebhook {
    /// Every message the notification carries with text, a caption, a
    /// chosen button or list entry, or a file: from the sender's phone
    /// number, or their business-scoped user id when Meta withholds the
    /// number.
    fn parse_inbound(
        &self,
        request: &WebhookRequest<'_>,
    ) -> Result<Vec<InboundMessage>, WebhookError> {
        Ok(self
            .read(request)?
            .values()
            .flat_map(|value| {
                value
                    .messages
                    .iter()
                    .filter_map(|message| Incoming::deserialize(message).ok())
                    .filter_map(move |message| message.inbound(&value, self.numbers))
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

impl Numbers {
    /// `number` in E.164 when it is a phone number's digits, as Meta writes
    /// them; anything else as it is.
    fn e164(self, number: &str) -> String {
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return number.to_string();
        }
        match number.strip_prefix("521") {
            Some(rest) if self == Numbers::MexicoAsDialled && rest.len() == 10 => {
                format!("+52{rest}")
            }
            _ => format!("+{number}"),
        }
    }
}

/// The time Meta writes as Unix seconds.
fn unix(seconds: Option<&str>) -> Option<SystemTime> {
    let seconds = seconds?.parse::<u64>().ok()?;
    UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
}

/// A notification: its envelope is read strictly, each status, message,
/// contact and metadata in it on its own, so one Meta writes in a shape the
/// crate does not know is left out rather than losing the rest.
#[derive(Deserialize)]
struct Notification {
    #[serde(default)]
    object: String,
    #[serde(default)]
    entry: Vec<Entry>,
}

impl Notification {
    /// The `messages` changes of a WhatsApp Business Account's notification.
    fn values(&self) -> impl Iterator<Item = ChangeValue<'_>> {
        self.entry
            .iter()
            .filter(|_| self.object == "whatsapp_business_account")
            .flat_map(|entry| entry.changes.iter())
            .filter(|change| change.field == "messages")
            .map(|change| ChangeValue::of(&change.value))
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
    #[serde(default)]
    value: Value,
}

/// A `messages` change's value, each part of it as Meta wrote it.
struct ChangeValue<'a> {
    metadata: &'a Value,
    contacts: &'a [Value],
    messages: &'a [Value],
    statuses: &'a [Value],
}

impl<'a> ChangeValue<'a> {
    fn of(value: &'a Value) -> Self {
        let list = |name: &str| value[name].as_array().map_or(&[][..], Vec::as_slice);
        Self {
            metadata: &value["metadata"],
            contacts: list("contacts"),
            messages: list("messages"),
            statuses: list("statuses"),
        }
    }

    fn metadata(&self) -> Option<Metadata> {
        Metadata::deserialize(self.metadata).ok()
    }

    /// The business phone number's id.
    fn account(&self) -> Option<String> {
        self.metadata().and_then(|m| m.phone_number_id)
    }

    /// The profile name of the contact `from` is.
    fn name_of(&self, from: &str) -> Option<String> {
        self.contacts
            .iter()
            .filter_map(|c| Contact::deserialize(c).ok())
            .find(|c| c.wa_id.as_deref() == Some(from) || c.user_id.as_deref() == Some(from))
            .and_then(|c| c.profile)
            .and_then(|p| p.name)
    }
}

#[derive(Deserialize)]
struct Metadata {
    display_phone_number: Option<String>,
    phone_number_id: Option<String>,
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
    fn update(self, account: Option<String>, numbers: Numbers) -> Option<DeliveryUpdate> {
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
        .map(|n| numbers.e164(n));
        let mut update = DeliveryUpdate::new(self.id?, status);
        update.reference = self.biz_opaque_callback_data;
        update.account = account;
        update.recipient = recipient;
        update.at = unix(self.timestamp.as_deref());
        update.reason = self.errors.first().map(StatusError::reason);
        Some(update)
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
    group_id: Option<String>,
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
    payload: Option<String>,
}

#[derive(Deserialize)]
struct Interactive {
    button_reply: Option<Reply>,
    list_reply: Option<Reply>,
}

#[derive(Deserialize)]
struct Reply {
    id: Option<String>,
    title: Option<String>,
}

impl Incoming {
    fn inbound(self, value: &ChangeValue, numbers: Numbers) -> Option<InboundMessage> {
        let from = self
            .from
            .clone()
            .or_else(|| self.from_user_id.clone())
            .filter(|f| !f.is_empty())?;
        let (text, choice, attachment) = match self.kind.as_deref()? {
            "text" => (self.text.and_then(|t| t.body), None, None),
            "button" => {
                let button = self.button?;
                (button.text, button.payload, None)
            }
            "interactive" => {
                let interactive = self.interactive?;
                let reply = interactive.button_reply.or(interactive.list_reply)?;
                (reply.title, reply.id, None)
            }
            "image" => media(self.image, AttachmentKind::Image),
            "audio" => media(self.audio, AttachmentKind::Audio),
            "video" => media(self.video, AttachmentKind::Video),
            "document" => media(self.document, AttachmentKind::Document),
            "sticker" => media(self.sticker, AttachmentKind::Sticker),
            _ => return None,
        };
        if text.is_none() && choice.is_none() && attachment.is_none() {
            return None;
        }
        let metadata = value.metadata();
        let mut message = InboundMessage::new(self.id?, numbers.e164(&from));
        message.name = value.name_of(&from);
        message.account = metadata.as_ref().and_then(|m| m.phone_number_id.clone());
        message.to = metadata
            .and_then(|m| m.display_phone_number)
            .map(|n| numbers.e164(&n));
        message.group = self.group_id;
        message.text = text;
        message.choice = choice;
        message.attachments = attachment.into_iter().collect();
        message.reply_to = self.context.and_then(|c| c.id);
        message.at = unix(self.timestamp.as_deref());
        Some(message)
    }
}

/// The caption of a file and the file.
fn media(
    media: Option<Media>,
    kind: AttachmentKind,
) -> (Option<String>, Option<String>, Option<Attachment>) {
    let Some(media) = media else {
        return (None, None, None);
    };
    let attachment = media.id.map(|id| {
        let mut attachment = Attachment::new(kind, id);
        attachment.mime_type = media.mime_type;
        attachment.filename = media.filename;
        attachment.url = media.url;
        attachment
    });
    (media.caption, None, attachment)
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

    fn statuses(body: &str) -> Result<Vec<DeliveryUpdate>, WebhookError> {
        let signature = signed(body);
        webhook().parse_status(
            &WebhookRequest::new(body.as_bytes()).header(SIGNATURE_HEADER, &signature),
        )
    }

    fn messages(body: &str) -> Result<Vec<InboundMessage>, WebhookError> {
        let signature = signed(body);
        webhook().parse_inbound(
            &WebhookRequest::new(body.as_bytes()).header(SIGNATURE_HEADER, &signature),
        )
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
        let updates = statuses(
            r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"messages","value":{
            "metadata":{"display_phone_number":"15550783881","phone_number_id":"106540352242922"},
            "statuses":[
            {"id":"wamid.1","status":"read","timestamp":"1750030073","recipient_id":"16505551234"},
            {"id":"wamid.2","status":"played","recipient_id":"16505551234"},
            {"id":"wamid.3","status":"deleted"},
            {"status":"read"}]}}]}]}"#,
        )
        .unwrap();
        assert_eq!(updates.len(), 2);
        assert_eq!(updates[0].status, DeliveryStatus::Read);
        assert_eq!(updates[0].recipient.as_deref(), Some("+16505551234"));
        assert_eq!(updates[0].account.as_deref(), Some("106540352242922"));
        assert_eq!(
            updates[0].at,
            UNIX_EPOCH.checked_add(Duration::from_secs(1_750_030_073))
        );
        assert_eq!(updates[1].status, DeliveryStatus::Read);
    }

    #[test]
    fn a_status_carries_back_the_reference_the_message_was_sent_with() {
        let updates = statuses(
            r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"messages","value":{"statuses":[
            {"id":"wamid.1","status":"delivered","recipient_id":"16505551234","biz_opaque_callback_data":"order-42"}]}}]}]}"#,
        )
        .unwrap();
        assert_eq!(updates[0].reference.as_deref(), Some("order-42"));
        assert_eq!(updates[0].account, None);
    }

    #[test]
    fn an_entry_in_an_unknown_shape_is_left_out_and_the_rest_kept() {
        let updates = statuses(
            r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"messages","value":{
            "metadata":"unexpected",
            "statuses":[{"id":1,"status":"read"},{"id":"wamid.2","status":"read","timestamp":1750030073},
            {"id":"wamid.3","status":"failed","errors":[{"code":"x"}]}, 7, {"id":"wamid.4","status":"sent"}]}}]}]}"#,
        )
        .unwrap();
        let ids: Vec<_> = updates.iter().map(|u| u.message_id.as_str()).collect();
        assert_eq!(ids, ["wamid.4"]);
        assert_eq!(updates[0].account, None);
        let inbound = messages(
            r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"messages","value":{
            "contacts":[{"profile":"x"},{"wa_id":"1","profile":{"name":"Ana"}}],
            "messages":[{"id":"a","from":"1","type":"text","text":"not an object"},
            {"id":"b","from":"1","type":"text","text":{"body":"hi"}}]}}]}]}"#,
        )
        .unwrap();
        assert_eq!(inbound.len(), 1);
        assert_eq!(inbound[0].text.as_deref(), Some("hi"));
        assert_eq!(inbound[0].name.as_deref(), Some("Ana"));
    }

    #[test]
    fn a_mexican_mobile_is_written_as_dialled_only_when_asked() {
        let body = r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"messages","value":{
            "metadata":{"display_phone_number":"5215550783881","phone_number_id":"1065"},
            "contacts":[{"wa_id":"5218112345678","profile":{"name":"Ana"}}],
            "messages":[
            {"id":"a","from":"5218112345678","type":"text","text":{"body":"hi"}},
            {"id":"b","from":"528112345678","type":"text","text":{"body":"hi"}},
            {"id":"c","from":"15550100","type":"text","text":{"body":"hi"}},
            {"id":"d","from":"52181123456","type":"text","text":{"body":"hi"}},
            {"id":"e","from":"52181123456789","type":"text","text":{"body":"hi"}},
            {"id":"f","from_user_id":"MX.5211234567890","type":"text","text":{"body":"hi"}}],
            "statuses":[{"id":"wamid.1","status":"read","recipient_id":"5218112345678"}]}}]}]}"#;
        let signature = signed(body);
        let request = WebhookRequest::new(body.as_bytes()).header(SIGNATURE_HEADER, &signature);
        let as_meta = webhook();
        let as_dialled = MetaWebhook::builder("app-secret")
            .max_body(64 * 1024)
            .mexico_as_dialled()
            .build()
            .unwrap();
        let senders = |webhook: &MetaWebhook| -> Vec<String> {
            let inbound = webhook.parse_inbound(&request).unwrap();
            inbound.into_iter().map(|m| m.from).collect()
        };
        assert_eq!(
            senders(&as_meta),
            [
                "+5218112345678",
                "+528112345678",
                "+15550100",
                "+52181123456",
                "+52181123456789",
                "MX.5211234567890"
            ]
        );
        assert_eq!(
            senders(&as_dialled),
            [
                "+528112345678",
                "+528112345678",
                "+15550100",
                "+52181123456",
                "+52181123456789",
                "MX.5211234567890"
            ]
        );
        let first = &as_dialled.parse_inbound(&request).unwrap()[0];
        assert_eq!(
            first.name.as_deref(),
            Some("Ana"),
            "matched as Meta wrote it"
        );
        assert_eq!(first.to.as_deref(), Some("+525550783881"));
        let update = &as_dialled.parse_status(&request).unwrap()[0];
        assert_eq!(update.recipient.as_deref(), Some("+528112345678"));
        let update = &as_meta.parse_status(&request).unwrap()[0];
        assert_eq!(update.recipient.as_deref(), Some("+5218112345678"));
    }

    #[test]
    fn a_group_message_names_its_group() {
        let inbound = messages(
            r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"messages","value":{
            "messages":[{"id":"a","from":"16505551234","group_id":"Y2FwaV9ncm91cDox","type":"text","text":{"body":"hi all"}}]}}]}]}"#,
        )
        .unwrap();
        assert_eq!(inbound[0].group.as_deref(), Some("Y2FwaV9ncm91cDox"));
        assert_eq!(inbound[0].from, "+16505551234");
    }

    #[test]
    fn another_object_or_field_carries_nothing() {
        assert!(statuses(r#"{"object":"page","entry":[{"changes":[{"field":"messages","value":{"statuses":[{"id":"w","status":"read"}]}}]}]}"#)
            .unwrap()
            .is_empty());
        assert!(statuses(r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"account_update","value":{"statuses":[{"id":"w","status":"read"}]}}]}]}"#)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn hostile_bodies_are_refused_without_a_panic() {
        let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
        for body in [
            "",
            "null",
            "{",
            r#"{"entry":7}"#,
            r#"{"object":7}"#,
            deep.as_str(),
        ] {
            let result = statuses(body);
            assert!(
                matches!(result, Err(WebhookError::Malformed(_))),
                "{body:.40}: {result:?}"
            );
        }
        assert_eq!(statuses("[]"), Ok(vec![]));
        for body in [
            r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"messages","value":{"statuses":7}}]}]}"#,
            r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"messages","value":{"statuses":null}},{"field":"account_update","value":{"messages":"x"}}]}]}"#,
            r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"messages","value":7}]}]}"#,
        ] {
            assert_eq!(statuses(body), Ok(vec![]), "{body}");
        }
        let huge_time = r#"{"object":"whatsapp_business_account","entry":[{"changes":[{"field":"messages","value":{"statuses":[{"id":"w","status":"read","timestamp":"18446744073709551615"}]}}]}]}"#;
        assert_eq!(statuses(huge_time).unwrap()[0].at, None);
        let big = "x".repeat(64 * 1024 + 1);
        assert_eq!(statuses(&big), Err(WebhookError::TooLarge(64 * 1024)));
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
