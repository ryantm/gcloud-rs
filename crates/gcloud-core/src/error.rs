use thiserror::Error;

pub type Result<T> = std::result::Result<T, GcloudError>;

#[derive(Debug, Error)]
pub enum GcloudError {
    #[error("{0}")]
    Message(String),

    #[error("ERROR: ({command}) {message}")]
    CommandError { command: String, message: String },

    #[error(
        "ERROR: ({command}) unrecognized arguments: {args} \n\nTo search the help text of gcloud commands, run:\n  gcloud help -- SEARCH_TERMS"
    )]
    UnrecognizedArguments { command: String, args: String },

    #[error("ERROR: ({command}) Invalid choice: '{choice}'.{detail}")]
    InvalidChoice {
        command: String,
        choice: String,
        detail: String,
    },

    #[error("ERROR: ({command}) argument {arg}: Must be specified.\n{usage}")]
    MissingRequiredArg {
        command: String,
        arg: String,
        usage: String,
    },

    #[error("{0}")]
    UsageError(String),

    #[error("ERROR: ({command}) argument {flag}: {message}")]
    InvalidArgument {
        command: String,
        flag: String,
        message: String,
    },

    #[error("ERROR: ({command}) {message}")]
    HttpError {
        command: String,
        status: u16,
        message: String,
    },

    #[error("ERROR: (gcloud) {0}")]
    AuthError(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("")]
    DryRun,
}

impl GcloudError {
    pub fn exit_code(&self) -> i32 {
        match self {
            GcloudError::DryRun => 0,
            GcloudError::UnrecognizedArguments { .. }
            | GcloudError::InvalidChoice { .. }
            | GcloudError::MissingRequiredArg { .. }
            | GcloudError::UsageError(_)
            | GcloudError::InvalidArgument { .. } => 2,
            _ => 1,
        }
    }
}
