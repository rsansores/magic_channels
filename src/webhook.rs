use std::time::SystemTime;

/// The largest webhook body a provider reads unless told: Meta's are up to
/// 3 MB.
pub const DEFAULT_MAX_BODY: usize = 4 * 1024 * 1024;

/// A provider's webhook: what its requests are signed with.
///
/// A receiver hands the provider the raw body exactly as it arrived and the
/// value of the header named by [`signature_header`](Webhook::signature_header);
/// the provider checks the signature before it reads a byte of the body.
pub trait Webhook: Send + Sync {
    /// The request header that carries the signature.
    fn signature_header(&self) -> &'static str;
}

/// A webhook that tells how messages sent fared.
pub trait DeliveryWebhook: Webhook {
    /// The delivery updates in `body`, signed by `signature` (the value of
    /// [`signature_header`](Webhook::signature_header)). An event of a kind
    /// that is not a delivery update is left out, so a body with none is an
    /// empty list, not an error.
    fn parse_status(
        &self,
        signature: Option<&str>,
        body: &[u8],
    ) -> Result<Vec<DeliveryUpdate>, WebhookError>;
}

/// A webhook that brings the messages people send in.
pub trait InboundWebhook: Webhook {
    /// The messages in `body`, signed by `signature` (the value of
    /// [`signature_header`](Webhook::signature_header)). An event that is not
    /// a message, or a message of a kind with neither text nor attachments
    /// (a reaction, a location), is left out.
    fn parse_inbound(
        &self,
        signature: Option<&str>,
        body: &[u8],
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
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DeliveryUpdate {
    /// The provider's id of the message.
    pub message_id: String,
    /// The caller's reference for it, as [`Message::reference`](crate::Message::reference)
    /// set it.
    pub reference: Option<String>,
    /// Who it was sent to, as the provider writes them: a phone number in
    /// E.164 (`+15550100`), an email address, or the provider's id of the
    /// person.
    pub recipient: Option<String>,
    /// How far it got.
    pub status: DeliveryStatus,
    /// When, where the provider says in a form the crate reads.
    pub at: Option<SystemTime>,
    /// Why, for [`DeliveryStatus::Failed`], in the provider's words.
    pub reason: Option<String>,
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
    /// Where it arrived: the account's phone number in E.164.
    pub to: Option<String>,
    /// What it says: its text, an attachment's caption, or the label of the
    /// button or the list entry the sender chose.
    pub text: Option<String>,
    /// What it carries.
    pub attachments: Vec<Attachment>,
    /// The provider's id of the message it answers, when it answers one.
    pub reply_to: Option<String>,
    /// When it was sent, where the provider says.
    pub at: Option<SystemTime>,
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
    /// The signature is missing, malformed, stale or wrong: the request may
    /// not come from the provider, and nothing in it was read.
    #[error("not authenticated: {0}")]
    Unauthenticated(String),
    /// The body is larger than the webhook reads.
    #[error("the body is larger than {0} bytes")]
    TooLarge(usize),
    /// The body is signed but is not what the provider sends.
    #[error("malformed: {0}")]
    Malformed(String),
}
