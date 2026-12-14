use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpecError {
    Unreadable(String),
    Refused { at: String, detail: String },
}

impl fmt::Display for SpecError {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        match self {
            SpecError::Unreadable(problem) => write!(formatter, "Spec text: {problem}"),
            SpecError::Refused { at, detail } => write!(formatter, "Spec {at}: {detail}"),
        }
    }
}

impl std::error::Error for SpecError {}

pub type Compiled<T> = Result<T, SpecError>;

pub fn fail<T>(at: impl Into<String>, detail: impl Into<String>) -> Compiled<T> {
    Err(SpecError::Refused {
        at: at.into(),
        detail: detail.into(),
    })
}
