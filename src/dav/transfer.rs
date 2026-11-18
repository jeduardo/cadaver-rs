use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;

use reqwest::StatusCode;

use crate::{
    session::{DavSession, SessionError},
    terminal::CredentialPrompter,
};

/// Reports the result of a completed single-file download.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DownloadSummary {
    /// Number of bytes written to the local file.
    pub bytes_written: u64,
    /// Number of authentication retries during the request.
    pub authentication_retries: usize,
}

/// Reports a path, request, server, or local file error.
#[derive(Debug)]
pub enum TransferError {
    /// The `WebDAV` request failed.
    Session(SessionError),
    /// The server returned a non-success HTTP status.
    HttpStatus {
        status: u16,
        path: String,
        response_size: u64,
    },
    /// The response body size could not be represented as a file size.
    InvalidSize,
    /// The local file could not be written.
    LocalFile(io::Error),
}

impl Display for TransferError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Session(error) => Display::fmt(error, formatter),
            Self::HttpStatus { status, path, .. } => {
                let display_path = crate::output::escape_terminal_controls(path);
                write!(
                    formatter,
                    "Could not download `{display_path}': {}",
                    status_reason(*status)
                )
            }
            Self::InvalidSize => formatter.write_str("Downloaded file is too large"),
            Self::LocalFile(error) => Display::fmt(error, formatter),
        }
    }
}

impl Error for TransferError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Session(error) => Some(error),
            Self::LocalFile(error) => Some(error),
            Self::HttpStatus { .. } | Self::InvalidSize => None,
        }
    }
}

impl From<SessionError> for TransferError {
    fn from(error: SessionError) -> Self {
        Self::Session(error)
    }
}

/// Downloads one remote resource to a local file.
#[doc = "# Errors\nReturns `TransferError` for request or local write failures."]
pub fn download(
    session: &mut DavSession,
    remote_path: &str,
    local_path: &Path,
    prompter: &mut impl CredentialPrompter,
) -> Result<DownloadSummary, TransferError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(local_path)
        .map_err(TransferError::LocalFile)?;
    let response =
        session.request_with_retry_message("GET", remote_path, &[], prompter, "Retrying [.\n")?;
    let response_size =
        u64::try_from(response.body.len()).map_err(|_| TransferError::InvalidSize)?;
    if !(200..300).contains(&response.status) {
        return Err(TransferError::HttpStatus {
            status: response.status,
            path: remote_path.to_owned(),
            response_size,
        });
    }
    let bytes_written = response_size;
    file.write_all(&response.body)
        .map_err(TransferError::LocalFile)?;

    Ok(DownloadSummary {
        bytes_written,
        authentication_retries: response.authentication_retries,
    })
}

fn status_reason(status: u16) -> String {
    StatusCode::from_u16(status)
        .ok()
        .and_then(|status| status.canonical_reason().map(str::to_owned))
        .unwrap_or_else(|| "Unknown status".to_owned())
}
