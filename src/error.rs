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
    /// that never ends): asking again is refused again.
    #[error("refused: {0}")]
    Refused(String),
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

impl SendError {
    /// What a provider's non-2xx answer `status` is: [`SendError::Failed`]
    /// when it failed or is busy (a 5xx, a 429), [`SendError::Refused`]
    /// otherwise; `said` is what it said. The classification every provider
    /// makes, so one written outside the crate makes it the same way.
    pub fn from_status(status: u16, said: impl Into<String>) -> Self {
        if (500..=599).contains(&status) || status == 429 {
            SendError::Failed(said.into())
        } else {
            SendError::Refused(said.into())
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
        assert!(matches!(refused, SendError::Refused(_)) && !refused.is_transient());
        assert!(!SendError::Timeout.is_transient());
        assert!(!SendError::Unreachable("reset".into()).is_transient());
    }

    #[test]
    fn only_a_provider_failing_is_worth_asking_again() {
        assert!(SendError::Failed("503".into()).is_transient());
        assert!(!SendError::Refused("400".into()).is_transient());
        assert!(!SendError::NotConfigured("key".into()).is_transient());
        assert!(!SendError::Invalid("subject".into()).is_transient());
    }
}
