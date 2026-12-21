//! CSS parse errors (non-fatal; parsing recovers and records them).
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CssError {
    pub message: String,
    pub offset: usize,
}

impl CssError {
    pub fn new(message: impl Into<String>, offset: usize) -> Self {
        CssError { message: message.into(), offset }
    }
}

impl fmt::Display for CssError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CSS error at byte {}: {}", self.offset, self.message)
    }
}

impl std::error::Error for CssError {}
