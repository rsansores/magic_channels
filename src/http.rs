use crate::{RefusalKind, SendError};
use reqwest::header::HeaderValue;
use reqwest::StatusCode;
use std::fmt;
use std::time::Duration;

/// A credential as the caller handed it: kept until the provider is built,
/// never printed.
pub(crate) struct Secret(String);

impl Secret {
    pub(crate) fn new(value: String) -> Self {
        Self(value)
    }

    /// The `Authorization` header `scheme <secret>`, or
    /// [`SendError::NotConfigured`] naming `what` when the secret is blank or
    /// cannot be a header. Whitespace around it (a key read from a file ends
    /// in a newline) is no part of it.
    pub(crate) fn authorization(self, scheme: &str, what: &str) -> Result<HeaderValue, SendError> {
        let value = self.0.trim();
        if value.is_empty() {
            return Err(SendError::NotConfigured(format!("{what} is not set")));
        }
        let mut header = HeaderValue::from_str(&format!("{scheme} {value}")).map_err(|_| {
            SendError::NotConfigured(format!("{what} holds a character no header can carry"))
        })?;
        header.set_sensitive(true);
        Ok(header)
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// `value`, trimmed, or [`SendError::NotConfigured`] naming `what` when it is
/// blank.
pub(crate) fn required(value: String, what: &str) -> Result<String, SendError> {
    match value.trim() {
        "" => Err(SendError::NotConfigured(format!("{what} is not set"))),
        trimmed => Ok(trimmed.to_string()),
    }
}

/// `url` without the slashes it ends with, or [`SendError::NotConfigured`]
/// naming `what` when it is blank or not a base a path can follow: an
/// `http(s)` URL with a host, and no query, fragment or credentials.
pub(crate) fn base_url(url: String, what: &str) -> Result<String, SendError> {
    let url = required(url, what)?.trim_end_matches('/').to_string();
    let base = |u: &reqwest::Url| {
        matches!(u.scheme(), "http" | "https")
            && u.has_host()
            && u.query().is_none()
            && u.fragment().is_none()
            && u.username().is_empty()
            && u.password().is_none()
    };
    match reqwest::Url::parse(&url) {
        Ok(parsed) if base(&parsed) => Ok(url),
        _ => Err(SendError::NotConfigured(format!(
            "{what} is not an http(s) URL: {url}"
        ))),
    }
}

/// An HTTP client whose every request gives up after `timeout`, and follows
/// no redirect: a provider's 3xx is an answer, not a new place to send to.
pub(crate) fn client(timeout: Duration) -> Result<reqwest::Client, SendError> {
    reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| SendError::NotConfigured(format!("the HTTP client: {e}")))
}

/// What a provider answered.
pub(crate) enum Answer {
    /// A 2xx.
    Success(reqwest::Response),
    /// Any other status, and the body it came with, or why it could not be
    /// read.
    Other(StatusCode, Result<String, SendError>),
}

/// Sends `request` and reads what came back, failing only when nothing did.
pub(crate) async fn answer(request: reqwest::RequestBuilder) -> Result<Answer, SendError> {
    let response = request.send().await.map_err(transport)?;
    let status = response.status();
    if status.is_success() {
        return Ok(Answer::Success(response));
    }
    Ok(Answer::Other(
        status,
        response.text().await.map_err(transport),
    ))
}

/// Sends `request`: `Ok` on a 2xx; otherwise the answer, told apart by
/// `refusal` from its status and its body.
pub(crate) async fn exchange(
    request: reqwest::RequestBuilder,
    refusal: fn(StatusCode, &str) -> SendError,
) -> Result<reqwest::Response, SendError> {
    match answer(request).await? {
        Answer::Success(response) => Ok(response),
        // A body that cannot be read leaves the status to tell it apart.
        Answer::Other(status, body) => Err(refusal(status, &body.unwrap_or_default())),
    }
}

/// A non-2xx answer told apart by its status ([`SendError::from_status`]),
/// `said` being what the provider said in it.
pub(crate) fn refused(status: StatusCode, said: &str) -> SendError {
    refused_as(status, RefusalKind::Other, said)
}

/// [`refused`], a refusal being of `kind`: what the provider's answer says
/// it refused.
pub(crate) fn refused_as(status: StatusCode, kind: RefusalKind, said: &str) -> SendError {
    match SendError::from_status(status.as_u16(), answered(status, said)) {
        SendError::Refused(refusal) => SendError::refused(kind, refusal.said),
        other => other,
    }
}

/// What a provider answered with `status`, saying `said`, as every error
/// tells it.
pub(crate) fn answered(status: StatusCode, said: &str) -> String {
    format!("HTTP {status}: {said}")
}

/// [`refused`], with the start of the body as what was said: the refusal of
/// a provider whose answers have no shape the crate reads.
pub(crate) fn plain(status: StatusCode, body: &str) -> SendError {
    refused(status, &start_of(body))
}

/// What a failed HTTP exchange, or a failed read of its answer, is.
pub(crate) fn transport(e: reqwest::Error) -> SendError {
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn a_secret_is_a_sensitive_header_never_printed() {
        let secret = Secret::new("s3cr3t\n".into());
        assert_eq!(format!("{secret:?}"), "<redacted>");
        let header = secret.authorization("Bearer", "the key").unwrap();
        assert!(header.is_sensitive());
        assert_eq!(header.to_str().unwrap(), "Bearer s3cr3t");
        assert!(!format!("{header:?}").contains("s3cr3t"));
        assert_eq!(
            Secret::new("  ".into())
                .authorization("Bearer", "the key")
                .unwrap_err(),
            SendError::NotConfigured("the key is not set".into())
        );
        assert!(matches!(
            Secret::new("a\nb".into()).authorization("Bearer", "the key"),
            Err(SendError::NotConfigured(_))
        ));
    }

    #[test]
    fn a_url_without_a_scheme_or_a_host_is_not_configured() {
        assert_eq!(
            base_url(" https://api.example.com/ ".into(), "the URL").unwrap(),
            "https://api.example.com"
        );
        assert_eq!(
            base_url("https://api.example.com/v24.0/".into(), "the URL").unwrap(),
            "https://api.example.com/v24.0"
        );
        for wrong in [
            "api.example.com",
            "ftp://api.example.com",
            "https://",
            "",
            "https://api.example.com?x=1",
            "https://api.example.com#part",
            "https://user:pass@api.example.com",
        ] {
            assert!(
                matches!(
                    base_url(wrong.into(), "the URL"),
                    Err(SendError::NotConfigured(_))
                ),
                "{wrong}"
            );
        }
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
        let err = exchange(http.post(url), plain)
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
        let err = exchange(http.post(format!("http://{addr}")), plain)
            .await
            .expect_err("unreachable");
        assert!(matches!(err, SendError::Unreachable(_)), "{err:?}");
        assert!(!err.is_transient());
    }
}
