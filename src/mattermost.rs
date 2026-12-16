//! Mattermost: a post in a channel, by a bot's access token, at
//! `POST {url}/api/v4/posts`.
//!
//! Mattermost does not say what it refused: every refusal is
//! [`RefusalKind::Other`](crate::RefusalKind::Other).
//!
//! ```no_run
//! use magic_channels::mattermost::Mattermost;
//! use magic_channels::{Body, Chat, Message};
//!
//! # async fn run() -> Result<(), magic_channels::SendError> {
//! let chat = Mattermost::builder("<bot token>", "https://chat.example.com").build()?;
//! let message = Message::new("<channel id>", Body::text("Deploy {{version}} is out"))
//!     .with("version", "1.4.0");
//! chat.post(&message).await?;
//! # Ok(())
//! # }
//! ```

use crate::http::{base_url, client, exchange, plain, Secret};
use crate::{Chat, Content, Message, SendError, SettingsCheck, DEFAULT_TIMEOUT};
use async_trait::async_trait;
use reqwest::header::{HeaderValue, AUTHORIZATION};
use serde_json::{json, Value};
use std::time::Duration;

/// Posts to Mattermost channels: a [`Chat`]. A message's recipient is the
/// id of the channel it is posted in.
#[derive(Debug, Clone)]
pub struct Mattermost {
    http: reqwest::Client,
    url: String,
    authorization: HeaderValue,
}

/// How a [`Mattermost`] is made.
#[derive(Debug)]
pub struct MattermostBuilder {
    url: String,
    token: Secret,
    timeout: Duration,
}

impl Mattermost {
    /// Posts as the bot whose access token is `bot_token` to the server at
    /// `url`, waiting [`DEFAULT_TIMEOUT`] unless told.
    pub fn builder(bot_token: impl Into<String>, url: impl Into<String>) -> MattermostBuilder {
        MattermostBuilder {
            url: url.into(),
            token: Secret::new(bot_token.into()),
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

impl MattermostBuilder {
    /// How long a post waits for the server before it gives up.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The poster, or [`SendError::NotConfigured`] naming what it lacks.
    pub fn build(self) -> Result<Mattermost, SendError> {
        Ok(Mattermost {
            http: client(self.timeout)?,
            url: base_url(self.url, "the Mattermost URL")?,
            authorization: self
                .token
                .authorization("Bearer", "the Mattermost bot token")?,
        })
    }
}

#[async_trait]
impl Chat for Mattermost {
    /// Posts the message's body, rendered, in the channel it names. A
    /// template is [`SendError::Invalid`]: Mattermost holds none.
    async fn post(&self, message: &Message) -> Result<(), SendError> {
        let request = self
            .http
            .post(format!("{}/api/v4/posts", self.url))
            .header(AUTHORIZATION, self.authorization.clone())
            .json(&post_body(message)?);
        exchange(request, plain).await.map(drop)
    }
}

#[async_trait]
impl SettingsCheck for Mattermost {
    /// Reads the bot's own user with its token, `GET /api/v4/users/me`: a
    /// token the server does not know is [`SendError::Refused`]. The channel
    /// is each message's, so it is not checked.
    async fn check(&self) -> Result<(), SendError> {
        let request = self
            .http
            .get(format!("{}/api/v4/users/me", self.url))
            .header(AUTHORIZATION, self.authorization.clone());
        exchange(request, plain).await.map(drop)
    }
}

fn post_body(message: &Message) -> Result<Value, SendError> {
    let Content::Body(body) = &message.content else {
        return Err(SendError::Invalid(
            "a Mattermost post is a body, not a template".into(),
        ));
    };
    Ok(json!({
        "channel_id": message.recipient()?,
        "message": body.render(&message.variables)?.text,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Body, Template};

    #[test]
    fn a_post_is_the_rendered_text_in_its_channel() {
        let message = Message::new("town-square", Body::text("Hi {{name}}")).with("name", "Ana");
        assert_eq!(
            post_body(&message).unwrap(),
            json!({ "channel_id": "town-square", "message": "Hi Ana" })
        );
    }

    #[test]
    fn a_template_or_no_channel_is_invalid() {
        let template = Message::new("town-square", Template::new("t"));
        assert!(matches!(post_body(&template), Err(SendError::Invalid(_))));
        let nowhere = Message::new("", Body::text("Hi"));
        assert!(matches!(post_body(&nowhere), Err(SendError::Invalid(_))));
    }

    #[test]
    fn a_poster_needs_a_server_and_a_token() {
        assert_eq!(
            Mattermost::builder("token", "").build().unwrap_err(),
            SendError::NotConfigured("the Mattermost URL is not set".into())
        );
        assert_eq!(
            Mattermost::builder("", "https://chat.example.com/")
                .build()
                .unwrap_err(),
            SendError::NotConfigured("the Mattermost bot token is not set".into())
        );
    }
}
