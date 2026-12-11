//! Expected failures, worded for the person running the tool.

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Message(String),
    /// A local iPhone backup that must not leave the Mac.
    #[error("{0}")]
    BackupNotReady(String),
    /// Google no longer accepts the sign-in (revoked, expired, or never made).
    #[error("Sign in to Google again: {0}")]
    SignInNeeded(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn msg(text: impl Into<String>) -> Error {
        Error::Message(text.into())
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Error {
        Error::Message(err.to_string())
    }
}

/// Return early with a message.
#[macro_export]
macro_rules! bail {
    ($($arg:tt)*) => {
        return Err($crate::Error::Message(format!($($arg)*)))
    };
}
