use serde::{Serialize, Serializer, ser::SerializeStruct};

#[derive(Clone, Debug, thiserror::Error)]
pub enum EngineError {
    #[error("Select a container engine to continue.")]
    NoEngine,
    #[error("{engine} isn't ready.")]
    NotReady { engine: String, detail: String },
    #[error("The active engine changed before this request finished. Try again.")]
    EngineChanged,
    #[error("{0}")]
    Unsupported(String),
    #[error("{message}")]
    Command { message: String, detail: Option<String> },
    #[error("The engine didn't respond within {0} seconds.")]
    Timeout(u64),
    #[error("Cancelled.")]
    Cancelled,
    #[error("{0}")]
    InvalidInput(String),
    #[error("{0}")]
    Io(String),
    /// WSL reports its container session in the wrong state (`ERROR_INVALID_STATE`); restarting the
    /// engine clears it.
    #[error("The engine's session is stuck. Restarting the engine usually fixes it.")]
    SessionStuck,
    /// An organization's policy refuses it: a registry `registries.allow` leaves out, or an image
    /// `registries.requireSigned` can't verify. The message names the key and the registry.
    #[error("{0}")]
    Blocked(String),
    /// kubectl couldn't reach a cluster. The message says why in a sentence; the detail keeps
    /// kubectl's own words, and `reach` lets the window word it in its language.
    #[error("{}", reach.sentence())]
    Unreachable { reach: crate::kube::reach::Reach, detail: Option<String> },
}

impl EngineError {
    /// kubectl couldn't reach a cluster for `reach`'s reason, as it said in `said`.
    pub fn unreachable(reach: crate::kube::reach::Reach, said: impl Into<String>) -> EngineError {
        let said = said.into();
        EngineError::Unreachable { reach, detail: (!said.trim().is_empty()).then_some(said) }
    }

    pub fn code(&self) -> &'static str {
        match self {
            EngineError::NoEngine => "noEngine",
            EngineError::NotReady { .. } => "notReady",
            EngineError::EngineChanged => "engineChanged",
            EngineError::Unsupported(_) => "unsupported",
            EngineError::Command { .. } => "command",
            EngineError::Timeout(_) => "timeout",
            EngineError::Cancelled => "cancelled",
            EngineError::InvalidInput(_) => "invalidInput",
            EngineError::Io(_) => "io",
            EngineError::SessionStuck => "sessionStuck",
            EngineError::Blocked(_) => "blocked",
            EngineError::Unreachable { .. } => "unreachable",
        }
    }

    pub fn detail(&self) -> Option<&str> {
        match self {
            EngineError::NotReady { detail, .. } => Some(detail),
            EngineError::Command { detail, .. } | EngineError::Unreachable { detail, .. } => detail.as_deref(),
            _ => None,
        }
    }
}

impl Serialize for EngineError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let reach = match self {
            EngineError::Unreachable { reach, .. } => Some(reach),
            _ => None,
        };
        let mut s = serializer.serialize_struct("EngineError", if reach.is_some() { 4 } else { 3 })?;
        s.serialize_field("code", self.code())?;
        s.serialize_field("message", &self.to_string())?;
        s.serialize_field("detail", &self.detail())?;
        if let Some(reach) = reach {
            s.serialize_field("reach", reach)?;
        }
        s.end()
    }
}

impl From<std::io::Error> for EngineError {
    fn from(e: std::io::Error) -> Self {
        EngineError::Io(e.to_string())
    }
}

pub type EngineResult<T> = Result<T, EngineError>;
