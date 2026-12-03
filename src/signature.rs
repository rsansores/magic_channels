use crate::WebhookError;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::fmt;

/// A webhook's signing secret: never printed.
#[derive(Clone)]
pub(crate) struct Key(Vec<u8>);

impl Key {
    /// `value`, trimmed, or [`WebhookError::NotConfigured`] naming `what`
    /// when it is blank.
    pub(crate) fn new(value: &str, what: &str) -> Result<Self, WebhookError> {
        match value.trim() {
            "" => Err(WebhookError::NotConfigured(format!("{what} is not set"))),
            key => Ok(Self(key.as_bytes().to_vec())),
        }
    }

    /// The secret itself, to compare in constant time.
    #[cfg(feature = "meta")]
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// Whether `tag` is the HMAC-SHA256 of `message` under the key, compared
    /// in constant time.
    pub(crate) fn signed(&self, message: &[u8], tag: &[u8]) -> bool {
        let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(&self.0) else {
            return false;
        };
        mac.update(message);
        mac.verify_slice(tag).is_ok()
    }

    /// The HMAC-SHA256 of `message` under the key.
    #[cfg(test)]
    pub(crate) fn sign(&self, message: &[u8]) -> Vec<u8> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.0).expect("any key length");
        mac.update(message);
        mac.finalize().into_bytes().to_vec()
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// [`WebhookError::TooLarge`] when `body` is longer than `most` bytes.
pub(crate) fn bounded(body: &[u8], most: usize) -> Result<(), WebhookError> {
    if body.len() > most {
        Err(WebhookError::TooLarge(most))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_signs_and_checks_and_is_never_printed() {
        let key = Key::new(" s3cr3t\n", "the key").unwrap();
        assert_eq!(format!("{key:?}"), "<redacted>");
        let tag = key.sign(b"body");
        assert!(key.signed(b"body", &tag));
        assert!(!key.signed(b"bodY", &tag));
        assert!(!key.signed(b"body", &tag[..31]));
        assert!(!key.signed(b"body", &[]));
        assert_eq!(
            Key::new("  ", "the key").unwrap_err(),
            WebhookError::NotConfigured("the key is not set".into())
        );
    }

    #[test]
    fn a_body_past_the_bound_is_too_large() {
        assert!(bounded(b"1234", 4).is_ok());
        assert_eq!(bounded(b"12345", 4), Err(WebhookError::TooLarge(4)));
    }
}
