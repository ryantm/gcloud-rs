use thiserror::Error;

pub type Result<T> = std::result::Result<T, GcloudError>;

#[derive(Debug, Error)]
pub enum GcloudError {
    #[error("{0}")]
    Message(String),

    #[error("ERROR: ({command}) {message}")]
    CommandError { command: String, message: String },

    #[error("ERROR: ({command}) unrecognized arguments: {args}")]
    UnrecognizedArguments { command: String, args: String },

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
}

impl GcloudError {
    pub fn exit_code(&self) -> i32 {
        match self {
            GcloudError::UnrecognizedArguments { .. } | GcloudError::InvalidArgument { .. } => 2,
            _ => 1,
        }
    }
}
