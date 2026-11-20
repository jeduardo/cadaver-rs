use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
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

pub(crate) struct DownloadPrompter<'a, P> {
    prompter: &'a mut P,
    progress_pending: bool,
}

impl<'a, P> DownloadPrompter<'a, P> {
    pub(crate) fn new(prompter: &'a mut P, show_progress: bool) -> Self {
        Self {
            prompter,
            progress_pending: show_progress,
        }
    }
}

impl<P: CredentialPrompter> CredentialPrompter for DownloadPrompter<'_, P> {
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
        if self.progress_pending
            && message.starts_with("Authentication required for WebDAV on server `")
        {
            self.progress_pending = false;
            self.prompter.display_message(" [.] ")?;
        }
        self.prompter.display_message(message)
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
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(local_path)
        .map_err(TransferError::LocalFile)?;
    download_to_file(session, remote_path, file, None, prompter)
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
    upload_body(session, remote_path, &body, &[], prompter)
}

/// Downloads a remote resource starting at the current local file length.
#[doc = "# Errors\nReturns `TransferError` for request or local file failures."]
pub fn resume_download(
    session: &mut DavSession,
    remote_path: &str,
    file: File,
    offset: u64,
    prompter: &mut impl CredentialPrompter,
) -> Result<DownloadSummary, TransferError> {
    download_to_file(session, remote_path, file, Some(offset), prompter)
}

pub(crate) fn download_for_edit(
    session: &mut DavSession,
    remote_path: &str,
    file: &mut File,
    prompter: &mut impl CredentialPrompter,
) -> Result<crate::session::DavResponse, TransferError> {
    let response = request_download(session, remote_path, None, prompter)?;
    if (200..300).contains(&response.status) {
        file.write_all(&response.body)
            .map_err(TransferError::LocalFile)?;
    }
    Ok(response)
}

pub(crate) fn upload_edit(
    session: &mut DavSession,
    file: &mut File,
    remote_path: &str,
    etag: Option<&str>,
    prompter: &mut impl CredentialPrompter,
) -> Result<UploadSummary, TransferError> {
    file.seek(SeekFrom::Start(0))
        .map_err(TransferError::LocalFile)?;
    let mut body = Vec::new();
    file.read_to_end(&mut body)
        .map_err(TransferError::LocalFile)?;
    let headers = etag.map_or_else(Vec::new, |etag| {
        vec![("If-Match".to_owned(), etag.to_owned())]
    });
    upload_body(session, remote_path, &body, &headers, prompter)
}

fn upload_body(
    session: &mut DavSession,
    remote_path: &str,
    body: &[u8],
    headers: &[(String, String)],
    prompter: &mut impl CredentialPrompter,
) -> Result<UploadSummary, TransferError> {
    let bytes_uploaded = download_size(body)?;
    let response = {
        let mut upload_prompter = UploadPrompter { prompter };
        session.request_with_headers("PUT", remote_path, headers, body, &mut upload_prompter)?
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

fn download_to_file(
    session: &mut DavSession,
    remote_path: &str,
    mut file: File,
    offset: Option<u64>,
    prompter: &mut impl CredentialPrompter,
) -> Result<DownloadSummary, TransferError> {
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

#[cfg(any(unix, windows))]
pub(crate) fn open_resume_destination(path: &Path) -> io::Result<File> {
    let before = regular_resume_metadata(path)?;
    #[cfg(unix)]
    let before_identity = {
        use std::os::unix::fs::MetadataExt;
        (before.dev(), before.ino())
    };
    #[cfg(windows)]
    let before_identity = same_file::Handle::from_path(path)?;
    let file = match open_resume_file(path) {
        Err(error) if is_resume_symlink_error(&error) => {
            return Err(non_regular_resume_file());
        }
        result => result?,
    };
    let after = file.metadata()?;
    #[cfg(unix)]
    let identity_matches = {
        use std::os::unix::fs::MetadataExt;
        before_identity == (after.dev(), after.ino())
    };
    #[cfg(windows)]
    let identity_matches = { same_file::Handle::from_file(file.try_clone()?)? == before_identity };
    if !after.is_file() {
        return Err(non_regular_resume_file());
    }
    if !identity_matches {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "resume destination changed while opening",
        ));
    }
    Ok(file)
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn open_resume_destination(_path: &Path) -> io::Result<File> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "safe resume-file opening is unavailable on this platform",
    ))
}

#[cfg(unix)]
fn open_resume_file(path: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, open};

    let descriptor = open(
        path,
        OFlags::WRONLY | OFlags::APPEND | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    )?;
    Ok(File::from(descriptor))
}

#[cfg(windows)]
fn open_resume_file(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    OpenOptions::new()
        .append(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(unix)]
fn is_resume_symlink_error(error: &io::Error) -> bool {
    error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error())
}

#[cfg(windows)]
fn is_resume_symlink_error(_error: &io::Error) -> bool {
    false
}

#[cfg(any(unix, windows))]
fn regular_resume_metadata(path: &Path) -> io::Result<Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_file() {
        Ok(metadata)
    } else {
        Err(non_regular_resume_file())
    }
}

#[cfg(any(unix, windows))]
fn non_regular_resume_file() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "resume destination is not a regular file",
    )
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
        TransferError, download_size, open_resume_destination, resume_offset,
        validate_resume_file_length, validate_resume_response, validate_resumed_response,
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

    #[cfg(unix)]
    #[test]
    fn resume_destination_rejects_symlinks() {
        use std::os::unix::fs::symlink;

        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("get current time")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "cadaver-resume-symlink-{}-{timestamp}",
            std::process::id()
        ));
        fs::create_dir(&directory).expect("create test directory");
        let target = directory.join("target");
        let link = directory.join("link");
        fs::write(&target, b"sentinel").expect("write sentinel");
        symlink(&target, &link).expect("create symlink");

        let result = open_resume_destination(&link);

        assert!(result.is_err());
        assert_eq!(
            b"sentinel".as_slice(),
            fs::read(&target).expect("read sentinel")
        );
        fs::remove_dir_all(directory).expect("remove test directory");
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
