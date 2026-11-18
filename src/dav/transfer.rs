use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;

use reqwest::StatusCode;

use crate::{
    session::{DavSession, SessionError},
    terminal::{CredentialPrompter, TerminalError},
};

/// Reports the result of a completed single-file download.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DownloadSummary {
    /// Number of bytes written to the local file.
    pub bytes_written: u64,
    /// Number of authentication retries during the request.
    pub authentication_retries: usize,
}

/// Reports the result of a completed single-file upload.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UploadSummary {
    /// Number of bytes sent to the server.
    pub bytes_uploaded: u64,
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
    /// The server returned an invalid range for a resumed download.
    InvalidRangeResponse,
    /// The local file size did not match the requested resume offset.
    ResumeOffsetMismatch { expected: u64, actual: u64 },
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
            Self::InvalidRangeResponse => {
                formatter.write_str("Server returned an invalid byte range for resumed download")
            }
            Self::ResumeOffsetMismatch { expected, actual } => write!(
                formatter,
                "Resume offset does not match local file size: expected {expected} bytes, \
                 found {actual}"
            ),
            Self::LocalFile(error) => Display::fmt(error, formatter),
        }
    }
}

impl Error for TransferError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Session(error) => Some(error),
            Self::LocalFile(error) => Some(error),
            Self::HttpStatus { .. }
            | Self::InvalidSize
            | Self::InvalidRangeResponse
            | Self::ResumeOffsetMismatch { .. } => None,
        }
    }
}

impl From<SessionError> for TransferError {
    fn from(error: SessionError) -> Self {
        Self::Session(error)
    }
}

struct UploadPrompter<'a, P> {
    prompter: &'a mut P,
}

impl<P: CredentialPrompter> CredentialPrompter for UploadPrompter<'_, P> {
    fn prompt_username(&mut self, prompt: &str) -> Result<Option<String>, TerminalError> {
        self.prompter.prompt_username(prompt)
    }

    fn prompt_password(&mut self, prompt: &str) -> Result<Option<String>, TerminalError> {
        self.prompter.prompt_password(prompt)
    }

    fn confirm_certificate(&mut self, prompt: &str) -> Result<bool, TerminalError> {
        self.prompter.confirm_certificate(prompt)
    }

    fn display_message(&mut self, message: &str) -> Result<(), TerminalError> {
        if message.starts_with("Authentication required for WebDAV on server `") {
            self.prompter.display_message(" ")?;
        }
        self.prompter.display_message(message)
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
    download_with_offset(session, remote_path, local_path, None, prompter)
}

/// Uploads one local file to a remote resource.
#[doc = "# Errors\nReturns a transfer error for request, file, or server errors."]
pub fn upload(
    session: &mut DavSession,
    local_path: &Path,
    remote_path: &str,
    prompter: &mut impl CredentialPrompter,
) -> Result<UploadSummary, TransferError> {
    let body = std::fs::read(local_path).map_err(TransferError::LocalFile)?;
    let bytes_uploaded = download_size(&body)?;
    let response = {
        let mut upload_prompter = UploadPrompter { prompter };
        session.request_with_retry_message(
            "PUT",
            remote_path,
            &body,
            &mut upload_prompter,
            "Retrying: ",
        )?
    };
    if !(200..300).contains(&response.status) {
        return Err(TransferError::HttpStatus {
            status: response.status,
            path: remote_path.to_owned(),
            response_size: download_size(&response.body)?,
        });
    }
    Ok(UploadSummary {
        bytes_uploaded,
        authentication_retries: response.authentication_retries,
    })
}

/// Downloads a remote resource starting at the current local file length.
#[doc = "# Errors\nReturns `TransferError` for request or local file failures."]
pub fn resume_download(
    session: &mut DavSession,
    remote_path: &str,
    local_path: &Path,
    offset: u64,
    prompter: &mut impl CredentialPrompter,
) -> Result<DownloadSummary, TransferError> {
    download_with_offset(session, remote_path, local_path, Some(offset), prompter)
}

fn download_with_offset(
    session: &mut DavSession,
    remote_path: &str,
    local_path: &Path,
    offset: Option<u64>,
    prompter: &mut impl CredentialPrompter,
) -> Result<DownloadSummary, TransferError> {
    let mut file = match offset {
        Some(_) => OpenOptions::new().append(true).open(local_path),
        None => OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(local_path),
    }
    .map_err(TransferError::LocalFile)?;
    if let Some(offset) = offset {
        let actual_length = file.metadata().map_err(TransferError::LocalFile)?.len();
        validate_resume_file_length(actual_length, offset)?;
    }
    let response = request_download(session, remote_path, offset, prompter)?;
    let response_size = download_size(&response.body)?;
    if !(200..300).contains(&response.status) {
        return Err(TransferError::HttpStatus {
            status: response.status,
            path: remote_path.to_owned(),
            response_size,
        });
    }
    if let Some(offset) = offset {
        validate_resume_response(&response, offset)?;
        let actual_length = file.metadata().map_err(TransferError::LocalFile)?.len();
        validate_resume_file_length(actual_length, offset)?;
    }
    let bytes_written = response_size;
    file.write_all(&response.body)
        .map_err(TransferError::LocalFile)?;

    Ok(DownloadSummary {
        bytes_written,
        authentication_retries: response.authentication_retries,
    })
}

fn request_download(
    session: &mut DavSession,
    remote_path: &str,
    offset: Option<u64>,
    prompter: &mut impl CredentialPrompter,
) -> Result<crate::session::DavResponse, SessionError> {
    let response = send_download_request(session, remote_path, offset, prompter);
    match response {
        Err(SessionError::Request(_)) => {
            send_download_request(session, remote_path, offset, prompter)
        }
        result => result,
    }
}

fn send_download_request(
    session: &mut DavSession,
    remote_path: &str,
    offset: Option<u64>,
    prompter: &mut impl CredentialPrompter,
) -> Result<crate::session::DavResponse, SessionError> {
    match offset {
        Some(offset) => session.request_with_headers(
            "GET",
            remote_path,
            &[("Range".to_owned(), format!("bytes={offset}-"))],
            &[],
            prompter,
        ),
        None => {
            session.request_with_retry_message("GET", remote_path, &[], prompter, "Retrying [.\n")
        }
    }
}

fn validate_resume_file_length(actual: u64, expected: u64) -> Result<(), TransferError> {
    if actual == expected {
        Ok(())
    } else {
        Err(TransferError::ResumeOffsetMismatch { expected, actual })
    }
}

fn validate_resume_response(
    response: &crate::session::DavResponse,
    offset: u64,
) -> Result<(), TransferError> {
    if offset == 0 && response.status == 200 {
        return Ok(());
    }
    validate_resumed_response(response, offset)
}

fn validate_resumed_response(
    response: &crate::session::DavResponse,
    offset: u64,
) -> Result<(), TransferError> {
    let response_size = download_size(&response.body)?;
    let valid_range = response.status == 206
        && response
            .header("content-range")
            .and_then(|value| value.strip_prefix("bytes "))
            .and_then(|value| value.split_once('/'))
            .and_then(|(range, total)| {
                let (start, end) = range.split_once('-')?;
                let start = start.parse::<u64>().ok()?;
                let end = end.parse::<u64>().ok()?;
                let total = if total == "*" {
                    None
                } else {
                    Some(total.parse::<u64>().ok()?)
                };
                Some((start, end, total))
            })
            .is_some_and(|(start, end, total)| {
                let range_size = end.checked_sub(start).and_then(|size| size.checked_add(1));
                start == offset
                    && total.is_none_or(|total| end < total)
                    && range_size == Some(response_size)
            });
    if valid_range {
        Ok(())
    } else {
        Err(TransferError::InvalidRangeResponse)
    }
}

fn download_size(body: &[u8]) -> Result<u64, TransferError> {
    u64::try_from(body.len()).map_err(|_| TransferError::InvalidSize)
}

/// Returns the current size of a local file.
#[doc = "# Errors\nReturns the filesystem error if the path cannot be read."]
pub fn resume_offset(local_path: &Path) -> io::Result<u64> {
    std::fs::metadata(local_path).map(|metadata| metadata.len())
}

fn status_reason(status: u16) -> String {
    StatusCode::from_u16(status)
        .ok()
        .and_then(|status| status.canonical_reason().map(str::to_owned))
        .unwrap_or_else(|| "Unknown status".to_owned())
}

#[cfg(test)]
mod tests {
    #![expect(clippy::expect_used, reason = "test code")]

    use super::{
        TransferError, download_size, resume_offset, validate_resume_file_length,
        validate_resume_response, validate_resumed_response,
    };
    use crate::session::DavResponse;
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn empty_download_body_has_zero_size() {
        assert_eq!(download_size(&[]).expect("get empty body size"), 0);
    }

    #[test]
    fn resumed_download_rejects_a_file_length_mismatch() {
        assert!(matches!(
            validate_resume_file_length(7, 6),
            Err(TransferError::ResumeOffsetMismatch {
                expected: 6,
                actual: 7
            })
        ));
    }

    #[test]
    fn zero_offset_resume_rejects_a_nonempty_destination() {
        assert!(matches!(
            validate_resume_file_length(1, 0),
            Err(TransferError::ResumeOffsetMismatch {
                expected: 0,
                actual: 1
            })
        ));
    }

    #[test]
    fn zero_offset_resume_validates_partial_response_ranges() {
        let response = DavResponse {
            status: 206,
            headers: vec![("Content-Range".to_owned(), "bytes 1-3/4".to_owned())],
            body: b"abc".to_vec(),
            ..DavResponse::default()
        };

        assert!(matches!(
            validate_resume_response(&response, 0),
            Err(TransferError::InvalidRangeResponse)
        ));
    }

    #[test]
    fn resumed_download_rejects_a_server_that_ignores_the_range() {
        let response = DavResponse {
            status: 200,
            body: b"complete representation".to_vec(),
            ..DavResponse::default()
        };

        assert!(matches!(
            validate_resumed_response(&response, 6),
            Err(TransferError::InvalidRangeResponse)
        ));
    }

    #[test]
    fn resumed_download_rejects_a_range_start_that_does_not_match() {
        let response = DavResponse {
            status: 206,
            headers: vec![("Content-Range".to_owned(), "bytes 5-7/8".to_owned())],
            body: b"abc".to_vec(),
            ..DavResponse::default()
        };

        assert!(matches!(
            validate_resumed_response(&response, 6),
            Err(TransferError::InvalidRangeResponse)
        ));
    }

    #[test]
    fn resume_offset_uses_the_existing_file_length() {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("get current time")
            .as_nanos();
        let path = PathBuf::from(format!(
            "{}/cadaver-resume-offset-{}-{timestamp}",
            std::env::temp_dir().display(),
            std::process::id()
        ));
        fs::write(&path, b"prefix").expect("write test file");

        let offset = resume_offset(&path).expect("read resume offset");

        fs::remove_file(path).expect("remove test file");
        assert_eq!(offset, 6);
    }
}
