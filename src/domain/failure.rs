use std::fmt;

/// An error the user can act on: what failed, and what to do next.
#[derive(Debug, Clone)]
pub struct Failure {
    pub code: Code,
    pub message: String,
    pub hint: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    Usage,
    Config,
    Repository,
    Unreachable,
    Locked,
    NotFound,
    ConfirmationRequired,
    Interrupted,
    Error,
}

impl Failure {
    pub fn new(code: Code, message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self { code, message: message.into(), hint: hint.into() }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.hint.as_str() {
            "" => f.write_str(&self.message),
            hint => write!(f, "{}. {hint}", self.message.trim_end_matches('.')),
        }
    }
}

impl std::error::Error for Failure {}
