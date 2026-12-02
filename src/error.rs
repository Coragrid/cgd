use std::fmt;
use std::io;

use crate::client::Problem;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ExitStatus {
    Success = 0,
    Usage = 2,
    Authentication = 3,
    Permission = 4,
    NotFound = 5,
    Conflict = 6,
    RateLimit = 7,
    Unavailable = 8,
    Timeout = 9,
    // Reserved by the published CLI exit taxonomy for future partial-result
    // operations even though the current alpha has no such command.
    #[allow(dead_code)]
    Partial = 10,
    Internal = 70,
    Interrupted = 130,
}

impl ExitStatus {
    pub const fn code(self) -> u8 {
        self as u8
    }
}

#[derive(Debug)]
pub enum CgdError {
    Usage(String),
    Configuration(String),
    Authentication(String),
    Permission(String),
    NotFound(String),
    Conflict(String),
    RateLimited(String),
    Unavailable(String),
    Timeout(String),
    Api(Box<Problem>),
    Transport(String),
    Decode(String),
    Io(io::Error),
    BrokenPipe,
    Interrupted,
    Internal(String),
    /// A response refused with 401, 403, 404 or 451 whose problem body
    /// cannot say so: a 451 whose body is not a problem, a problem that
    /// disagrees with the response's status or request ID, or a body lost
    /// in transit. The CLI reports `error` as it is (its message, request ID
    /// and exit status: a 451 whose body is not a problem exits 70, not 4);
    /// the terminal view counts the refusal by `status`.
    Refused {
        status: u16,
        error: Box<CgdError>,
    },
}

impl CgdError {
    pub fn exit_status(&self) -> ExitStatus {
        match self {
            Self::Usage(_) | Self::Configuration(_) => ExitStatus::Usage,
            Self::Authentication(_) => ExitStatus::Authentication,
            Self::Permission(_) => ExitStatus::Permission,
            Self::NotFound(_) => ExitStatus::NotFound,
            Self::Conflict(_) => ExitStatus::Conflict,
            Self::RateLimited(_) => ExitStatus::RateLimit,
            Self::Unavailable(_) | Self::Transport(_) => ExitStatus::Unavailable,
            Self::Timeout(_) => ExitStatus::Timeout,
            Self::Api(problem) => match problem.status {
                400 | 413 | 422 => ExitStatus::Usage,
                401 => ExitStatus::Authentication,
                // A 451 (`source_rights_restricted`) is a refusal like a 403:
                // the source is not cleared for this data, which no other
                // request changes.
                403 | 451 => ExitStatus::Permission,
                404 => ExitStatus::NotFound,
                409 => ExitStatus::Conflict,
                429 => ExitStatus::RateLimit,
                408 | 504 => ExitStatus::Timeout,
                503 if problem.code == "deadline_exceeded" => ExitStatus::Timeout,
                500..=503 => ExitStatus::Unavailable,
                _ => ExitStatus::Internal,
            },
            Self::Decode(_) | Self::Io(_) | Self::Internal(_) => ExitStatus::Internal,
            Self::BrokenPipe => ExitStatus::Success,
            Self::Interrupted => ExitStatus::Interrupted,
            Self::Refused { error, .. } => error.exit_status(),
        }
    }

    pub fn request_id(&self) -> Option<&str> {
        match self {
            Self::Api(problem) => Some(problem.request_id.as_str()),
            Self::Refused { error, .. } => error.request_id(),
            _ => None,
        }
    }
}

impl fmt::Display for CgdError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(message)
            | Self::Configuration(message)
            | Self::Authentication(message)
            | Self::Permission(message)
            | Self::NotFound(message)
            | Self::Conflict(message)
            | Self::RateLimited(message)
            | Self::Unavailable(message)
            | Self::Timeout(message)
            | Self::Transport(message)
            | Self::Decode(message)
            | Self::Internal(message) => formatter.write_str(message),
            // A 451 names its code (`source_rights_restricted`), which a caller
            // reports with the request ID; a smaller limit does not avoid it.
            Self::Api(problem) if problem.status == 451 => {
                write!(formatter, "{}: {}", problem.code, problem.detail)
            }
            Self::Api(problem) => write!(formatter, "{}: {}", problem.title, problem.detail),
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::BrokenPipe => formatter.write_str("output pipe closed"),
            Self::Interrupted => formatter.write_str("interrupted"),
            Self::Refused { error, .. } => error.fmt(formatter),
        }
    }
}

impl std::error::Error for CgdError {}

impl From<io::Error> for CgdError {
    fn from(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::BrokenPipe {
            Self::BrokenPipe
        } else {
            Self::Io(error)
        }
    }
}
