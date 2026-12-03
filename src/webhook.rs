use std::time::SystemTime;

/// The largest webhook body a provider reads unless told: Meta's are up to
/// 3 MB.
pub const DEFAULT_MAX_BODY: usize = 4 * 1024 * 1024;

/// A request a provider posted to a webhook, as the caller's HTTP server
/// received it: the raw body, byte for byte, and the headers.
///
/// ```
/// use magic_channels::WebhookRequest;
///
/// let body = br#"{"object":"whatsapp_business_account","entry":[]}"#;
/// let request = WebhookRequest::new(body).header("X-Hub-Signature-256", "sha256=…");
/// assert_eq!(request.get("x-hub-signature-256"), Some("sha256=…"));
/// ```
#[derive(Debug, Clone)]
pub struct WebhookRequest<'a> {
    body: &'a [u8],
    headers: Vec<(&'a str, &'a str)>,
}

impl<'a> WebhookRequest<'a> {
    /// A request of `body`, with no headers yet.
    pub fn new(body: &'a [u8]) -> Self {
        Self {
            body,
            headers: Vec::new(),
        }
    }

    /// The request, with the header `name` set to `value`. A receiver can
    /// hand every header, or only those the provider reads.
    pub fn header(mut self, name: &'a str, value: &'a str) -> Self {
        self.headers.push((name, value));
        self
    }

    /// The raw body.
    pub fn body(&self) -> &'a [u8] {
        self.body
    }

    /// The value of the header `name`, of any case; the first, when it came
    /// more than once.
    pub fn get(&self, name: &str) -> Option<&'a str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
    }
}

/// A provider's webhook that tells how messages sent fared.
///
/// It checks that the request comes from the provider before it reads a
/// byte of the body.
pub trait DeliveryWebhook: Send + Sync {
    /// The delivery updates `request` carries. An event of a kind that is
    /// not a delivery update, or that the provider wrote in a shape the
    /// crate does not read, is left out: a body with none is an empty list,
    /// not an error.
    fn parse_status(
        &self,
        request: &WebhookRequest<'_>,
    ) -> Result<Vec<DeliveryUpdate>, WebhookError>;
}

/// A provider's webhook that brings the messages people send in.
///
/// It checks that the request comes from the provider before it reads a
/// byte of the body.
pub trait InboundWebhook: Send + Sync {
    /// The messages `request` carries. An event that is not a message, a
    /// message of a kind with neither text nor attachments (a reaction, a
    /// location), or one the provider wrote in a shape the crate does not
    /// read, is left out.
    fn parse_inbound(
        &self,
        request: &WebhookRequest<'_>,
    ) -> Result<Vec<InboundMessage>, WebhookError>;
}

/// How far a message sent has got, as its provider tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DeliveryStatus {
    /// The provider handed it on; it has not reached the recipient yet.
    Sent,
    /// It reached the recipient's device or mail server.
    Delivered,
    /// The recipient opened it.
    Read,
    /// It could not be sent or delivered.
    Failed,
}

/// What a provider says became of a message sent.
///
/// A provider may tell the same update twice, and its updates may arrive
/// out of order.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DeliveryUpdate {
    /// The provider's id of the message.
    pub message_id: String,
    /// How far it got.
    pub status: DeliveryStatus,
    /// The caller's reference for it, as [`Message::reference`](crate::Message::reference)
    /// set it.
    pub reference: Option<String>,
    /// The provider's id of the account or number it was sent from.
    pub account: Option<String>,
    /// Who it was sent to, as the provider writes them: a phone number in
    /// E.164 (`+15550100`), an email address, or the provider's id of the
    /// person.
    pub recipient: Option<String>,
    /// When, where the provider says in a form the crate reads.
    pub at: Option<SystemTime>,
    /// Why, for [`DeliveryStatus::Failed`], in the provider's words, its
    /// code first where it gives one.
    pub reason: Option<String>,
}

impl DeliveryUpdate {
    /// The update that the message `message_id` got to `status`, and
    /// nothing else known.
    pub fn new(message_id: impl Into<String>, status: DeliveryStatus) -> Self {
        Self {
            message_id: message_id.into(),
            status,
            reference: None,
            account: None,
            recipient: None,
            at: None,
            reason: None,
        }
    }
}

/// A message somebody sent in.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct InboundMessage {
    /// The provider's id of the message.
    pub id: String,
    /// Who sent it: a phone number in E.164 (`+15550100`) where the provider
    /// gives one, else the provider's id of the person.
    pub from: String,
    /// The name the sender goes by, where the provider gives it.
    pub name: Option<String>,
    /// The provider's id of the account or number it arrived at.
    pub account: Option<String>,
    /// The number it arrived at, in E.164.
    pub to: Option<String>,
    /// The provider's id of the group it was sent in, when it was not sent
    /// to the account alone.
    pub group: Option<String>,
    /// What it says: its text, an attachment's caption, or the label of the
    /// button or the list entry the sender chose.
    pub text: Option<String>,
    /// The id the sender's choice was given when the button or the list
    /// entry was made, where the message is one: what to match on, rather
    /// than its label.
    pub choice: Option<String>,
    /// What it carries.
    pub attachments: Vec<Attachment>,
    /// The provider's id of the message it answers, when it answers one.
    pub reply_to: Option<String>,
    /// When it was sent, where the provider says.
    pub at: Option<SystemTime>,
}

impl InboundMessage {
    /// The message `id` from `from`, and nothing else known.
    pub fn new(id: impl Into<String>, from: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            from: from.into(),
            name: None,
            account: None,
            to: None,
            group: None,
            text: None,
            choice: None,
            attachments: Vec::new(),
            reply_to: None,
            at: None,
        }
    }
}

/// A file a message carries. The provider keeps it: [`id`](Attachment::id)
/// is how it is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Attachment {
    /// What it is.
    pub kind: AttachmentKind,
    /// The provider's id of the file.
    pub id: String,
    /// Its media type (`image/jpeg`), where the provider says.
    pub mime_type: Option<String>,
    /// Its file name, where the sender gave one.
    pub filename: Option<String>,
    /// Where the provider serves it, where it says; reading it may need the
    /// provider's credentials.
    pub url: Option<String>,
}

impl Attachment {
    /// The file `id`, of `kind`, and nothing else known.
    pub fn new(kind: AttachmentKind, id: impl Into<String>) -> Self {
        Self {
            kind,
            id: id.into(),
            mime_type: None,
            filename: None,
            url: None,
        }
    }
}

/// What an [`Attachment`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AttachmentKind {
    /// A picture.
    Image,
    /// A sound recording, a voice note among them.
    Audio,
    /// A video.
    Video,
    /// A document (a PDF, a spreadsheet…).
    Document,
    /// A sticker.
    Sticker,
}

/// Why a webhook request was not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum WebhookError {
    /// The webhook lacks its secret, or is off.
    #[error("not configured: {0}")]
    NotConfigured(String),
    /// The request's signature is missing, malformed, stale or wrong: it
    /// may not come from the provider, and nothing in it was read.
    #[error("not authenticated: {0}")]
    Unauthenticated(String),
    /// The body is larger than the webhook reads.
    #[error("the body is larger than {0} bytes")]
    TooLarge(usize),
    /// The body is signed by the provider but is not JSON in the shape it
    /// sends. The provider would send it again as it is, so asking for it
    /// again does not help.
    #[error("malformed: {0}")]
    Malformed(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_is_found_whatever_its_case_and_the_first_one_wins() {
        let request = WebhookRequest::new(b"{}")
            .header("Content-Type", "application/json")
            .header("X-Signature", "first")
            .header("x-signature", "second");
        assert_eq!(request.get("content-type"), Some("application/json"));
        assert_eq!(request.get("X-SIGNATURE"), Some("first"));
        assert_eq!(request.get("x-other"), None);
        assert_eq!(request.body(), b"{}");
    }

    #[test]
    fn an_update_a_message_and_a_file_are_made_from_what_they_need() {
        let mut update = DeliveryUpdate::new("m-1", DeliveryStatus::Failed);
        update.reason = Some("full".into());
        assert_eq!(update.message_id, "m-1");
        assert_eq!(update.reference, None);
        let mut message = InboundMessage::new("m-2", "+15550100");
        message
            .attachments
            .push(Attachment::new(AttachmentKind::Image, "f-1"));
        assert_eq!(message.from, "+15550100");
        assert_eq!(message.attachments[0].id, "f-1");
        assert_eq!(message.text, None);
    }
}
