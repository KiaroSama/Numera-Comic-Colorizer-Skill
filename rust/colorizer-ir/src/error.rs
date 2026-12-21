use std::io;

pub type ColorizerResult<T> = Result<T, ColorizerError>;

#[derive(Debug, thiserror::Error)]
pub enum ColorizerError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("invalid work path: {0}")]
    InvalidPath(String),
    #[error("digest mismatch for {0}")]
    DigestMismatch(String),
    #[error("unsupported schema version {0}")]
    SchemaVersion(u32),
    #[error("stale revision: expected {expected}, got {actual}")]
    StaleRevision { expected: u64, actual: u64 },
    #[error("workspace is locked: {0}")]
    LockHeld(String),
    #[error("budget exhausted: {0}")]
    BudgetExhausted(String),
    #[error("invalid transition: {0}")]
    InvalidTransition(String),
    #[error("validation failed: {0}")]
    Validation(String),
    #[error("validation failed: {message}")]
    InstallerValidation {
        reason: &'static str,
        message: String,
    },
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("conflict: current human cast approval required for this job")]
    StaleCastApproval,
    #[error("duplicate key: {0}")]
    DuplicateKey(String),
    #[error("missing artifact: {0}")]
    MissingArtifact(String),
    #[error("unsupported input: {0}")]
    UnsupportedInput(String),
}

impl From<serde_json::Error> for ColorizerError {
    fn from(value: serde_json::Error) -> Self {
        Self::Validation(format!("JSON: {value}"))
    }
}

impl ColorizerError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io(_) => "IO",
            Self::InvalidPath(_) => "INVALID_PATH",
            Self::DigestMismatch(_) => "DIGEST_MISMATCH",
            Self::SchemaVersion(_) => "SCHEMA_VERSION",
            Self::StaleRevision { .. } => "STALE_REVISION",
            Self::LockHeld(_) => "LOCK_HELD",
            Self::BudgetExhausted(_) => "BUDGET_EXHAUSTED",
            Self::InvalidTransition(_) => "INVALID_TRANSITION",
            Self::Validation(_) | Self::InstallerValidation { .. } => "VALIDATION",
            Self::Conflict(_) | Self::StaleCastApproval => "CONFLICT",
            Self::DuplicateKey(_) => "DUPLICATE_KEY",
            Self::MissingArtifact(_) => "MISSING_ARTIFACT",
            Self::UnsupportedInput(_) => "UNSUPPORTED_INPUT",
        }
    }

    pub fn installer_reason(&self) -> Option<&'static str> {
        match self {
            Self::InstallerValidation { reason, .. } => Some(*reason),
            _ => None,
        }
    }
}
