//! The driver's error type.

use std::fmt;

/// Why the driver stopped. `Refused` carries the exact line the driver prints and the exit
/// status it exits with; the other variants are failures of the driver itself.
#[derive(Debug)]
pub enum Error {
    /// A check refused the run: the message is printed as it is.
    Refused {
        /// The message.
        message: String,
        /// The exit status.
        exit: i32,
    },
    /// An I/O error, with what was being done.
    Io {
        /// What was being done.
        context: String,
        /// The error.
        source: std::io::Error,
    },
    /// Any other failure, in words.
    Other(String),
    /// A module Lean did not accept: its build ran and failed, the message saying which. A
    /// negative control expects it of its mutant; anything else that stops a build does not count.
    NotChecked(String),
}

impl Error {
    /// A refusal with exit status 1.
    pub fn refused(message: impl Into<String>) -> Self {
        Self::Refused { message: message.into(), exit: 1 }
    }

    /// An I/O error with its context.
    pub fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io { context: context.into(), source }
    }

    /// The exit status the driver exits with.
    pub fn exit(&self) -> i32 {
        match self {
            Self::Refused { exit, .. } => *exit,
            _ => 1,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused { message, .. } => f.write_str(message),
            Self::Io { context, source } => write!(f, "{context}: {source}"),
            Self::Other(s) | Self::NotChecked(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for Error {}

impl From<solar_certify_schema::ReadError> for Error {
    fn from(e: solar_certify_schema::ReadError) -> Self {
        Self::Other(e.to_string())
    }
}

impl From<solar_certify_schema::WriteError> for Error {
    fn from(e: solar_certify_schema::WriteError) -> Self {
        Self::refused(e.to_string())
    }
}

/// The driver's result type.
pub type Result<T, E = Error> = std::result::Result<T, E>;
