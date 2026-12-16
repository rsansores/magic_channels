/// Why a message was not handed to its provider.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SendError {
    /// The channel is off, or lacks a setting or a secret.
    #[error("not configured: {0}")]
    NotConfigured(String),
    /// The message cannot go as it is: a variable without a value, a mail
    /// without a subject, content the channel does not carry. Nothing was
    /// asked of the provider.
    #[error("invalid message: {0}")]
    Invalid(String),
    /// The provider answered and refused, or answered with something the
    /// crate will not act on (a redirect, a page link off its host, a listing
    /// that never ends): asking again is refused again. Its [`Refusal`]
    /// says what the provider said and, where the provider tells, what it
    /// refused.
    #[error("refused: {0}")]
    Refused(Refusal),
    /// The provider answered that it failed (a 5xx) or is busy (a 429, or a
    /// code of its own saying so): the message did not go, and asking again
    /// may well go through.
    #[error("provider failed: {0}")]
    Failed(String),
    /// The provider did not answer in time.
    #[error("timed out")]
    Timeout,
    /// The provider could not be reached, or its answer could not be read.
    #[error("unreachable: {0}")]
    Unreachable(String),
}

/// A provider's refusal: what it said, and what it refused when the
/// provider tells.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Refusal {
    /// What was refused, as the provider tells it; [`RefusalKind::Other`]
    /// when it does not, or the crate does not read it.
    pub kind: RefusalKind,
    /// What the provider said, in its own words.
    pub said: String,
}

impl Refusal {
    /// A refusal of `kind`, the provider having said `said`.
    pub fn new(kind: RefusalKind, said: impl Into<String>) -> Self {
        Self {
            kind,
            said: said.into(),
        }
    }

    /// A refusal the provider did not say the kind of.
    pub fn other(said: impl Into<String>) -> Self {
        Self::new(RefusalKind::Other, said)
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.said)
    }
}

/// What a provider refused, where it tells: what an application words for
/// a person instead of the provider's text. Each provider's module says
/// which of its answers it reads as which.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RefusalKind {
    /// The key or token: the provider does not know it, or it expired.
    KeyUnknown,
    /// The sender: an address or a domain the provider has not verified as
    /// the key's.
    SenderNotVerified,
    /// The account: the provider has not approved it to send yet.
    AccountNotApproved,
    /// Anything else, or a refusal the provider did not say the kind of.
    Other,
}

impl SendError {
    /// [`SendError::Refused`] of `kind`, the provider having said `said`.
    pub fn refused(kind: RefusalKind, said: impl Into<String>) -> Self {
        SendError::Refused(Refusal::new(kind, said))
    }

    /// What the provider refused, when it refused: `None` for any other
    /// error.
    pub fn refusal(&self) -> Option<&Refusal> {
        match self {
            SendError::Refused(refusal) => Some(refusal),
            _ => None,
        }
    }

    /// What a provider's non-2xx answer `status` is: [`SendError::Failed`]
    /// when it failed or is busy (a 5xx, a 429), [`SendError::Refused`]
    /// otherwise, of [`RefusalKind::Other`]; `said` is what it said. The
    /// classification every provider makes, so one written outside the
    /// crate makes it the same way.
    pub fn from_status(status: u16, said: impl Into<String>) -> Self {
        if (500..=599).contains(&status) || status == 429 {
            SendError::Failed(said.into())
        } else {
            SendError::refused(RefusalKind::Other, said)
        }
    }

    /// Whether the provider said the message did not go and asking again may
    /// send it. A timeout or a broken exchange is not: the provider may have
    /// sent it, and would send it twice.
    pub fn is_transient(&self) -> bool {
        matches!(self, SendError::Failed(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_provider_failing_or_busy_is_worth_asking_again_a_refusal_is_not() {
        let failed = SendError::from_status(500, "");
        assert!(matches!(failed, SendError::Failed(_)) && failed.is_transient());
        assert!(SendError::from_status(429, "").is_transient());
        let refused = SendError::from_status(400, "");
        assert_eq!(refused.refusal(), Some(&Refusal::other("")));
        assert!(!refused.is_transient());
        assert!(!SendError::Timeout.is_transient());
        assert!(!SendError::Unreachable("reset".into()).is_transient());
        assert_eq!(failed.refusal(), None);
    }

    #[test]
    fn a_refusal_prints_what_the_provider_said() {
        let err = SendError::refused(RefusalKind::SenderNotVerified, "SM_111");
        assert_eq!(err.to_string(), "refused: SM_111");
        assert_eq!(
            err.refusal().map(|r| r.kind),
            Some(RefusalKind::SenderNotVerified)
        );
    }

    #[test]
    fn only_a_provider_failing_is_worth_asking_again() {
        assert!(SendError::Failed("503".into()).is_transient());
        assert!(!SendError::Refused(Refusal::other("400")).is_transient());
        assert!(!SendError::NotConfigured("key".into()).is_transient());
        assert!(!SendError::Invalid("subject".into()).is_transient());
    }
}
