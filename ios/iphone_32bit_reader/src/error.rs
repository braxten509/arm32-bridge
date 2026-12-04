//! Error kinds, error values, and result helpers for the 32-bit Apple image reader.
//!
//! Used by every module in `guest32_image` and re-exported at the crate root for callers in
//! `src/iphone_32bit/`, `ios/src/iphone_32bit/`, `examples/inspect.rs`, and integration tests.
//! Depends only on the Rust standard library (`std::fmt` and `std::error::Error`).
//!
//! Main parts, in order: `ErrorKind`, `Error` and its trait implementations, the crate `Result`
//! alias, and the crate-internal `fail` constructor helper.

use std::fmt;

/// What sort of problem stopped the read or the plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The file ends before a field that must be there.
    Truncated,
    /// A field holds a value the format does not allow.
    Malformed,
    /// Arithmetic on file values left the range it must stay in.
    Overflow,
    /// The format allows it, but this reader does not handle it yet.
    Unsupported,
    /// The program slice is still encrypted (cryptid is not 0).
    Encrypted,
    /// No slice for 32-bit ARM in a universal file.
    NoMatchingSlice,
    /// A segment, symbol, library or segment index points at nothing valid.
    InvalidReference,
    /// An address lies outside the allowed guest window.
    OutOfRange,
    /// Two things claim the same addresses.
    Overlap,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Error {
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:?}: {}", self.kind, self.message)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn fail<T>(kind: ErrorKind, message: impl Into<String>) -> Result<T> {
    Err(Error::new(kind, message))
}
