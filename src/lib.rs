//! Send email, WhatsApp and chat messages through interchangeable providers.
//!
//! A channel is a trait — [`Mailer`], [`WhatsApp`], [`Chat`] — and a provider
//! is a type that implements it, behind a cargo feature. Code that sends
//! holds an `Arc<dyn Mailer>` and never learns which provider carries it, so
//! changing provider is configuration, not code. Whatever a provider needs —
//! its keys, its sender, its host, its timeout — the caller hands it, through
//! its builder; nothing is read from the environment.
//!
//! A [`Message`] is a recipient, its [`Content`] (a [`Template`] the provider
//! holds, or a [`Body`] written here) and the values of the variables it
//! uses. Every send is bounded by a timeout, and every failure is a
//! [`SendError`] whose [`is_transient`](SendError::is_transient) says whether
//! asking again may send it: only a provider that answered it failed or is
//! busy. A timeout never is — the provider may have sent the message, and
//! would send it twice.
//!
//! ```no_run
//! # #[cfg(feature = "zoho")]
//! # async fn run() -> Result<(), magic_channels::SendError> {
//! use magic_channels::zoho::ZohoMail;
//! use magic_channels::{Body, Mailer, Message};
//! use std::sync::Arc;
//!
//! let mailer: Arc<dyn Mailer> = Arc::new(
//!     ZohoMail::builder("<the agent's API key>", "notices@example.com").build()?,
//! );
//! let message = Message::new(
//!     "ana@example.com",
//!     Body::text("Your order {{order}} is ready.").subject("Order {{order}}"),
//! )
//! .with("order", "A-1042");
//! match mailer.send(&message).await {
//!     Ok(()) => {}
//!     Err(e) if e.is_transient() => { /* the message did not go: try again later */ }
//!     Err(e) => return Err(e),
//! }
//! # Ok(())
//! # }
//! ```
//!
//! Before any of that, a [`SettingsCheck`] asks a provider whether it takes
//! the settings it was built with, sending nothing: what an application
//! does when a channel's settings are saved.
//!
//! What a provider says back comes through its webhook: a
//! [`DeliveryWebhook`] reads how messages fared into [`DeliveryUpdate`]s,
//! an [`InboundWebhook`] the messages people send in into
//! [`InboundMessage`]s, each once the request's signature is the
//! provider's.
//!
//! # Features
//!
//! None is on by default; with none, the crate is the traits, the message,
//! [`Disabled`] and [`Refusing`].
//!
//! - `zoho`: [`zoho::ZohoMail`] (email through ZeptoMail or Zoho CPaaS),
//!   [`zoho::ZohoWhatsApp`] (WhatsApp templates through Zoho CPaaS), and
//!   [`zoho::ZohoWebhook`], their delivery status.
//! - `meta`: [`meta::MetaWhatsApp`], WhatsApp through Meta's Cloud API, and
//!   its [`TemplateCatalog`]; [`meta::MetaWebhook`], delivery status and
//!   inbound messages.
//! - `mattermost`: [`mattermost::Mattermost`], posts in a channel.
//!
//! Each sender above is a [`SettingsCheck`] as well.
//!
//! - `testing`: [`testing::Recorder`], one provider of every channel that
//!   keeps what it is handed and answers as a test scripts it, for the tests
//!   of an application that sends.
//!
//! # Public dependencies
//!
//! - [`async-trait`](https://docs.rs/async-trait) 0.1: the channel traits are `#[async_trait]`, so they
//!   can be held as `dyn`. A provider written elsewhere implements them with
//!   it too.

#![warn(missing_docs)]

mod catalog;
mod error;
mod message;
mod webhook;

#[cfg(any(feature = "zoho", feature = "meta", feature = "mattermost"))]
mod http;
#[cfg(feature = "mattermost")]
pub mod mattermost;
#[cfg(feature = "meta")]
pub mod meta;
#[cfg(any(feature = "zoho", feature = "meta"))]
mod signature;
#[cfg(feature = "testing")]
pub mod testing;
#[cfg(feature = "zoho")]
pub mod zoho;

pub use async_trait::async_trait;
pub use catalog::{Category, NewTemplate, RemoteTemplate, TemplateCatalog};
pub use error::{Refusal, RefusalKind, SendError};
pub use message::{escape_html, render, variables_of, Body, Content, Message, Template, Variables};
pub use webhook::{
    Attachment, AttachmentKind, DeliveryStatus, DeliveryUpdate, DeliveryWebhook, InboundMessage,
    InboundWebhook, WebhookError, WebhookRequest, DEFAULT_MAX_BODY,
};

/// How long a provider waits for an answer before it gives a send up, unless
/// told otherwise.
pub const DEFAULT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Sends email.
#[async_trait]
pub trait Mailer: Send + Sync {
    /// Hands `message` to the provider; its recipient is an email address.
    async fn send(&self, message: &Message) -> Result<(), SendError>;
}

/// Sends WhatsApp messages.
#[async_trait]
pub trait WhatsApp: Send + Sync {
    /// Hands `message` to the provider; its recipient is a phone number in
    /// E.164 (`+15550100`).
    async fn send(&self, message: &Message) -> Result<(), SendError>;
}

/// Posts in a chat channel everybody in it reads.
#[async_trait]
pub trait Chat: Send + Sync {
    /// Posts `message`; its recipient is the channel.
    async fn post(&self, message: &Message) -> Result<(), SendError>;
}

/// Whether a provider takes the settings it was built with — its key, its
/// sender, its account — asked without sending anything, so an application
/// can check a channel's settings when they are saved rather than on the
/// first message.
///
/// A check sends nothing, so asking again is always safe. What its error
/// tells is whose answer it is:
///
/// - `Ok(())`: the provider took the settings.
/// - [`SendError::Refused`]: the provider refused them — a key it does not
///   know or that may not read what the check reads, a sender or an
///   account not the key's, where the provider tells, and its
///   [`RefusalKind`] says which. Each provider's `check` says what it asks.
/// - [`SendError::Failed`] (a 5xx, a 429, or a code of the provider's
///   saying it is busy), [`SendError::Timeout`],
///   [`SendError::Unreachable`]: the provider could not say; the settings
///   are neither right nor wrong yet.
/// - [`SendError::NotConfigured`]: the channel is off ([`Disabled`]).
#[async_trait]
pub trait SettingsCheck: Send + Sync {
    /// Asks the provider whether it takes the settings, sending nothing.
    async fn check(&self) -> Result<(), SendError>;
}

/// Nothing sends: every channel refuses with [`SendError::NotConfigured`].
/// What a channel is when it is off, so a message is refused and kept rather
/// than lost.
#[derive(Debug, Clone, Copy, Default)]
pub struct Disabled;

#[async_trait]
impl Mailer for Disabled {
    async fn send(&self, _: &Message) -> Result<(), SendError> {
        Err(SendError::NotConfigured("email".into()))
    }
}

#[async_trait]
impl WhatsApp for Disabled {
    async fn send(&self, _: &Message) -> Result<(), SendError> {
        Err(SendError::NotConfigured("whatsapp".into()))
    }
}

#[async_trait]
impl Chat for Disabled {
    async fn post(&self, _: &Message) -> Result<(), SendError> {
        Err(SendError::NotConfigured("chat".into()))
    }
}

#[async_trait]
impl TemplateCatalog for Disabled {
    async fn list(&self) -> Result<Vec<RemoteTemplate>, SendError> {
        Err(SendError::NotConfigured("templates".into()))
    }
    async fn create(&self, _: NewTemplate) -> Result<RemoteTemplate, SendError> {
        Err(SendError::NotConfigured("templates".into()))
    }
}

#[async_trait]
impl SettingsCheck for Disabled {
    async fn check(&self) -> Result<(), SendError> {
        Err(SendError::NotConfigured("settings".into()))
    }
}

/// Every send, listing and check refuses with the one [`SendError`] it was
/// made with: a channel whose settings could not give it a provider, so each
/// message is refused with why — a secret missing, a template gone — where
/// [`Disabled`] says only that the channel is off. Whether a caller asks
/// again is the error's [`is_transient`](SendError::is_transient), as from
/// any provider.
///
/// ```
/// use magic_channels::{Body, Mailer, Message, Refusing, SendError};
/// use std::sync::Arc;
///
/// # async fn run() {
/// let mailer: Arc<dyn Mailer> = Arc::new(Refusing::because(SendError::NotConfigured(
///     "the mail key is not set".into(),
/// )));
/// let err = mailer.send(&Message::new("ana@example.com", Body::text("Hi"))).await;
/// assert_eq!(err, Err(SendError::NotConfigured("the mail key is not set".into())));
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusing {
    error: SendError,
}

impl Refusing {
    /// A channel refusing everything with `error`.
    pub fn because(error: SendError) -> Self {
        Self { error }
    }

    /// The error it refuses with.
    pub fn error(&self) -> &SendError {
        &self.error
    }

    fn refuse<T>(&self) -> Result<T, SendError> {
        Err(self.error.clone())
    }
}

#[async_trait]
impl Mailer for Refusing {
    async fn send(&self, _: &Message) -> Result<(), SendError> {
        self.refuse()
    }
}

#[async_trait]
impl WhatsApp for Refusing {
    async fn send(&self, _: &Message) -> Result<(), SendError> {
        self.refuse()
    }
}

#[async_trait]
impl Chat for Refusing {
    async fn post(&self, _: &Message) -> Result<(), SendError> {
        self.refuse()
    }
}

#[async_trait]
impl TemplateCatalog for Refusing {
    async fn list(&self) -> Result<Vec<RemoteTemplate>, SendError> {
        self.refuse()
    }
    async fn create(&self, _: NewTemplate) -> Result<RemoteTemplate, SendError> {
        self.refuse()
    }
}

#[async_trait]
impl SettingsCheck for Refusing {
    async fn check(&self) -> Result<(), SendError> {
        self.refuse()
    }
}

impl DeliveryWebhook for Disabled {
    fn parse_status(&self, _: &WebhookRequest<'_>) -> Result<Vec<DeliveryUpdate>, WebhookError> {
        Err(WebhookError::NotConfigured("delivery status".into()))
    }
}

impl InboundWebhook for Disabled {
    fn parse_inbound(&self, _: &WebhookRequest<'_>) -> Result<Vec<InboundMessage>, WebhookError> {
        Err(WebhookError::NotConfigured("inbound messages".into()))
    }
}

#[cfg(all(
    doctest,
    feature = "zoho",
    feature = "meta",
    feature = "mattermost",
    feature = "testing"
))]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    async fn a_disabled_channel_refuses_as_not_configured() {
        let message = Message::new("someone", Body::text("hi"));
        let mailer: Arc<dyn Mailer> = Arc::new(Disabled);
        let whatsapp: Arc<dyn WhatsApp> = Arc::new(Disabled);
        let chat: Arc<dyn Chat> = Arc::new(Disabled);
        for err in [
            mailer.send(&message).await.unwrap_err(),
            whatsapp.send(&message).await.unwrap_err(),
            chat.post(&message).await.unwrap_err(),
            Disabled.list().await.unwrap_err(),
            Disabled.check().await.unwrap_err(),
        ] {
            assert!(matches!(err, SendError::NotConfigured(_)));
            assert!(!err.is_transient());
        }
        let status: Arc<dyn DeliveryWebhook> = Arc::new(Disabled);
        let inbound: Arc<dyn InboundWebhook> = Arc::new(Disabled);
        assert!(matches!(
            status.parse_status(&WebhookRequest::new(b"{}")),
            Err(WebhookError::NotConfigured(_))
        ));
        assert!(matches!(
            inbound.parse_inbound(&WebhookRequest::new(b"{}")),
            Err(WebhookError::NotConfigured(_))
        ));
    }

    #[tokio::test]
    async fn a_refusing_channel_refuses_everything_with_its_error() {
        let message = Message::new("someone", Body::text("hi"));
        for error in [
            SendError::NotConfigured("the WhatsApp template is gone".into()),
            SendError::Failed("busy".into()),
            SendError::refused(RefusalKind::KeyUnknown, "expired"),
        ] {
            let refusing = Refusing::because(error.clone());
            assert_eq!(refusing.error(), &error);
            let mailer: Arc<dyn Mailer> = Arc::new(refusing.clone());
            let whatsapp: Arc<dyn WhatsApp> = Arc::new(refusing.clone());
            let chat: Arc<dyn Chat> = Arc::new(refusing.clone());
            let catalog: Arc<dyn TemplateCatalog> = Arc::new(refusing.clone());
            let check: Arc<dyn SettingsCheck> = Arc::new(refusing);
            assert_eq!(mailer.send(&message).await, Err(error.clone()));
            assert_eq!(whatsapp.send(&message).await, Err(error.clone()));
            assert_eq!(chat.post(&message).await, Err(error.clone()));
            assert_eq!(catalog.list().await, Err(error.clone()));
            let template = NewTemplate::new("n", "en_US", "b");
            assert_eq!(catalog.create(template).await, Err(error.clone()));
            assert_eq!(check.check().await, Err(error.clone()));
            assert_eq!(
                check.check().await.unwrap_err().is_transient(),
                error.is_transient()
            );
        }
    }
}
