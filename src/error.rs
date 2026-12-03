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
    /// The provider answered and refused: asking again is refused again.
    #[error("refused: {0}")]
    Refused(String),
    /// The provider answered that it failed (a 5xx) or is busy (a 429): the
    /// message did not go, and asking again may well go through.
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
    fn only_a_provider_failing_is_worth_asking_again() {
        assert!(SendError::Failed("503".into()).is_transient());
        assert!(!SendError::Timeout.is_transient());
        assert!(!SendError::Unreachable("reset".into()).is_transient());
        assert!(!SendError::Refused("400".into()).is_transient());
        assert!(!SendError::NotConfigured("key".into()).is_transient());
        assert!(!SendError::Invalid("subject".into()).is_transient());
    }
}
