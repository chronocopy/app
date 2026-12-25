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

impl Code {
    /// The exit code of a command that stopped with this error.
    pub const fn exit(self) -> Exit {
        match self {
            Self::ConfirmationRequired => Exit::ConfirmationRequired,
            _ => Exit::Error,
        }
    }
}

/// How a command ended. This is the contract with scripts: a number is never renumbered or reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Exit {
    Success = 0,
    Error = 1,
    Warnings = 2,
    Damaged = 3,
    ConfirmationRequired = 4,
    Stale = 5,
}

impl Exit {
    pub const ALL: [Self; 6] =
        [Self::Success, Self::Error, Self::Warnings, Self::Damaged, Self::ConfirmationRequired, Self::Stale];

    pub const fn code(self) -> u8 {
        self as u8
    }

    pub const fn meaning(self) -> &'static str {
        match self {
            Self::Success => "Success",
            Self::Error => "Error, nothing changed (bad usage, bad config, NAS unreachable, lock held)",
            Self::Warnings => "Finished with warnings (skipped files, missing source carried forward)",
            Self::Damaged => "`check` found missing or damaged data",
            Self::ConfirmationRequired => "A confirmation was needed but not given",
            Self::Stale => {
                "`snapshots` or `status` was given `--max-age` and the newest snapshot is older than that, or there is none"
            }
        }
    }
}

impl Failure {
    pub fn new(code: Code, message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self { code, message: message.into(), hint: hint.into() }
    }

    /// Any error as a failure to show, with the causes below it in the message.
    pub fn of(error: &anyhow::Error) -> Self {
        match error.downcast_ref::<Self>() {
            Some(failure) => {
                let causes: String = error.chain().skip(1).map(|cause| format!(": {cause}")).collect();
                Self { message: format!("{}{causes}", failure.message), ..failure.clone() }
            }
            None => Self::new(Code::Error, format!("{error:#}"), ""),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Scripts depend on these numbers.
    #[test]
    fn exit_codes_never_change() {
        let codes: Vec<u8> = Exit::ALL.iter().map(|exit| exit.code()).collect();
        assert_eq!(codes, [0, 1, 2, 3, 4, 5]);
        assert_eq!(Code::ConfirmationRequired.exit(), Exit::ConfirmationRequired);
        for code in [Code::Usage, Code::Config, Code::Repository, Code::Unreachable, Code::Locked, Code::NotFound] {
            assert_eq!(code.exit(), Exit::Error);
        }
    }
}
