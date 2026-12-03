use crate::SendError;
use std::fmt;
use std::time::Duration;

/// How long a provider has to answer a send unless told otherwise.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// A credential: kept, sent, never printed.
#[derive(Clone)]
pub(crate) struct Secret(String);

impl Secret {
    pub(crate) fn new(value: String) -> Self {
        Self(value)
    }

    /// The secret, or [`SendError::NotConfigured`] naming `what` when it is
    /// blank.
    pub(crate) fn required(self, what: &str) -> Result<Self, SendError> {
        if self.0.trim().is_empty() {
            Err(SendError::NotConfigured(format!("{what} is not set")))
        } else {
            Ok(self)
        }
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// `value`, or [`SendError::NotConfigured`] naming `what` when it is blank.
pub(crate) fn required(value: String, what: &str) -> Result<String, SendError> {
    if value.trim().is_empty() {
        Err(SendError::NotConfigured(format!("{what} is not set")))
    } else {
        Ok(value)
    }
}

/// `url` without the slashes it ends with, or [`SendError::NotConfigured`]
/// naming `what` when it is blank.
pub(crate) fn base_url(url: String, what: &str) -> Result<String, SendError> {
    required(url.trim_end_matches('/').to_string(), what)
}

/// An HTTP client whose every request gives up after `timeout`.
pub(crate) fn client(timeout: Duration) -> Result<reqwest::Client, SendError> {
    reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|e| SendError::NotConfigured(format!("the HTTP client: {e}")))
}

/// Sends `request`: `Ok` on a 2xx; otherwise the answer told apart, with
/// what the provider said in it as `said` reads its body.
pub(crate) async fn exchange(
    request: reqwest::RequestBuilder,
    said: fn(&str) -> String,
) -> Result<reqwest::Response, SendError> {
    let response = request.send().await.map_err(transport)?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body = response.text().await.unwrap_or_default();
    Err(unanswered(
        status,
        format!("HTTP {status}: {}", said(&body)),
    ))
}

/// What a failed HTTP exchange is, as a [`SendError`].
fn transport(e: reqwest::Error) -> SendError {
    if e.is_timeout() {
        SendError::Timeout
    } else {
        SendError::Unreachable(e.without_url().to_string())
    }
}

/// The first 300 characters of `body`, trimmed.
pub(crate) fn start_of(body: &str) -> String {
    body.trim().chars().take(300).collect()
}

/// What a non-2xx `status` is: the provider failing or busy, or refusing.
fn unanswered(status: reqwest::StatusCode, said: String) -> SendError {
    if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        SendError::Failed(said)
    } else {
        SendError::Refused(said)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn a_provider_failing_or_busy_is_worth_asking_again_a_refusal_is_not() {
        use reqwest::StatusCode;
        let failed = unanswered(StatusCode::INTERNAL_SERVER_ERROR, String::new());
        assert!(matches!(failed, SendError::Failed(_)) && failed.is_transient());
        assert!(unanswered(StatusCode::TOO_MANY_REQUESTS, String::new()).is_transient());
        let refused = unanswered(StatusCode::BAD_REQUEST, String::new());
        assert!(matches!(refused, SendError::Refused(_)) && !refused.is_transient());
        assert!(!SendError::Timeout.is_transient());
        assert!(!SendError::Unreachable("reset".into()).is_transient());
    }

    #[test]
    fn a_secret_is_never_printed() {
        let secret = Secret::new("s3cr3t".into()).required("the key").unwrap();
        assert_eq!(format!("{secret:?}"), "<redacted>");
        assert_eq!(
            Secret::new("  ".into()).required("the key").unwrap_err(),
            SendError::NotConfigured("the key is not set".into())
        );
    }

    /// A server that reads a request and then never answers.
    async fn silent_server() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = socket.read(&mut buf).await;
            tokio::time::sleep(Duration::from_secs(30)).await;
            let _ = socket.shutdown().await;
        });
        format!("http://{addr}")
    }

    /// A provider that does not answer in time is a timeout, which is never
    /// worth asking again: it may have sent the message.
    #[tokio::test]
    async fn a_provider_silent_past_the_timeout_is_a_timeout_never_transient() {
        let url = silent_server().await;
        let http = client(Duration::from_millis(200)).unwrap();
        let err = exchange(http.post(url), start_of)
            .await
            .expect_err("timed out");
        assert_eq!(err, SendError::Timeout);
        assert!(!err.is_transient());
    }

    #[tokio::test]
    async fn a_provider_nobody_listens_for_is_unreachable() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let http = client(Duration::from_secs(2)).unwrap();
        let err = exchange(http.post(format!("http://{addr}")), start_of)
            .await
            .expect_err("unreachable");
        assert!(matches!(err, SendError::Unreachable(_)), "{err:?}");
        assert!(!err.is_transient());
    }
}
