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
//! # Features
//!
//! None is on by default; with none, the crate is the traits, the message
//! and [`Disabled`].
//!
//! - `zoho`: [`zoho::ZohoMail`] (email through ZeptoMail or Zoho CPaaS) and
//!   [`zoho::ZohoWhatsApp`] (WhatsApp templates through Zoho CPaaS).
//! - `meta`: [`meta::MetaWhatsApp`], WhatsApp through Meta's Cloud API, and
//!   its [`TemplateCatalog`].
//! - `mattermost`: [`mattermost::Mattermost`], posts in a channel.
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

#[cfg(any(feature = "zoho", feature = "meta", feature = "mattermost"))]
mod http;
#[cfg(feature = "mattermost")]
pub mod mattermost;
#[cfg(feature = "meta")]
pub mod meta;
#[cfg(feature = "zoho")]
pub mod zoho;

pub use async_trait::async_trait;
pub use catalog::{Category, NewTemplate, RemoteTemplate, TemplateCatalog};
pub use error::SendError;
pub use message::{render, variables_of, Body, Content, Message, Template, Variables};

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

#[cfg(all(doctest, feature = "zoho", feature = "meta", feature = "mattermost"))]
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
        ] {
            assert!(matches!(err, SendError::NotConfigured(_)));
            assert!(!err.is_transient());
        }
    }
}
