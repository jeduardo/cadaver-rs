use std::{
    collections::VecDeque,
    env,
    error::Error,
    fmt::{self, Display, Formatter, Write as FmtWrite},
    fs,
    io::{Cursor, Read},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender, SyncSender},
    },
    thread,
};

use aes::{Aes128, Aes192, Aes256};
use cbc::cipher::{BlockCipherDecrypt, BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
use crown::{
    pkcs12::{Bag, Pfx},
    x509::{keys::PrivateKeyInfo, pbe::decrypt_private_key},
};
use des::{Des, TdesEde2, TdesEde3};
use md5::Md5;
use pkcs8::{DecodePrivateKey, EncodePrivateKey, PrivateKeyInfoOwned};
use reqwest::{
    Method, Url,
    blocking::{Client, Response},
    header::{HeaderName, HeaderValue},
};
use rustls::{
    ClientConfig, DigitallySignedStruct, Error as TlsError, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{
        CertificateDer, PrivateKeyDer, PrivatePkcs1KeyDer, PrivatePkcs8KeyDer, PrivateSec1KeyDer,
        ServerName, UnixTime,
    },
};
use rustls_pemfile::private_key as pem_private_key;
use rustls_platform_verifier::Verifier;
use sha2::{Digest, Sha256};
use x509_parser::{
    asn1_rs::Tag,
    certificate::X509Certificate,
    extensions::GeneralName,
    parse_x509_certificate,
    x509::{AttributeTypeAndValue, X509Name},
};
use zeroize::Zeroizing;

use crate::{
    config::ConnectionOptions,
    dav::locks::{Lock, LockDepth},
    output,
    terminal::{CredentialPrompter, TerminalError},
};

const AUTHENTICATION_RETRIES: usize = 2;
const DEFAULT_PROXY_PORT: &str = "8080";
const MAX_RESPONSE_BODY_SIZE: usize = 64 * 1024 * 1024;
#[cfg(feature = "readline")]
const AUTHENTICATION_ABORT_LINE_ENDING: &str = "\n\r";
#[cfg(not(feature = "readline"))]
const AUTHENTICATION_ABORT_LINE_ENDING: &str = "\r";

#[derive(Debug)]
#[non_exhaustive]
pub enum SessionError {
    InvalidUrl(String),
    InvalidProxy(String),
    Connect {
        host: String,
        port: String,
        detail: String,
    },
    ProxyConnect {
        host: String,
        port: String,
        detail: String,
    },
    Dns {
        host: String,
    },
    Request(String),
    UnsupportedLegacyPemCipher(String),
    TlsHandshake(String),
    HttpStatus {
        status: u16,
        reason: String,
        path: String,
    },
    NotWebDav {
        status: u16,
        reason: String,
        path: String,
    },
    AuthenticationRejected {
        path: String,
    },
    AuthenticationAborted {
        path: String,
    },
    CertificateRejected(String),
    Terminal(TerminalError),
}

impl Display for SessionError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl(message) | Self::InvalidProxy(message) | Self::Request(message) => {
                formatter.write_str(message)
            }
            Self::UnsupportedLegacyPemCipher(cipher) => {
                let cipher = output::escape_terminal_controls(cipher);
                write!(formatter, "Unsupported encrypted PEM cipher `{cipher}'")
            }
            Self::TlsHandshake(message) => {
                write!(formatter, "Could not open collection:\n{message}")
            }
            Self::Connect { host, port, detail } => write!(
                formatter,
                "Could not connect to `{host}' on port {port}:\n\
                 Could not connect to server: {detail}"
            ),
            Self::ProxyConnect { host, port, detail } => write!(
                formatter,
                "Could not connect to `{host}' on port {port}:\n\
                 Could not connect to proxy server: {detail}"
            ),
            Self::Dns { host } => {
                write!(
                    formatter,
                    "Could not resolve hostname `{host}': Host not found"
                )
            }
            Self::HttpStatus { status, reason, .. } => {
                write!(formatter, "Could not open collection:\n{status} {reason}")
            }
            Self::NotWebDav {
                status,
                reason,
                path,
            } => {
                let display_path = output::escape_terminal_controls(path);
                write!(
                    formatter,
                    "Could not access {display_path} (not WebDAV-enabled?):\n{status} {reason}"
                )
            }
            Self::AuthenticationRejected { path } | Self::AuthenticationAborted { path } => {
                let display_path = output::escape_terminal_controls(path);
                write!(
                    formatter,
                    "Could not access {display_path} (not WebDAV-enabled?):\n\
                     Could not authenticate to server: rejected Basic challenge"
                )
            }
            Self::CertificateRejected(detail) => write!(
                formatter,
                "Certificate rejected.\n\
                 Could not open collection:\n\
                 Server certificate verification failed: {detail}"
            ),
            Self::Terminal(error) => Display::fmt(error, formatter),
        }
    }
}

impl Error for SessionError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Terminal(error) => Some(error),
            _ => None,
        }
    }
}

impl From<TerminalError> for SessionError {
    fn from(error: TerminalError) -> Self {
        Self::Terminal(error)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DavResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub final_url: Option<Url>,
    pub authentication_retries: usize,
}

impl DavResponse {
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header_name, _)| header_name.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Clone, Default)]
struct SecretString(Zeroizing<String>);

impl SecretString {
    fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }

    fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str("[REDACTED]")
    }
}

#[derive(Clone, Debug, Default)]
struct Credentials {
    username: SecretString,
    password: SecretString,
}

#[derive(Debug)]
struct CertificatePrompt {
    message: String,
    rejection_detail: String,
    reply: SyncSender<bool>,
}

#[derive(Debug)]
enum SessionEvent {
    Certificate(CertificatePrompt),
    Finished(Result<DavResponse, SessionError>),
}

#[derive(Debug)]
struct PromptingVerifier {
    inner: Verifier,
    sender: Sender<SessionEvent>,
    host: String,
}

impl ServerCertVerifier for PromptingVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        match self.inner.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        ) {
            Ok(verified) => Ok(verified),
            Err(error) if can_prompt_for_certificate(&error) => {
                let (reply_sender, reply_receiver) = mpsc::sync_channel(1);
                let message = certificate_prompt(&self.host, &error, end_entity)
                    .map_err(|error| TlsError::General(error.to_string()))?;
                let rejection_detail = if message.contains("was issued to hostname") {
                    "certificate issued for a different hostname, issuer is not trusted".to_owned()
                } else {
                    certificate_error_detail(&error)
                };
                self.sender
                    .send(SessionEvent::Certificate(CertificatePrompt {
                        message,
                        rejection_detail,
                        reply: reply_sender,
                    }))
                    .map_err(|_| TlsError::General("certificate prompt stopped".to_owned()))?;
                match reply_receiver.recv() {
                    Ok(true) => Ok(ServerCertVerified::assertion()),
                    Ok(false) => Err(error),
                    Err(_) => Err(TlsError::General("certificate prompt stopped".to_owned())),
                }
            }
            Err(error) => Err(error),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        self.inner
            .verify_tls12_signature(message, certificate, signature)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        self.inner
            .verify_tls13_signature(message, certificate, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

#[derive(Clone, Debug)]
struct ProxyAddress {
    host: String,
    port: String,
}

#[derive(Clone, Debug)]
struct RequestFailureContext {
    host: String,
    port: String,
    proxy: Option<ProxyAddress>,
}

#[derive(Debug)]
pub struct DavSession {
    client: Client,
    base_url: Url,
    host: String,
    port: String,
    current_path: String,
    previous_path: Option<String>,
    dav_enabled: bool,
    event_sender: Sender<SessionEvent>,
    event_receiver: Receiver<SessionEvent>,
    connection_status_pending: bool,
    proxy: Option<ProxyAddress>,
    credentials: Option<Credentials>,
    locks: Vec<Lock>,
}

impl DavSession {
    #[doc = concat!(
        "Connects to a `WebDAV` server.\n\n# Errors\n",
        "Returns `SessionError` if setup or capability discovery fails."
    )]
    pub fn connect(
        options: &ConnectionOptions,
        prompter: &mut impl CredentialPrompter,
    ) -> Result<Self, SessionError> {
        let base_url = Url::parse(&options.url)
            .map_err(|error| SessionError::InvalidUrl(error.to_string()))?;
        if !matches!(base_url.scheme(), "http" | "https") {
            return Err(SessionError::InvalidUrl(format!(
                "URL scheme '{}' not supported.",
                base_url.scheme()
            )));
        }
        let host = base_url
            .host_str()
            .map(str::to_owned)
            .ok_or_else(|| SessionError::InvalidUrl("Could not parse URL".to_owned()))?;
        let port = base_url
            .port_or_known_default()
            .map(|port| port.to_string())
            .ok_or_else(|| SessionError::InvalidUrl("Could not parse URL".to_owned()))?;
        if !base_url.username().is_empty() || base_url.password().is_some() {
            return Err(SessionError::InvalidUrl(
                "User info in WebDAV URLs is not supported".to_owned(),
            ));
        }
        let (event_sender, event_receiver) = mpsc::channel();
        let client = build_client(options, &host, event_sender.clone(), prompter)?;
        let current_path = normalized_path(base_url.path());
        let proxy = options.proxy.as_ref().map(|proxy| ProxyAddress {
            host: proxy.host.clone(),
            port: proxy
                .port
                .clone()
                .unwrap_or_else(|| DEFAULT_PROXY_PORT.to_owned()),
        });
        let mut session = Self {
            client,
            base_url,
            host,
            port,
            current_path,
            previous_path: None,
            dav_enabled: false,
            event_sender,
            event_receiver,
            connection_status_pending: !options.quiet.is_on(),
            proxy,
            credentials: None,
            locks: Vec::new(),
        };

        if !options.quiet.is_on() && session.host.parse::<std::net::IpAddr>().is_err() {
            prompter.display_message("Looking up hostname... ")?;
        }
        if !options.quiet.is_on() {
            prompter.display_message("Connecting to server... ")?;
        }
        let response =
            session.request_with_headers_retry_message("OPTIONS", "", &[], &[], prompter, None)?;
        session.report_connected(prompter)?;
        if !(200..300).contains(&response.status) {
            return Err(SessionError::HttpStatus {
                status: response.status,
                reason: reason_phrase(response.status),
                path: session.current_path.clone(),
            });
        }
        let body = concat!(
            "<D:propfind xmlns:D='DAV:'>",
            "<D:prop><D:resourcetype/></D:prop>",
            "</D:propfind>"
        )
        .as_bytes();
        let probe = session.request_with_headers_retry_message(
            "PROPFIND",
            "",
            &[("Depth".to_owned(), "0".to_owned())],
            body,
            prompter,
            None,
        )?;
        session.dav_enabled = probe.status == 207;
        if !session.dav_enabled {
            if !options.tolerant.is_on() {
                return Err(session.not_webdav_error(probe.status));
            }
            let reason = reason_phrase(probe.status);
            prompter.display_message(
                "Warning: Location does not advertise WebDAV class 1 support.\n",
            )?;
            let display_path = output::escape_terminal_controls(&session.current_path);
            prompter.display_message(&format!(
                "Ignored error: {display_path} not WebDAV-enabled:\n{} {}\n",
                probe.status, reason
            ))?;
        }
        Ok(session)
    }

    #[doc = concat!(
        "Sends a `WebDAV` request.\n\n# Errors\n",
        "Returns `SessionError` if URL validation, authentication, or transport fails."
    )]
    pub fn request(
        &mut self,
        method: &str,
        path: &str,
        body: &[u8],
        prompter: &mut impl CredentialPrompter,
    ) -> Result<DavResponse, SessionError> {
        self.request_with_headers_retry_message(
            method,
            path,
            &[],
            body,
            prompter,
            Some("Retrying: "),
        )
    }

    #[doc = concat!(
        "Sends a `WebDAV` request with a custom retry message.\n\n# Errors\n",
        "Returns `SessionError` if URL validation, authentication, or transport fails."
    )]
    pub fn request_with_retry_message(
        &mut self,
        method: &str,
        path: &str,
        body: &[u8],
        prompter: &mut impl CredentialPrompter,
        retry_message: &str,
    ) -> Result<DavResponse, SessionError> {
        self.request_with_headers_retry_message(
            method,
            path,
            &[],
            body,
            prompter,
            Some(retry_message),
        )
    }

    #[doc = concat!(
        "Sends a `WebDAV` request with headers.\n\n# Errors\n",
        "Returns `SessionError` if URL validation, authentication, or transport fails."
    )]
    pub fn request_with_headers(
        &mut self,
        method: &str,
        path: &str,
        headers: &[(String, String)],
        body: &[u8],
        prompter: &mut impl CredentialPrompter,
    ) -> Result<DavResponse, SessionError> {
        self.request_with_headers_retry_message(
            method,
            path,
            headers,
            body,
            prompter,
            Some("Retrying: "),
        )
    }

    fn request_with_headers_retry_message(
        &mut self,
        method: &str,
        path: &str,
        headers: &[(String, String)],
        body: &[u8],
        prompter: &mut impl CredentialPrompter,
        retry_message: Option<&str>,
    ) -> Result<DavResponse, SessionError> {
        let request_url = request_url(&self.base_url, path)?;
        let method = Method::from_bytes(method.as_bytes())
            .map_err(|error| SessionError::Request(error.to_string()))?;
        let headers = self.headers_with_lock_tokens(&method, &request_url, headers)?;
        let mut credentials = self.credentials.clone();
        let mut attempts = 0_usize;
        let mut authentication_retries = 0_usize;
        let mut netrc_attempted = false;

        loop {
            if credentials.is_some() {
                attempts = attempts.checked_add(1).ok_or_else(|| {
                    SessionError::Request("authentication retry overflow".to_owned())
                })?;
            }
            let mut response = self.perform_request(
                method.clone(),
                request_url.clone(),
                headers.clone(),
                body.to_vec(),
                credentials.clone(),
                prompter,
            )?;
            if response.status != 401 {
                response.authentication_retries = authentication_retries;
                self.credentials = credentials;
                return Ok(response);
            }
            if credentials.is_none() && !netrc_attempted {
                netrc_attempted = true;
                if let Some(netrc) = netrc_credentials(&self.host) {
                    authentication_retries =
                        authentication_retries.checked_add(1).ok_or_else(|| {
                            SessionError::Request("authentication retry overflow".to_owned())
                        })?;
                    credentials = Some(netrc);
                    continue;
                }
            }
            if attempts >= AUTHENTICATION_RETRIES {
                if retry_message.is_some() {
                    prompter.display_message("Retrying: ")?;
                }
                self.credentials = None;
                return Err(SessionError::AuthenticationRejected {
                    path: self.current_path.clone(),
                });
            }
            if credentials.is_some()
                && let Some(retry_message) = retry_message
            {
                prompter.display_message(retry_message)?;
            }
            prompter.display_message(&format!(
                "Authentication required for WebDAV on server `{}':\n",
                self.host
            ))?;
            let Some(username) = prompter.prompt_username("Username: ")? else {
                prompter.display_message(&format!(
                    "{AUTHENTICATION_ABORT_LINE_ENDING}Authentication aborted!\n"
                ))?;
                return Err(SessionError::AuthenticationAborted {
                    path: self.current_path.clone(),
                });
            };
            let username = SecretString::new(username);
            if username.as_str().len() >= 256 {
                prompter.display_message("\rUsername too long (>256)\n")?;
                return Err(SessionError::AuthenticationRejected {
                    path: self.current_path.clone(),
                });
            }
            let Some(password) = prompter.prompt_password("Password: ")? else {
                prompter.display_message("Authentication aborted!\n")?;
                return Err(SessionError::AuthenticationAborted {
                    path: self.current_path.clone(),
                });
            };
            let password = SecretString::new(password);
            if password.as_str().len() >= 256 {
                prompter.display_message("\rPassword too long (>256)\n")?;
                return Err(SessionError::AuthenticationRejected {
                    path: self.current_path.clone(),
                });
            }
            authentication_retries = authentication_retries
                .checked_add(1)
                .ok_or_else(|| SessionError::Request("authentication retry overflow".to_owned()))?;
            credentials = Some(Credentials { username, password });
        }
    }

    #[must_use]
    pub fn prompt(&self) -> String {
        let display_path = output::escape_terminal_controls(&self.current_path);
        if self.dav_enabled {
            format!("dav:{display_path}> ")
        } else {
            format!("dav:{display_path}? ")
        }
    }

    #[must_use]
    pub fn close_message(&self) -> String {
        format!("Connection to `{}' closed.\n", self.host)
    }

    #[must_use]
    pub const fn dav_enabled(&self) -> bool {
        self.dav_enabled
    }

    /// Returns the active collection URI path.
    #[must_use]
    pub fn current_path(&self) -> &str {
        &self.current_path
    }

    /// Returns the full URL of the active collection.
    #[doc = "# Errors\nReturns `SessionError` when the URL cannot be formed."]
    pub fn current_url(&self) -> Result<String, SessionError> {
        self.url_for_path(&self.current_path)
    }

    /// Returns the full URL for a session path.
    #[doc = "# Errors\nReturns `SessionError` when the URL cannot be formed."]
    pub fn url_for_path(&self, path: &str) -> Result<String, SessionError> {
        request_url(&self.base_url, path).map(|url| url.to_string())
    }

    pub(crate) fn previous_path(&self) -> Option<&str> {
        self.previous_path.as_deref()
    }

    pub(crate) fn set_current_path(&mut self, path: String) {
        if self.current_path != path {
            self.previous_path = Some(std::mem::replace(&mut self.current_path, path));
        }
    }

    pub fn logout(&mut self) {
        self.credentials = None;
    }

    pub(crate) fn locks(&self) -> &[Lock] {
        &self.locks
    }

    pub(crate) fn add_lock(&mut self, mut lock: Lock) -> Result<(), SessionError> {
        let root =
            Url::parse(&lock.root).map_err(|error| SessionError::Request(error.to_string()))?;
        if root.origin() != self.base_url.origin()
            || !root.username().is_empty()
            || root.password().is_some()
            || root.query().is_some()
            || root.fragment().is_some()
        {
            return Err(SessionError::Request(
                "lock root is not a session resource URL".to_owned(),
            ));
        }
        lock.root = root.to_string();
        if !crate::dav::locks::is_valid_token(&lock.token) {
            return Err(SessionError::Request("invalid lock token".to_owned()));
        }
        self.locks
            .retain(|stored| stored.token != lock.token || stored.root != lock.root);
        self.locks.push(lock);
        Ok(())
    }

    pub(crate) fn stored_lock(&self, path: &str) -> Result<Option<Lock>, SessionError> {
        let target = Url::parse(&self.url_for_path(path)?)
            .map_err(|error| SessionError::Request(error.to_string()))?;
        for lock in &self.locks {
            let root =
                Url::parse(&lock.root).map_err(|error| SessionError::Request(error.to_string()))?;
            if root.origin() == target.origin() && same_resource_path(root.path(), target.path()) {
                return Ok(Some(lock.clone()));
            }
        }
        Ok(None)
    }

    pub(crate) fn remove_lock(&mut self, token: &str, root: &str) {
        self.locks
            .retain(|lock| lock.token != token || lock.root != root);
    }

    pub(crate) fn remove_locks_for_path(
        &mut self,
        path: &str,
        recursive: bool,
    ) -> Result<(), SessionError> {
        let target = Url::parse(&self.url_for_path(path)?)
            .map_err(|error| SessionError::Request(error.to_string()))?;
        let roots = self
            .locks
            .iter()
            .map(|lock| {
                Url::parse(&lock.root).map_err(|error| SessionError::Request(error.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let locks = std::mem::take(&mut self.locks);
        self.locks = locks
            .into_iter()
            .zip(roots)
            .filter_map(|(lock, root)| {
                let is_target = same_resource_path(root.path(), target.path());
                let is_descendant = recursive && is_child_path(root.path(), target.path());
                let should_remove =
                    root.origin() == target.origin() && (is_target || is_descendant);
                (!should_remove).then_some(lock)
            })
            .collect();
        Ok(())
    }

    fn headers_with_lock_tokens(
        &self,
        method: &Method,
        request_url: &Url,
        headers: &[(String, String)],
    ) -> Result<Vec<(String, String)>, SessionError> {
        if headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("If"))
        {
            return Ok(headers.to_vec());
        }
        let lock_targets = match method.as_str() {
            "PUT" | "MKCOL" => vec![(request_url.clone(), false, true, true)],
            "LOCK" => {
                let recursive = headers.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("Depth") && value.eq_ignore_ascii_case("infinity")
                });
                vec![(request_url.clone(), recursive, true, true)]
            }
            "PROPPATCH" => vec![(request_url.clone(), false, true, false)],
            "VERSION-CONTROL" | "CHECKIN" | "CHECKOUT" | "UNCHECKOUT" => {
                vec![(request_url.clone(), false, true, false)]
            }
            "DELETE" => vec![(request_url.clone(), true, true, true)],
            "UNLOCK" => vec![(request_url.clone(), false, false, true)],
            "COPY" => vec![(destination_url(headers, request_url)?, true, true, true)],
            "MOVE" => vec![
                (request_url.clone(), true, true, true),
                (destination_url(headers, request_url)?, true, true, true),
            ],
            _ => return Ok(headers.to_vec()),
        };
        let lock_targets = lock_targets
            .into_iter()
            .map(|(url, recursive, include_resource, include_parent)| {
                let parent = include_parent.then(|| parent_path(url.path()));
                (url, recursive, include_resource, parent)
            })
            .collect::<Vec<_>>();
        let mut condition_groups: Vec<(String, Vec<String>)> = Vec::new();
        for lock in &self.locks {
            let root =
                Url::parse(&lock.root).map_err(|error| SessionError::Request(error.to_string()))?;
            let applies =
                lock_targets
                    .iter()
                    .any(|(target, recursive, include_resource, parent)| {
                        if root.origin() != target.origin() {
                            return false;
                        }
                        let matches_resource = *include_resource
                            && (same_resource_path(root.path(), target.path())
                                || (matches!(lock.depth, LockDepth::Infinite)
                                    && is_child_path(target.path(), root.path()))
                                || (*recursive && is_child_path(root.path(), target.path())));
                        let matches_parent = parent.as_ref().is_some_and(|parent| {
                            same_resource_path(root.path(), parent)
                                || (matches!(lock.depth, LockDepth::Infinite)
                                    && is_child_path(parent, root.path()))
                        });
                        matches_resource || matches_parent
                    });
            if applies {
                if let Some((_, tokens)) = condition_groups
                    .iter_mut()
                    .find(|(root, _)| root == &lock.root)
                {
                    if !tokens.contains(&lock.token) {
                        tokens.push(lock.token.clone());
                    }
                } else {
                    condition_groups.push((lock.root.clone(), vec![lock.token.clone()]));
                }
            }
        }
        if condition_groups.is_empty() {
            return Ok(headers.to_vec());
        }
        let conditions = condition_groups
            .iter()
            .map(|(root, tokens)| {
                let token_conditions = tokens
                    .iter()
                    .map(|token| format!("<{token}>"))
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("<{root}> ({token_conditions})")
            })
            .collect::<Vec<_>>()
            .join(" ");
        let mut request_headers = headers.to_vec();
        request_headers.push(("If".to_owned(), conditions));
        Ok(request_headers)
    }

    fn perform_request(
        &mut self,
        method: Method,
        url: Url,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        credentials: Option<Credentials>,
        prompter: &mut impl CredentialPrompter,
    ) -> Result<DavResponse, SessionError> {
        let client = self.client.clone();
        let sender = self.event_sender.clone();
        let failure_context = RequestFailureContext {
            host: self.host.clone(),
            port: self.port.clone(),
            proxy: self.proxy.clone(),
        };
        thread::Builder::new()
            .name("cadaver-http".to_owned())
            .spawn(move || {
                let result = send_request(
                    &client,
                    method,
                    url,
                    headers,
                    body,
                    credentials,
                    &failure_context,
                );
                if let Err(error) = sender.send(SessionEvent::Finished(result)) {
                    drop(error.0);
                }
            })
            .map_err(|error| SessionError::Request(error.to_string()))?;

        let mut prompt_error = None;
        loop {
            match self.event_receiver.recv() {
                Ok(SessionEvent::Certificate(prompt)) => {
                    let accepted = match self.report_connected(prompter) {
                        Ok(()) => match prompter.confirm_certificate(&prompt.message) {
                            Ok(accepted) => accepted,
                            Err(error) => {
                                prompt_error = Some(SessionError::Terminal(error));
                                false
                            }
                        },
                        Err(error) => {
                            prompt_error = Some(error);
                            false
                        }
                    };
                    if prompt.reply.send(accepted).is_err() {
                        return Err(SessionError::Request(
                            "certificate verifier stopped".to_owned(),
                        ));
                    }
                    if !accepted && prompt_error.is_none() {
                        prompt_error = Some(SessionError::CertificateRejected(
                            prompt.rejection_detail.clone(),
                        ));
                    }
                }
                Ok(SessionEvent::Finished(result)) => {
                    return match prompt_error {
                        Some(error) => Err(error),
                        None => result,
                    };
                }
                Err(_) => {
                    return Err(SessionError::Request(
                        "HTTP request worker stopped".to_owned(),
                    ));
                }
            }
        }
    }

    fn report_connected(
        &mut self,
        prompter: &mut impl CredentialPrompter,
    ) -> Result<(), SessionError> {
        if self.connection_status_pending {
            prompter.display_message("connected.\n")?;
            self.connection_status_pending = false;
        }
        Ok(())
    }

    fn not_webdav_error(&self, status: u16) -> SessionError {
        SessionError::NotWebDav {
            status,
            reason: reason_phrase(status),
            path: self.current_path.clone(),
        }
    }
}

fn same_resource_path(left: &str, right: &str) -> bool {
    left.trim_end_matches('/') == right.trim_end_matches('/')
}

fn is_child_path(path: &str, parent: &str) -> bool {
    let prefix = format!("{}/", parent.trim_end_matches('/'));
    path.starts_with(&prefix) && !same_resource_path(path, parent)
}

fn parent_path(path: &str) -> String {
    let path = path.trim_end_matches('/');
    match path.rsplit_once('/') {
        Some(("", _)) | None => "/".to_owned(),
        Some((parent, _)) => parent.to_owned(),
    }
}

fn destination_url(headers: &[(String, String)], request_url: &Url) -> Result<Url, SessionError> {
    let destination = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("Destination"))
        .map(|(_, value)| value)
        .ok_or_else(|| SessionError::Request("missing Destination header".to_owned()))?;
    let destination = Url::parse(destination)
        .map_err(|_| SessionError::Request("invalid Destination URL".to_owned()))?;
    if destination.origin() != request_url.origin() {
        return Err(SessionError::Request(
            "Destination URL is outside the session origin".to_owned(),
        ));
    }
    Ok(destination)
}

fn session_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() > 10 {
            attempt.error(std::io::Error::other("too many redirects"))
        } else if attempt
            .previous()
            .first()
            .is_some_and(|original| original.origin() != attempt.url().origin())
        {
            attempt.stop()
        } else {
            attempt.follow()
        }
    })
}

fn build_client(
    options: &ConnectionOptions,
    host: &str,
    event_sender: Sender<SessionEvent>,
    prompter: &mut impl CredentialPrompter,
) -> Result<Client, SessionError> {
    install_crypto_provider()?;
    let provider = Arc::new(rustls_crypto_provider());
    let platform_verifier = Verifier::new(provider.clone())
        .map_err(|error| SessionError::Request(error.to_string()))?;
    let verifier = PromptingVerifier {
        inner: platform_verifier,
        sender: event_sender,
        host: host.to_owned(),
    };
    let tls_builder = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| SessionError::Request(error.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier));
    let tls = match load_client_identity(&options.tls, prompter)? {
        Some(identity) => tls_builder
            .with_client_auth_cert(identity.certificates, identity.private_key.clone_key())
            .map_err(|error| SessionError::Request(error.to_string()))?,
        None => tls_builder.with_no_client_auth(),
    };
    let mut builder = Client::builder()
        .redirect(session_redirect_policy())
        .tls_backend_preconfigured(tls);
    if let Some(proxy) = &options.proxy {
        let port = proxy.port.as_deref().unwrap_or(DEFAULT_PROXY_PORT);
        let authority = if proxy.host.contains(':') && !proxy.host.starts_with('[') {
            format!("[{}]:{port}", proxy.host)
        } else {
            format!("{}:{port}", proxy.host)
        };
        let proxy = reqwest::Proxy::all(format!("http://{authority}"))
            .map_err(|error| SessionError::InvalidProxy(error.to_string()))?;
        builder = builder.no_proxy().proxy(proxy);
    } else if !options.system_proxy.is_on() {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|error| SessionError::Request(error.without_url().to_string()))
}

fn rustls_crypto_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::aws_lc_rs::default_provider()
}

fn install_crypto_provider() -> Result<(), SessionError> {
    if rustls::crypto::CryptoProvider::get_default().is_some() {
        return Ok(());
    }
    match rustls_crypto_provider().install_default() {
        Ok(()) => Ok(()),
        Err(provider) if rustls::crypto::CryptoProvider::get_default().is_some() => {
            drop(provider);
            Ok(())
        }
        Err(_) => Err(SessionError::Request(
            "could not install the Rustls crypto provider".to_owned(),
        )),
    }
}

struct ClientIdentity {
    certificates: Vec<CertificateDer<'static>>,
    private_key: Zeroizing<PrivateKeyDer<'static>>,
}

struct Pkcs12Bags {
    certificates: Vec<(Option<Vec<u8>>, CertificateDer<'static>)>,
    private_keys: Vec<(Option<Vec<u8>>, Zeroizing<PrivateKeyDer<'static>>)>,
}

struct SecretPemBlock {
    tag: String,
    headers: pem::HeaderMap,
    contents: Zeroizing<Vec<u8>>,
}

impl SecretPemBlock {
    fn tag(&self) -> &str {
        &self.tag
    }

    fn headers(&self) -> &pem::HeaderMap {
        &self.headers
    }

    fn contents(&self) -> &[u8] {
        self.contents.as_slice()
    }
}

impl From<pem::Pem> for SecretPemBlock {
    fn from(block: pem::Pem) -> Self {
        let tag = block.tag().to_owned();
        let headers = block.headers().clone();
        Self {
            tag,
            headers,
            contents: Zeroizing::new(block.into_contents()),
        }
    }
}

struct Pkcs12IdentityCandidate {
    private_key_index: usize,
    certificate_index: usize,
    local_key_id_matches: bool,
}

fn load_client_identity(
    options: &crate::config::TlsOptions,
    prompter: &mut impl CredentialPrompter,
) -> Result<Option<ClientIdentity>, SessionError> {
    let path = if let Some(path) = &options.client_certificate {
        Some(path.clone())
    } else if let Some(uri) = &options.client_certificate_uri {
        let uri = Url::parse(uri).map_err(|error| SessionError::Request(error.to_string()))?;
        Some(uri.to_file_path().map_err(|()| {
            SessionError::Request("Client certificate URI must use file: scheme".to_owned())
        })?)
    } else {
        None
    };
    let Some(path) = path else {
        return Ok(None);
    };
    let certificate_label = options
        .client_certificate_uri
        .as_deref()
        .map_or_else(|| path.display().to_string(), str::to_owned);
    let certificate_label = output::escape_terminal_controls(&certificate_label);
    let display_path = output::escape_terminal_controls(&path.display().to_string());
    let Ok(contents) = fs::read(&path) else {
        prompter.display_message(&format!(
            "Could not load client certificate from `{display_path}'.\n"
        ))?;
        return Ok(None);
    };
    let contents = Zeroizing::new(contents);
    let identity = if contents.starts_with(b"-----BEGIN") {
        load_pem_identity(contents.as_slice(), &certificate_label, prompter)
    } else {
        load_pkcs12_identity(contents.as_slice(), &certificate_label, prompter)
    };
    match identity {
        Ok(identity) => {
            prompter.display_message("Using client certificate.\n")?;
            Ok(Some(identity))
        }
        Err(SessionError::Terminal(error)) => Err(SessionError::Terminal(error)),
        Err(SessionError::UnsupportedLegacyPemCipher(cipher)) => {
            let cipher = output::escape_terminal_controls(&cipher);
            prompter.display_message(&format!(
                "Unsupported encrypted PEM cipher `{cipher}'. Convert it with `openssl pkcs8 -topk8 -in key.pem -out key-pkcs8.pem -v2 aes-256-cbc`.\n"
            ))?;
            Ok(None)
        }
        Err(SessionError::Request(error)) if error.contains("password prompt aborted") => {
            Err(SessionError::Request(error))
        }
        Err(_) => {
            prompter.display_message(&format!(
                "Could not load client certificate from `{display_path}'.\n"
            ))?;
            Ok(None)
        }
    }
}

fn load_pkcs12_identity(
    contents: &[u8],
    fallback_label: &str,
    prompter: &mut impl CredentialPrompter,
) -> Result<ClientIdentity, SessionError> {
    let archive = Pfx::parse(contents).map_err(|error| SessionError::Request(error.to_string()))?;
    let bags = if let Ok(bags) = decode_pkcs12_bags(&archive, b"") {
        bags
    } else {
        let label = pkcs12_friendly_name(contents).unwrap_or_else(|| fallback_label.to_owned());
        let label = output::escape_terminal_controls(&label);
        prompter.display_message(&format!("Client certificate `{label}' is encrypted.\n"))?;
        let mut bags = None;
        for _attempt in 0..2 {
            let Some(password) = prompter.prompt_password("Decryption password: ")? else {
                return Err(SessionError::Request(
                    "Client certificate password prompt aborted".to_owned(),
                ));
            };
            let password = SecretString::new(password);
            match decode_pkcs12_bags(&archive, password.as_str().as_bytes()) {
                Ok(result) => {
                    bags = Some(result);
                    break;
                }
                Err(_) => prompter.display_message("Password incorrect, try again.\n")?,
            }
        }
        bags.ok_or_else(|| {
            SessionError::Request("Could not decrypt client certificate".to_owned())
        })?
    };
    client_identity_from_pkcs12_bags(bags)
}

fn encode_pkcs12_private_key(private_key: PrivateKeyInfo) -> Zeroizing<PrivateKeyDer<'static>> {
    let private_key_der = Zeroizing::new(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
        private_key.encode(),
    )));
    drop(Zeroizing::new(private_key.private_key));
    private_key_der
}

fn decode_pkcs12_bags(archive: &Pfx, password: &[u8]) -> Result<Pkcs12Bags, SessionError> {
    archive
        .verify_mac(password)
        .map_err(|error| SessionError::Request(error.to_string()))?;
    let bags = archive
        .decoded_bags(password)
        .map_err(|error| SessionError::Request(error.to_string()))?;
    let mut pending = VecDeque::from(bags);
    let mut certificates = Vec::new();
    let mut private_keys = Vec::new();
    while let Some(safe_bag) = pending.pop_front() {
        let local_key_id = safe_bag.local_key_id();
        match safe_bag.bag {
            Bag::SafeContents(bags) => pending.extend(bags),
            Bag::Cert(certificate) => {
                certificates.push((local_key_id, CertificateDer::from(certificate.encode())));
            }
            Bag::Key(private_key) => {
                private_keys.push((local_key_id, encode_pkcs12_private_key(private_key)));
            }
            Bag::ShroudedKey(encrypted_key) => {
                let private_key = decrypt_private_key(&encrypted_key, password)
                    .map_err(|error| SessionError::Request(error.to_string()))?;
                private_keys.push((local_key_id, encode_pkcs12_private_key(private_key)));
            }
            Bag::Crl(_) | Bag::Secret { .. } | Bag::Other { .. } => {}
        }
    }
    Ok(Pkcs12Bags {
        certificates,
        private_keys,
    })
}

fn client_identity_from_pkcs12_bags(
    Pkcs12Bags {
        certificates,
        private_keys,
    }: Pkcs12Bags,
) -> Result<ClientIdentity, SessionError> {
    if certificates.is_empty() {
        return Err(SessionError::Request(
            "Client certificate has no identity".to_owned(),
        ));
    }
    if private_keys.is_empty() {
        return Err(SessionError::Request(
            "Client certificate has no private key".to_owned(),
        ));
    }

    let provider = rustls_crypto_provider();
    let mut candidates = Vec::new();
    for (private_key_index, (key_id, private_key)) in private_keys.iter().enumerate() {
        let Ok(signing_key) = provider
            .key_provider
            .load_private_key(private_key.clone_key())
        else {
            continue;
        };
        for (certificate_index, (certificate_id, certificate)) in certificates.iter().enumerate() {
            let certified_key =
                rustls::sign::CertifiedKey::new(vec![certificate.clone()], signing_key.clone());
            if certified_key.keys_match().is_ok() {
                candidates.push(Pkcs12IdentityCandidate {
                    private_key_index,
                    certificate_index,
                    local_key_id_matches: key_id
                        .as_ref()
                        .is_some_and(|key_id| certificate_id.as_ref() == Some(key_id)),
                });
            }
        }
    }

    if candidates
        .iter()
        .any(|candidate| candidate.local_key_id_matches)
    {
        candidates.retain(|candidate| candidate.local_key_id_matches);
    }
    if candidates.is_empty() {
        return Err(SessionError::Request(
            "Client certificate has no matching identity".to_owned(),
        ));
    }
    if candidates.len() != 1 {
        return Err(SessionError::Request(
            "Client certificate has ambiguous identity".to_owned(),
        ));
    }
    let candidate = candidates
        .into_iter()
        .next()
        .ok_or_else(|| SessionError::Request("Client certificate has no identity".to_owned()))?;
    let private_key = private_keys
        .into_iter()
        .nth(candidate.private_key_index)
        .map(|(_, private_key)| private_key)
        .ok_or_else(|| SessionError::Request("Client certificate has no private key".to_owned()))?;
    let certificate_chain =
        order_pkcs12_certificate_chain(&certificates, candidate.certificate_index)?;

    Ok(ClientIdentity {
        certificates: certificate_chain,
        private_key,
    })
}

fn order_pkcs12_certificate_chain(
    certificates: &[(Option<Vec<u8>>, CertificateDer<'static>)],
    leaf_index: usize,
) -> Result<Vec<CertificateDer<'static>>, SessionError> {
    let leaf = certificates
        .get(leaf_index)
        .map(|(_, certificate)| certificate.clone())
        .ok_or_else(|| SessionError::Request("Client certificate has no identity".to_owned()))?;
    let mut chain = vec![leaf];
    let mut included_indices = vec![leaf_index];

    loop {
        let current_index = included_indices.last().copied().ok_or_else(|| {
            SessionError::Request("Client certificate has no identity".to_owned())
        })?;
        let (_, current_certificate) = certificates
            .get(current_index)
            .ok_or_else(|| SessionError::Request("Invalid client certificate chain".to_owned()))?;
        let (_, current_parsed) = parse_x509_certificate(current_certificate.as_ref())
            .map_err(|error| SessionError::Request(error.to_string()))?;
        let current_subject = current_parsed.subject();
        let current_issuer = current_parsed.issuer();
        if x509_names_match(current_subject, current_issuer)? {
            break;
        }

        let mut issuer_indices = Vec::new();
        for (index, (_, certificate)) in certificates.iter().enumerate() {
            if included_indices.contains(&index) {
                continue;
            }
            let (_, parsed) = parse_x509_certificate(certificate.as_ref())
                .map_err(|error| SessionError::Request(error.to_string()))?;
            if x509_names_match(parsed.subject(), current_issuer)? {
                issuer_indices.push(index);
            }
        }
        if issuer_indices.is_empty() {
            let mut issuer_already_in_chain = false;
            for index in included_indices.iter().copied() {
                let (_, certificate) = certificates.get(index).ok_or_else(|| {
                    SessionError::Request("Invalid client certificate chain".to_owned())
                })?;
                let (_, parsed) = parse_x509_certificate(certificate.as_ref())
                    .map_err(|error| SessionError::Request(error.to_string()))?;
                if x509_names_match(parsed.subject(), current_issuer)? {
                    issuer_already_in_chain = true;
                    break;
                }
            }
            if issuer_already_in_chain {
                return Err(SessionError::Request(
                    "Client certificate chain contains a cycle".to_owned(),
                ));
            }
            break;
        }
        if issuer_indices.len() != 1 {
            return Err(SessionError::Request(
                "Client certificate chain has ambiguous issuer".to_owned(),
            ));
        }
        let issuer_index = issuer_indices
            .pop()
            .ok_or_else(|| SessionError::Request("Invalid client certificate chain".to_owned()))?;
        let issuer = certificates
            .get(issuer_index)
            .map(|(_, certificate)| certificate.clone())
            .ok_or_else(|| SessionError::Request("Invalid client certificate chain".to_owned()))?;
        chain.push(issuer);
        included_indices.push(issuer_index);
    }

    Ok(chain)
}

fn x509_names_match(left: &X509Name<'_>, right: &X509Name<'_>) -> Result<bool, SessionError> {
    let left_rdns = left.iter().collect::<Vec<_>>();
    let right_rdns = right.iter().collect::<Vec<_>>();
    if left_rdns.len() != right_rdns.len() {
        return Ok(false);
    }

    for (left_rdn, right_rdn) in left_rdns.iter().zip(right_rdns.iter()) {
        let right_attributes = right_rdn.iter().collect::<Vec<_>>();
        if left_rdn.iter().count() != right_attributes.len() {
            return Ok(false);
        }

        let mut matched_indices = Vec::new();
        for left_attribute in left_rdn.iter() {
            let mut matching_index = None;
            for (index, right_attribute) in right_attributes.iter().enumerate() {
                if !matched_indices.contains(&index)
                    && x509_name_attributes_match(left_attribute, right_attribute)?
                {
                    matching_index = Some(index);
                    break;
                }
            }
            let Some(index) = matching_index else {
                return Ok(false);
            };
            matched_indices.push(index);
        }
    }

    Ok(true)
}

fn x509_name_attributes_match(
    left: &AttributeTypeAndValue<'_>,
    right: &AttributeTypeAndValue<'_>,
) -> Result<bool, SessionError> {
    if left.attr_type() != right.attr_type() {
        return Ok(false);
    }

    let left_text = x509_name_attribute_text(left)?;
    let right_text = x509_name_attribute_text(right)?;
    match (left_text, right_text) {
        (Some(left), Some(right)) => {
            Ok(normalized_x509_name_value(&left) == normalized_x509_name_value(&right))
        }
        (None, None) => Ok(left.attr_value().tag() == right.attr_value().tag()
            && left.as_slice() == right.as_slice()),
        _ => Ok(false),
    }
}

fn x509_name_attribute_text(
    attribute: &AttributeTypeAndValue<'_>,
) -> Result<Option<String>, SessionError> {
    let value = attribute.attr_value();
    match value.tag() {
        Tag::BmpString => {
            if !value.as_bytes().as_chunks::<2>().1.is_empty() {
                return Err(SessionError::Request(
                    "Invalid BMPString in client certificate name".to_owned(),
                ));
            }
            value
                .as_bmpstring()
                .map(|decoded| Some(decoded.string()))
                .map_err(|error| SessionError::Request(error.to_string()))
        }
        Tag::UniversalString => {
            if !value.as_bytes().as_chunks::<4>().1.is_empty() {
                return Err(SessionError::Request(
                    "Invalid UniversalString in client certificate name".to_owned(),
                ));
            }
            value
                .as_universalstring()
                .map(|decoded| Some(decoded.string()))
                .map_err(|error| SessionError::Request(error.to_string()))
        }
        Tag::T61String => match std::str::from_utf8(value.as_bytes()) {
            Ok(text) => Ok(Some(text.to_owned())),
            Err(_) => Ok(None),
        },
        Tag::NumericString
        | Tag::VisibleString
        | Tag::PrintableString
        | Tag::GeneralString
        | Tag::ObjectDescriptor
        | Tag::GraphicString
        | Tag::VideotexString
        | Tag::Utf8String
        | Tag::Ia5String => std::str::from_utf8(value.as_bytes())
            .map(|text| Some(text.to_owned()))
            .map_err(|error| SessionError::Request(error.to_string())),
        _ => Ok(None),
    }
}

fn normalized_x509_name_value(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[derive(Clone, Copy)]
enum LegacyPemCipher {
    Aes128,
    Aes192,
    Aes256,
    Des,
    DesEde,
    DesEde3,
}

impl LegacyPemCipher {
    fn parse(name: &str) -> Result<Self, SessionError> {
        match name {
            "AES-128-CBC" => Ok(Self::Aes128),
            "AES-192-CBC" => Ok(Self::Aes192),
            "AES-256-CBC" => Ok(Self::Aes256),
            "DES-CBC" => Ok(Self::Des),
            "DES-EDE-CBC" => Ok(Self::DesEde),
            "DES-EDE3-CBC" => Ok(Self::DesEde3),
            _ => Err(SessionError::UnsupportedLegacyPemCipher(name.to_owned())),
        }
    }

    const fn key_length(self) -> usize {
        match self {
            Self::Aes128 | Self::DesEde => 16,
            Self::Aes192 | Self::DesEde3 => 24,
            Self::Aes256 => 32,
            Self::Des => 8,
        }
    }

    const fn iv_length(self) -> usize {
        match self {
            Self::Aes128 | Self::Aes192 | Self::Aes256 => 16,
            Self::Des | Self::DesEde | Self::DesEde3 => 8,
        }
    }
}

struct LegacyPemEncryption {
    cipher: LegacyPemCipher,
    iv: Vec<u8>,
}

struct LegacyPemDecryptionFailed;

fn parse_legacy_pem_encryption(
    pem_block: &SecretPemBlock,
) -> Result<LegacyPemEncryption, SessionError> {
    let invalid_headers =
        || SessionError::Request("Client certificate has invalid DEK-Info".to_owned());
    if pem_block.headers().get("Proc-Type") != Some("4,ENCRYPTED") {
        return Err(invalid_headers());
    }
    let dek_info = pem_block
        .headers()
        .get("DEK-Info")
        .ok_or_else(invalid_headers)?;
    let (cipher_name, encoded_iv) = dek_info.split_once(',').ok_or_else(invalid_headers)?;
    if cipher_name.is_empty() || encoded_iv.is_empty() || encoded_iv.contains(',') {
        return Err(invalid_headers());
    }
    let cipher = LegacyPemCipher::parse(cipher_name)?;
    let iv = decode_legacy_pem_hex(encoded_iv)?;
    if iv.len() != cipher.iv_length() {
        return Err(invalid_headers());
    }
    Ok(LegacyPemEncryption { cipher, iv })
}

fn decode_legacy_pem_hex(value: &str) -> Result<Vec<u8>, SessionError> {
    let invalid_headers =
        || SessionError::Request("Client certificate has invalid DEK-Info".to_owned());
    if !value.len().is_multiple_of(2) {
        return Err(invalid_headers());
    }
    let mut decoded = Vec::new();
    for pair in value.as_bytes().as_chunks::<2>().0 {
        let pair = std::str::from_utf8(pair).map_err(|_| invalid_headers())?;
        let byte = u8::from_str_radix(pair, 16).map_err(|_| invalid_headers())?;
        decoded.push(byte);
    }
    Ok(decoded)
}

fn load_traditional_encrypted_pem(
    pem_block: &SecretPemBlock,
    encryption: &LegacyPemEncryption,
    certificate_label: &str,
    prompter: &mut impl CredentialPrompter,
) -> Result<Zeroizing<PrivateKeyDer<'static>>, SessionError> {
    if !matches!(pem_block.tag(), "RSA PRIVATE KEY" | "EC PRIVATE KEY") {
        return Err(SessionError::Request(
            "Unsupported traditional encrypted PEM key type".to_owned(),
        ));
    }
    prompter.display_message(&format!(
        "Client certificate `{certificate_label}' is encrypted.\n"
    ))?;
    let mut private_key = None;
    for _attempt in 0..2 {
        let Some(password) = prompter.prompt_password("Decryption password: ")? else {
            return Err(SessionError::Request(
                "Client certificate password prompt aborted".to_owned(),
            ));
        };
        let password = SecretString::new(password);
        match decrypt_traditional_pem_key(pem_block, encryption, password.as_str().as_bytes()) {
            Ok(key) => {
                private_key = Some(key);
                break;
            }
            Err(_) => prompter.display_message("Password incorrect, try again.\n")?,
        }
    }
    private_key
        .ok_or_else(|| SessionError::Request("Could not decrypt client certificate".to_owned()))
}

fn decrypt_traditional_pem_key(
    pem_block: &SecretPemBlock,
    encryption: &LegacyPemEncryption,
    password: &[u8],
) -> Result<Zeroizing<PrivateKeyDer<'static>>, LegacyPemDecryptionFailed> {
    let salt = encryption.iv.get(..8).ok_or(LegacyPemDecryptionFailed)?;
    let key = derive_legacy_pem_key(password, salt, encryption.cipher.key_length())?;
    let mut plaintext = match encryption.cipher {
        LegacyPemCipher::Aes128 => {
            decrypt_legacy_cbc::<Aes128>(&key, &encryption.iv, pem_block.contents())?
        }
        LegacyPemCipher::Aes192 => {
            decrypt_legacy_cbc::<Aes192>(&key, &encryption.iv, pem_block.contents())?
        }
        LegacyPemCipher::Aes256 => {
            decrypt_legacy_cbc::<Aes256>(&key, &encryption.iv, pem_block.contents())?
        }
        LegacyPemCipher::Des => {
            decrypt_legacy_cbc::<Des>(&key, &encryption.iv, pem_block.contents())?
        }
        LegacyPemCipher::DesEde => {
            decrypt_legacy_cbc::<TdesEde2>(&key, &encryption.iv, pem_block.contents())?
        }
        LegacyPemCipher::DesEde3 => {
            decrypt_legacy_cbc::<TdesEde3>(&key, &encryption.iv, pem_block.contents())?
        }
    };
    let private_key = Zeroizing::new(match pem_block.tag() {
        "RSA PRIVATE KEY" => {
            PrivateKeyDer::Pkcs1(PrivatePkcs1KeyDer::from(std::mem::take(&mut *plaintext)))
        }
        "EC PRIVATE KEY" => {
            PrivateKeyDer::Sec1(PrivateSec1KeyDer::from(std::mem::take(&mut *plaintext)))
        }
        _ => return Err(LegacyPemDecryptionFailed),
    });
    rustls_crypto_provider()
        .key_provider
        .load_private_key(private_key.clone_key())
        .map_err(|_| LegacyPemDecryptionFailed)?;
    Ok(private_key)
}

fn derive_legacy_pem_key(
    password: &[u8],
    salt: &[u8],
    key_length: usize,
) -> Result<Zeroizing<Vec<u8>>, LegacyPemDecryptionFailed> {
    let mut key = Zeroizing::new(Vec::new());
    let mut previous = Zeroizing::new(Vec::new());
    while key.len() < key_length {
        let mut digest = Md5::new();
        digest.update(previous.as_slice());
        digest.update(password);
        digest.update(salt);
        previous = Zeroizing::new(digest.finalize().to_vec());
        let remaining = key_length
            .checked_sub(key.len())
            .ok_or(LegacyPemDecryptionFailed)?;
        key.extend(previous.iter().take(remaining).copied());
    }
    Ok(key)
}

fn decrypt_legacy_cbc<C>(
    key: &[u8],
    iv: &[u8],
    ciphertext: &[u8],
) -> Result<Zeroizing<Vec<u8>>, LegacyPemDecryptionFailed>
where
    C: BlockCipherDecrypt,
    cbc::Decryptor<C>: KeyIvInit + BlockModeDecrypt,
{
    let decryptor =
        cbc::Decryptor::<C>::new_from_slices(key, iv).map_err(|_| LegacyPemDecryptionFailed)?;
    let mut plaintext = Zeroizing::new(ciphertext.to_vec());
    let plaintext_length = decryptor
        .decrypt_padded::<Pkcs7>(plaintext.as_mut_slice())
        .map_err(|_| LegacyPemDecryptionFailed)?
        .len();
    plaintext.truncate(plaintext_length);
    Ok(plaintext)
}

fn take_pkcs8_private_key(key_info: PrivateKeyInfoOwned) -> Zeroizing<Box<[u8]>> {
    Zeroizing::new(key_info.private_key.into_bytes())
}

fn load_pem_identity(
    contents: &[u8],
    certificate_label: &str,
    prompter: &mut impl CredentialPrompter,
) -> Result<ClientIdentity, SessionError> {
    let pem_blocks = pem::parse_many(contents)
        .map_err(|error| SessionError::Request(error.to_string()))?
        .into_iter()
        .map(SecretPemBlock::from)
        .collect::<Vec<_>>();
    let certificates = pem_blocks
        .iter()
        .filter(|block| block.tag() == "CERTIFICATE")
        .map(|block| CertificateDer::from(block.contents().to_vec()))
        .collect::<Vec<_>>();
    if certificates.is_empty() {
        return Err(SessionError::Request(
            "Client certificate has no identity".to_owned(),
        ));
    }

    let encrypted_legacy_blocks = pem_blocks
        .iter()
        .filter(|block| {
            block.headers().get("Proc-Type").is_some() || block.headers().get("DEK-Info").is_some()
        })
        .collect::<Vec<_>>();
    if encrypted_legacy_blocks.len() > 1 {
        return Err(SessionError::Request(
            "Client certificate has multiple encrypted private keys".to_owned(),
        ));
    }
    let legacy_key = encrypted_legacy_blocks.first().copied();
    let legacy_encryption = legacy_key.map(parse_legacy_pem_encryption).transpose()?;
    let encrypted_pkcs8 = pem_blocks
        .iter()
        .any(|block| block.tag() == "ENCRYPTED PRIVATE KEY");
    if legacy_key.is_some() && encrypted_pkcs8 {
        return Err(SessionError::Request(
            "Client certificate has multiple encrypted private keys".to_owned(),
        ));
    }

    let private_key = if let Some(pem_block) = legacy_key {
        let encryption = legacy_encryption.as_ref().ok_or_else(|| {
            SessionError::Request("Client certificate has invalid DEK-Info".to_owned())
        })?;
        load_traditional_encrypted_pem(pem_block, encryption, certificate_label, prompter)?
    } else if encrypted_pkcs8 {
        let key_pem = encrypted_pkcs8_pem_block(contents)?;
        prompter.display_message(&format!(
            "Client certificate `{certificate_label}' is encrypted.\n"
        ))?;
        let mut private_key = None;
        for _attempt in 0..2 {
            let Some(password) = prompter.prompt_password("Decryption password: ")? else {
                return Err(SessionError::Request(
                    "Client certificate password prompt aborted".to_owned(),
                ));
            };
            let password = SecretString::new(password);
            match PrivateKeyInfoOwned::from_pkcs8_encrypted_pem(
                &key_pem,
                password.as_str().as_bytes(),
            ) {
                Ok(key_info) => {
                    let key_der = key_info.to_pkcs8_der();
                    drop(take_pkcs8_private_key(key_info));
                    let key_der =
                        key_der.map_err(|error| SessionError::Request(error.to_string()))?;
                    let key_der = Zeroizing::new(key_der.as_bytes().to_vec());
                    private_key = Some(Zeroizing::new(PrivateKeyDer::Pkcs8(
                        PrivatePkcs8KeyDer::from(key_der.as_slice().to_vec()),
                    )));
                    break;
                }
                Err(_) => prompter.display_message("Password incorrect, try again.\n")?,
            }
        }
        private_key.ok_or_else(|| {
            SessionError::Request("Could not decrypt client certificate".to_owned())
        })?
    } else {
        Zeroizing::new(
            pem_private_key(&mut Cursor::new(contents))
                .map_err(|error| SessionError::Request(error.to_string()))?
                .ok_or_else(|| {
                    SessionError::Request("Client certificate has no private key".to_owned())
                })?,
        )
    };

    Ok(ClientIdentity {
        certificates,
        private_key,
    })
}

fn encrypted_pkcs8_pem_block(contents: &[u8]) -> Result<String, SessionError> {
    const BEGIN: &str = "-----BEGIN ENCRYPTED PRIVATE KEY-----";
    const END: &str = "-----END ENCRYPTED PRIVATE KEY-----";
    let text =
        std::str::from_utf8(contents).map_err(|error| SessionError::Request(error.to_string()))?;
    if text.matches(BEGIN).count() != 1 || text.matches(END).count() != 1 {
        return Err(SessionError::Request(
            "Client certificate has an invalid encrypted private key".to_owned(),
        ));
    }
    let (_, body) = text.split_once(BEGIN).ok_or_else(|| {
        SessionError::Request("Client certificate has an invalid encrypted private key".to_owned())
    })?;
    let (body, _) = body.split_once(END).ok_or_else(|| {
        SessionError::Request("Client certificate has an invalid encrypted private key".to_owned())
    })?;
    Ok(format!("{BEGIN}{body}{END}\n"))
}

const PKCS7_DATA_OID: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x01];
const PKCS9_FRIENDLY_NAME_OID: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x14];

fn pkcs12_friendly_name(contents: &[u8]) -> Option<String> {
    let (tag, pfx, _) = take_der_element(contents)?;
    if tag != 0x30 {
        return None;
    }
    let (version_tag, _, rest) = take_der_element(pfx)?;
    if version_tag != 0x02 {
        return None;
    }
    let (content_info_tag, content_info, _) = take_der_element(rest)?;
    if content_info_tag != 0x30 {
        return None;
    }
    let authenticated_safe = unpack_data_content_info(content_info)?;
    let (safe_tag, content_infos, _) = take_der_element(authenticated_safe)?;
    if safe_tag != 0x30 {
        return None;
    }
    let mut remaining = content_infos;
    while !remaining.is_empty() {
        let (info_tag, info, rest) = take_der_element(remaining)?;
        if info_tag == 0x30
            && let Some(safe_contents) = unpack_data_content_info(info)
            && let Some(name) = friendly_name_from_safe_contents(safe_contents)
        {
            return Some(name);
        }
        remaining = rest;
    }
    None
}

fn unpack_data_content_info(content_info: &[u8]) -> Option<&[u8]> {
    let (oid_tag, oid, rest) = take_der_element(content_info)?;
    if oid_tag != 0x06 || oid != PKCS7_DATA_OID {
        return None;
    }
    let (content_tag, explicit_content, _) = take_der_element(rest)?;
    if content_tag != 0xa0 {
        return None;
    }
    let (octet_tag, content, _) = take_der_element(explicit_content)?;
    (octet_tag == 0x04).then_some(content)
}

fn friendly_name_from_safe_contents(safe_contents: &[u8]) -> Option<String> {
    let (sequence_tag, bags, _) = take_der_element(safe_contents)?;
    if sequence_tag != 0x30 {
        return None;
    }
    let mut remaining = bags;
    while !remaining.is_empty() {
        let (bag_tag, bag, rest) = take_der_element(remaining)?;
        if bag_tag == 0x30 {
            let (_, _, bag) = take_der_element(bag)?;
            let (_, _, attributes) = take_der_element(bag)?;
            if let Some((0x31, attributes, _)) = take_der_element(attributes)
                && let Some(name) = friendly_name_from_attributes(attributes)
            {
                return Some(name);
            }
        }
        remaining = rest;
    }
    None
}

fn friendly_name_from_attributes(attributes: &[u8]) -> Option<String> {
    let mut remaining = attributes;
    while !remaining.is_empty() {
        let (attribute_tag, attribute, rest) = take_der_element(remaining)?;
        if attribute_tag == 0x30 {
            let (oid_tag, oid, rest) = take_der_element(attribute)?;
            if oid_tag == 0x06 && oid == PKCS9_FRIENDLY_NAME_OID {
                let (values_tag, values, _) = take_der_element(rest)?;
                if values_tag != 0x31 {
                    return None;
                }
                let (name_tag, name, _) = take_der_element(values)?;
                if name_tag == 0x1e {
                    return decode_bmp_string(name);
                }
            }
        }
        remaining = rest;
    }
    None
}

fn decode_bmp_string(value: &[u8]) -> Option<String> {
    let (pairs, remainder) = value.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_be_bytes(*pair)).collect();
    String::from_utf16(&units).ok()
}

fn take_der_element(input: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *input.first()?;
    let first_length = *input.get(1)?;
    let (length, value_start) = if first_length & 0x80 == 0 {
        (usize::from(first_length), 2)
    } else {
        let length_byte_count = usize::from(first_length & 0x7f);
        if length_byte_count == 0 {
            return None;
        }
        let length_end = 2usize.checked_add(length_byte_count)?;
        let encoded_length = input.get(2..length_end)?;
        let mut length = 0usize;
        for byte in encoded_length {
            length = length.checked_mul(256)?.checked_add(usize::from(*byte))?;
        }
        (length, length_end)
    };
    let value_end = value_start.checked_add(length)?;
    let value = input.get(value_start..value_end)?;
    let remaining = input.get(value_end..)?;
    Some((tag, value, remaining))
}

fn send_request(
    client: &Client,
    method: Method,
    url: Url,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    credentials: Option<Credentials>,
    failure_context: &RequestFailureContext,
) -> Result<DavResponse, SessionError> {
    let mut builder = client.request(method, url).body(body);
    for (name, value) in headers {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| SessionError::Request(error.to_string()))?;
        let value = HeaderValue::from_str(&value)
            .map_err(|error| SessionError::Request(error.to_string()))?;
        builder = builder.header(name, value);
    }
    if let Some(credentials) = credentials {
        builder = builder.basic_auth(
            credentials.username.as_str(),
            Some(credentials.password.as_str()),
        );
    }
    let response = builder.send().map_err(|error| {
        let is_connect = error.is_connect();
        let detail = error_detail(&error);
        let message = error.without_url().to_string();
        if is_connect && is_name_resolution_error(&detail) {
            SessionError::Dns {
                host: failure_context.host.clone(),
            }
        } else if is_connect && is_wrong_version_error(&detail) {
            SessionError::TlsHandshake(
                "SSL handshake failed: SSL error: wrong version number".to_owned(),
            )
        } else if is_connect {
            let detail = if detail.to_ascii_lowercase().contains("connection refused") {
                "Connection refused".to_owned()
            } else {
                detail
            };
            match &failure_context.proxy {
                Some(proxy) => SessionError::ProxyConnect {
                    host: proxy.host.clone(),
                    port: proxy.port.clone(),
                    detail,
                },
                None => SessionError::Connect {
                    host: failure_context.host.clone(),
                    port: failure_context.port.clone(),
                    detail,
                },
            }
        } else {
            SessionError::Request(message)
        }
    })?;
    collect_response(response)
}

fn error_detail(error: &reqwest::Error) -> String {
    let mut detail = None;
    let mut source = error.source();
    while let Some(cause) = source {
        detail = Some(cause.to_string());
        source = cause.source();
    }
    detail.unwrap_or_else(|| "connection failed".to_owned())
}

fn is_wrong_version_error(detail: &str) -> bool {
    detail.contains("InvalidContentType")
        || detail.to_ascii_lowercase().contains("wrong version number")
}

fn is_name_resolution_error(detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    detail.contains("name or service not known")
        || detail.contains("failed to lookup")
        || detail.contains("error resolving dns")
}

fn collect_response(response: Response) -> Result<DavResponse, SessionError> {
    let status = response.status().as_u16();
    let final_url = Some(response.url().clone());
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();
    let body = read_bounded_body(response, MAX_RESPONSE_BODY_SIZE)?;
    Ok(DavResponse {
        status,
        headers,
        body,
        final_url,
        authentication_retries: 0,
    })
}

fn read_bounded_body(reader: impl Read, limit: usize) -> Result<Vec<u8>, SessionError> {
    let read_limit = u64::try_from(limit)
        .ok()
        .and_then(|limit| limit.checked_add(1))
        .ok_or_else(|| SessionError::Request("response size limit is invalid".to_owned()))?;
    let mut body = Vec::new();
    reader
        .take(read_limit)
        .read_to_end(&mut body)
        .map_err(|error| SessionError::Request(error.to_string()))?;
    if body.len() > limit {
        return Err(SessionError::Request(
            "response body exceeds the 64 MiB limit".to_owned(),
        ));
    }
    Ok(body)
}

fn netrc_credentials(host: &str) -> Option<Credentials> {
    let home = env::var_os("HOME")?;
    let contents =
        Zeroizing::new(fs::read_to_string(std::path::PathBuf::from(home).join(".netrc")).ok()?);
    parse_netrc_credentials(&contents, host)
}

fn parse_netrc_credentials(contents: &str, host: &str) -> Option<Credentials> {
    let mut tokens = contents
        .lines()
        .flat_map(|line| line.split('#').next().into_iter())
        .flat_map(str::split_whitespace);
    while let Some(token) = tokens.next() {
        if token != "machine" || tokens.next()? != host {
            continue;
        }
        let mut username = None;
        let mut password = None;
        while let Some(field) = tokens.next() {
            match field {
                "machine" | "default" => break,
                "login" => {
                    username = tokens
                        .next()
                        .map(|value| SecretString::new(value.to_owned()));
                }
                "password" => {
                    password = tokens
                        .next()
                        .map(|value| SecretString::new(value.to_owned()));
                }
                _ => {}
            }
        }
        if let (Some(username), Some(password)) = (username, password) {
            return Some(Credentials { username, password });
        }
    }
    None
}

fn request_url(base_url: &Url, path: &str) -> Result<Url, SessionError> {
    let request_url = base_url
        .join(path)
        .map_err(|error| SessionError::InvalidUrl(error.to_string()))?;
    if request_url.origin() != base_url.origin() {
        return Err(SessionError::InvalidUrl(
            "Request URL must remain on the session origin".to_owned(),
        ));
    }
    Ok(request_url)
}

fn normalized_path(path: &str) -> String {
    if path.ends_with('/') {
        path.to_owned()
    } else {
        format!("{path}/")
    }
}

fn reason_phrase(status: u16) -> String {
    reqwest::StatusCode::from_u16(status)
        .ok()
        .and_then(|status| status.canonical_reason().map(str::to_owned))
        .unwrap_or_else(|| "Unknown status".to_owned())
}

fn certificate_error_detail(error: &TlsError) -> String {
    match error {
        TlsError::InvalidCertificate(rustls::CertificateError::UnknownIssuer) => {
            "issuer is not trusted".to_owned()
        }
        TlsError::InvalidCertificate(
            rustls::CertificateError::NotValidForName
            | rustls::CertificateError::NotValidForNameContext { .. },
        ) => "certificate issued for a different hostname".to_owned(),
        _ => error.to_string(),
    }
}

fn can_prompt_for_certificate(error: &TlsError) -> bool {
    let error_detail = error.to_string();
    let apple_certificate_policy_error = matches!(
        error,
        TlsError::InvalidCertificate(rustls::CertificateError::Other(_))
    ) && {
        let error_detail = error_detail.to_ascii_lowercase();
        error_detail.contains("certificate is not standards compliant")
            || error_detail.contains("invalid certificate subject name")
    };

    apple_certificate_policy_error
        || error_detail.contains("CaUsedAsEndEntity")
        || matches!(
            error,
            TlsError::InvalidCertificate(
                rustls::CertificateError::UnknownIssuer
                    | rustls::CertificateError::Expired
                    | rustls::CertificateError::ExpiredContext { .. }
                    | rustls::CertificateError::NotValidYet
                    | rustls::CertificateError::NotValidYetContext { .. }
                    | rustls::CertificateError::NotValidForName
                    | rustls::CertificateError::NotValidForNameContext { .. }
            )
        )
}

fn certificate_prompt(
    host: &str,
    error: &TlsError,
    presented: &CertificateDer<'_>,
) -> Result<String, SessionError> {
    let (remaining, certificate) = parse_x509_certificate(presented.as_ref())
        .map_err(|error| SessionError::Request(error.to_string()))?;
    if !remaining.is_empty() {
        return Err(SessionError::Request(
            "Trailing data after server certificate".to_owned(),
        ));
    }
    let identity = certificate_identity(&certificate)?;
    let display_identity = identity.as_deref().map(output::escape_terminal_controls);
    let mut prompt = match display_identity.as_deref() {
        Some(identity) => {
            format!("WARNING: Untrusted server certificate presented for `{identity}':\n")
        }
        None => "WARNING: Untrusted server certificate presented:\n\n".to_owned(),
    };
    let digest = Sha256::digest(presented.as_ref())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(":");
    writeln!(prompt, "Server certificate SHA-256 digest: {digest}")
        .map_err(|error| SessionError::Request(error.to_string()))?;
    if is_hostname_mismatch(error) || identity.as_deref().is_some_and(|identity| identity != host) {
        if let Some(identity) = display_identity.as_deref() {
            writeln!(
                prompt,
                "Certificate was issued to hostname `{identity}' rather than `{host}'"
            )
            .map_err(|error| SessionError::Request(error.to_string()))?;
        }
        prompt.push_str("This connection could have been intercepted.\n");
    }
    let subject = certificate_common_name(certificate.subject())?;
    writeln!(
        prompt,
        "Issued to: {}",
        output::escape_terminal_controls(&subject)
    )
    .map_err(|error| SessionError::Request(error.to_string()))?;
    let issuer = certificate_common_name(certificate.issuer())?;
    writeln!(
        prompt,
        "Issued by: {}",
        output::escape_terminal_controls(&issuer)
    )
    .map_err(|error| SessionError::Request(error.to_string()))?;
    let not_before = format_certificate_time(certificate.validity().not_before.to_datetime())?;
    let not_after = format_certificate_time(certificate.validity().not_after.to_datetime())?;
    writeln!(
        prompt,
        "Certificate is valid from {not_before} to {not_after}"
    )
    .map_err(|error| SessionError::Request(error.to_string()))?;
    prompt.push_str("Do you wish to accept the certificate? (y/n) ");
    Ok(prompt)
}

fn certificate_identity(certificate: &X509Certificate<'_>) -> Result<Option<String>, SessionError> {
    let subject_alt_name = certificate
        .subject_alternative_name()
        .map_err(|error| SessionError::Request(error.to_string()))?;
    if let Some(identity) = subject_alt_name.and_then(|extension| {
        extension
            .value
            .general_names
            .iter()
            .find_map(|name| match name {
                GeneralName::DNSName(name) => Some((*name).to_owned()),
                _ => None,
            })
    }) {
        return Ok(Some(identity));
    }
    let common_name = certificate_common_name(certificate.subject())?;
    Ok((!common_name.is_empty()).then_some(common_name))
}

fn certificate_common_name(name: &X509Name<'_>) -> Result<String, SessionError> {
    let Some(entry) = name.iter_common_name().next() else {
        return Ok(String::new());
    };
    entry
        .as_str()
        .map(str::to_owned)
        .map_err(|error| SessionError::Request(error.to_string()))
}

fn format_certificate_time(value: time::OffsetDateTime) -> Result<String, SessionError> {
    let output_format = time::format_description::parse_borrowed::<3>(
        "[weekday repr:short], [day padding:zero] [month repr:short] [year] [hour]:[minute]:[second] GMT",
    )
    .map_err(|error| SessionError::Request(error.to_string()))?;
    value
        .to_offset(time::UtcOffset::UTC)
        .format(&output_format)
        .map_err(|error| SessionError::Request(error.to_string()))
}

fn is_hostname_mismatch(error: &TlsError) -> bool {
    matches!(
        error,
        TlsError::InvalidCertificate(
            rustls::CertificateError::NotValidForName
                | rustls::CertificateError::NotValidForNameContext { .. }
        )
    )
}

#[cfg(test)]
mod tests {
    #![expect(clippy::expect_used, reason = "test code")]

    use super::{
        Credentials, DavSession, DecodePrivateKey, Pkcs12Bags, PrivateKeyInfo, PrivateKeyInfoOwned,
        RequestFailureContext, SecretString, SessionError, Zeroizing, can_prompt_for_certificate,
        client_identity_from_pkcs12_bags, decrypt_traditional_pem_key, encode_pkcs12_private_key,
        install_crypto_provider, is_wrong_version_error, load_client_identity, load_pem_identity,
        load_pkcs12_identity, parse_legacy_pem_encryption, parse_netrc_credentials,
        pkcs12_friendly_name, read_bounded_body, request_url, rustls_crypto_provider, send_request,
        session_redirect_policy, take_pkcs8_private_key, x509_names_match,
    };
    use crate::{
        config::TlsOptions,
        dav::locks::{Lock, LockDepth, LockScope, LockTimeout},
        terminal::{CredentialPrompter, Terminal, TerminalError},
    };
    use openssl::{
        asn1::{Asn1Integer, Asn1Time, Asn1Type},
        bn::BigNum,
        hash::MessageDigest,
        nid::Nid,
        pkcs12::Pkcs12,
        pkey::PKey,
        rsa::Rsa,
        x509::{X509, X509NameBuilder, extension::SubjectAlternativeName},
    };
    use reqwest::{Method, Url, blocking::Client};
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use std::{
        collections::VecDeque,
        io::{BufRead, BufReader, Cursor, Read, Write},
        net::{TcpListener, TcpStream},
        path::PathBuf,
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };
    use x509_parser::{asn1_rs::FromDer, x509::X509Name};

    const ENCRYPTED_PKCS12_FIXTURE: &[u8] =
        include_bytes!("../tests/contract/fixtures/tls/client-encrypted.p12");
    const ENCRYPTED_PEM_FIXTURE: &[u8] =
        include_bytes!("../tests/contract/fixtures/tls/client-encrypted.pem");
    const WRONG_IDENTITY_CERTIFICATE_FIXTURE: &[u8] =
        include_bytes!("../tests/contract/fixtures/tls/server-wrong-identity.pem");
    const LEGACY_RSA_CERTIFICATE_FIXTURE: &[u8] =
        include_bytes!("../tests/contract/fixtures/tls/client-legacy-rsa-cert.pem");
    const LEGACY_EC_CERTIFICATE_FIXTURE: &[u8] =
        include_bytes!("../tests/contract/fixtures/tls/client-legacy-ec-cert.pem");
    const LEGACY_AES_128_CBC_KEY_FIXTURE: &[u8] =
        include_bytes!("../tests/contract/fixtures/tls/client-legacy-encrypted-aes-128-cbc.pem");
    const LEGACY_AES_192_CBC_KEY_FIXTURE: &[u8] =
        include_bytes!("../tests/contract/fixtures/tls/client-legacy-encrypted-aes-192-cbc.pem");
    const LEGACY_AES_256_CBC_KEY_FIXTURE: &[u8] =
        include_bytes!("../tests/contract/fixtures/tls/client-legacy-encrypted-aes-256-cbc.pem");
    const LEGACY_DES_CBC_KEY_FIXTURE: &[u8] =
        include_bytes!("../tests/contract/fixtures/tls/client-legacy-encrypted-des-cbc.pem");
    const LEGACY_DES_EDE_CBC_KEY_FIXTURE: &[u8] =
        include_bytes!("../tests/contract/fixtures/tls/client-legacy-encrypted-des-ede-cbc.pem");
    const LEGACY_DES_EDE3_CBC_KEY_FIXTURE: &[u8] =
        include_bytes!("../tests/contract/fixtures/tls/client-legacy-encrypted-des-ede3-cbc.pem");
    const LEGACY_EC_SEC1_KEY_FIXTURE: &[u8] =
        include_bytes!("../tests/contract/fixtures/tls/client-legacy-encrypted-ec-sec1.pem");

    #[test]
    fn rustls_crypto_provider_includes_post_quantum_key_exchange() {
        let provider = rustls_crypto_provider();
        let groups = provider.kx_groups;
        let pq = rustls::NamedGroup::X25519MLKEM768;
        let supports_pq = groups.iter().any(|group| group.name() == pq);
        assert!(supports_pq);
    }

    #[test]
    fn encodes_pkcs12_private_key_into_zeroizing_der() {
        let private_key_der = Zeroizing::new(
            test_rsa_key()
                .private_key_to_pkcs8()
                .expect("encode test PKCS#12 key"),
        );
        let private_key_info =
            PrivateKeyInfo::parse(private_key_der.as_slice()).expect("decode test PKCS#12 key");

        let private_key: Zeroizing<PrivateKeyDer<'static>> =
            encode_pkcs12_private_key(private_key_info);

        assert!(
            rustls_crypto_provider()
                .key_provider
                .load_private_key(private_key.clone_key())
                .is_ok()
        );
    }

    #[test]
    fn takes_pkcs8_private_key_into_zeroizing_storage() {
        let encoded_key = Zeroizing::new(
            test_rsa_key()
                .private_key_to_pkcs8()
                .expect("encode test PKCS#8 key"),
        );
        let key_info = PrivateKeyInfoOwned::from_pkcs8_der(encoded_key.as_slice())
            .expect("decode test PKCS#8 key");
        let expected = Zeroizing::new(key_info.private_key.as_bytes().to_vec());

        let private_key: Zeroizing<Box<[u8]>> = take_pkcs8_private_key(key_info);

        assert_eq!(&**private_key, expected.as_slice());
    }

    #[test]
    fn credentials_debug_redacts_values() {
        let credentials = Credentials {
            username: SecretString::new("user-sentinel".to_owned()),
            password: SecretString::new("password-sentinel".to_owned()),
        };

        let debug_output = format!("{credentials:?}");

        assert!(!debug_output.contains("user-sentinel"));
        assert!(!debug_output.contains("password-sentinel"));
    }

    #[test]
    fn netrc_credentials_selects_matching_machine() {
        let contents = concat!(
            "# ignored comment\n",
            "machine other.example login other password wrong\n",
            "machine dav.example login user password secret\n",
            "machine next.example login next password next-secret\n",
        );

        let credentials =
            parse_netrc_credentials(contents, "dav.example").expect("matching machine credentials");

        assert_eq!(credentials.username.as_str(), "user");
        assert_eq!(credentials.password.as_str(), "secret");
    }

    #[test]
    fn basic_auth_request_sends_expected_header() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind auth server");
        let address = listener.local_addr().expect("get auth server address");
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept auth request");
            let mut reader = BufReader::new(stream);
            let mut request = String::new();
            loop {
                let mut line = String::new();
                let length = reader.read_line(&mut line).expect("read request line");
                if length == 0 {
                    break;
                }
                let is_end = line == "\r\n";
                request.push_str(&line);
                if is_end {
                    break;
                }
            }
            reader
                .get_mut()
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .expect("write auth response");
            request
        });
        install_crypto_provider().expect("install test crypto provider");
        let client = Client::builder()
            .timeout(Duration::from_secs(3))
            .build()
            .expect("build auth client");
        let url = Url::parse(&format!("http://{address}/resource")).expect("valid auth server URL");

        let response = send_request(
            &client,
            Method::GET,
            url,
            Vec::new(),
            Vec::new(),
            Some(Credentials {
                username: SecretString::new("user".to_owned()),
                password: SecretString::new("pass".to_owned()),
            }),
            &RequestFailureContext {
                host: "127.0.0.1".to_owned(),
                port: address.port().to_string(),
                proxy: None,
            },
        )
        .expect("send authenticated request");
        let request = server.join().expect("join auth server");
        let authorization = request.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("authorization")
                .then_some(value.trim())
        });

        assert_eq!(response.status, 200);
        assert_eq!(authorization, Some("Basic dXNlcjpwYXNz"));
    }

    #[test]
    fn prompts_for_macos_certificate_policy_errors_without_accepting_other_errors() {
        let macos_error = rustls::Error::InvalidCertificate(rustls::CertificateError::Other(
            rustls::OtherError(Arc::new(std::io::Error::other(
                "certificate is not standards compliant: -67901",
            ))),
        ));
        let subject_name_error = rustls::Error::InvalidCertificate(
            rustls::CertificateError::Other(rustls::OtherError(Arc::new(std::io::Error::other(
                "An invalid certificate subject name was encountered.: -67655",
            )))),
        );
        let unrelated_error =
            rustls::Error::InvalidCertificate(rustls::CertificateError::Other(rustls::OtherError(
                Arc::new(std::io::Error::other("unclassified certificate error")),
            )));

        assert!(can_prompt_for_certificate(&macos_error));
        assert!(can_prompt_for_certificate(&subject_name_error));
        assert!(!can_prompt_for_certificate(&unrelated_error));
    }

    #[test]
    fn request_url_rejects_an_absolute_url_from_another_origin() {
        let base_url = Url::parse("https://dav.example/collection/").expect("valid base URL");

        let result = request_url(&base_url, "https://attacker.example/steal");

        assert!(matches!(result, Err(SessionError::InvalidUrl(_))));
    }

    #[test]
    fn request_url_rejects_a_network_path_from_another_origin() {
        let base_url = Url::parse("https://dav.example/collection/").expect("valid base URL");

        let result = request_url(&base_url, "//attacker.example/steal");

        assert!(matches!(result, Err(SessionError::InvalidUrl(_))));
    }

    #[test]
    fn rejects_lock_roots_outside_the_session_origin() {
        let mut session = session_with_current_path("/");

        let result = session.add_lock(test_lock(
            "opaquelocktoken:foreign",
            "https://attacker.example/resource",
            LockDepth::Zero,
        ));

        assert!(matches!(result, Err(SessionError::Request(_))));
        assert_eq!(0, session.locks().len());
    }

    #[test]
    fn stored_lock_roots_are_normalized_before_header_use() {
        let mut session = session_with_current_path("/");
        let root = "https://dav.example/resource\r\nIf: injected";
        let result = session.add_lock(test_lock("opaquelocktoken:root", root, LockDepth::Zero));

        if result.is_ok() {
            assert!(
                session
                    .locks()
                    .first()
                    .expect("normalized lock remains")
                    .root
                    .chars()
                    .all(|character| !character.is_control())
            );
        } else {
            assert_eq!(0, session.locks().len());
        }
    }

    #[test]
    fn copy_uses_the_destination_resource_lock_token() {
        let mut session = session_with_current_path("/");
        session
            .add_lock(test_lock(
                "opaquelocktoken:destination",
                "https://dav.example/destination",
                LockDepth::Zero,
            ))
            .expect("add destination lock");
        let source = Url::parse("https://dav.example/source").expect("valid source URL");
        session
            .add_lock(test_lock(
                "opaquelocktoken:source",
                "https://dav.example/source",
                LockDepth::Zero,
            ))
            .expect("add source lock");
        let headers = vec![(
            "Destination".to_owned(),
            "https://dav.example/destination".to_owned(),
        )];

        let result = session
            .headers_with_lock_tokens(
                &Method::from_bytes(b"COPY").expect("valid COPY method"),
                &source,
                &headers,
            )
            .expect("build COPY headers");

        assert!(result.iter().any(|(name, value)| {
            name == "If"
                && value == "<https://dav.example/destination> (<opaquelocktoken:destination>)"
        }));

        let move_headers = session
            .headers_with_lock_tokens(
                &Method::from_bytes(b"MOVE").expect("valid MOVE method"),
                &source,
                &headers,
            )
            .expect("build MOVE headers");
        assert!(move_headers.iter().any(|(name, value)| {
            name == "If"
                && value.contains("<https://dav.example/source> (<opaquelocktoken:source>)")
                && value
                    .contains("<https://dav.example/destination> (<opaquelocktoken:destination>)")
        }));
    }

    #[test]
    fn same_resource_lock_tokens_share_one_required_condition_list() {
        let mut session = session_with_current_path("/");
        session
            .add_lock(test_lock(
                "opaquelocktoken:first",
                "https://dav.example/resource",
                LockDepth::Zero,
            ))
            .expect("add first lock");
        session
            .add_lock(test_lock(
                "opaquelocktoken:second",
                "https://dav.example/resource",
                LockDepth::Zero,
            ))
            .expect("add second lock");
        let target = Url::parse("https://dav.example/resource").expect("valid resource URL");

        let result = session
            .headers_with_lock_tokens(&Method::PUT, &target, &[])
            .expect("build PUT headers");

        assert!(result.iter().any(|(name, value)| {
            name == "If"
                && value == "<https://dav.example/resource> (<opaquelocktoken:first> <opaquelocktoken:second>)"
        }));
    }

    #[test]
    fn unlock_includes_an_infinite_lock_on_the_parent() {
        let mut session = session_with_current_path("/");
        session
            .add_lock(test_lock(
                "opaquelocktoken:parent",
                "https://dav.example/collection",
                LockDepth::Infinite,
            ))
            .expect("add parent lock");
        let target =
            Url::parse("https://dav.example/collection/lock-null").expect("valid lock-null URL");
        let headers = vec![(
            "Lock-Token".to_owned(),
            "<opaquelocktoken:child>".to_owned(),
        )];

        let result = session
            .headers_with_lock_tokens(
                &Method::from_bytes(b"UNLOCK").expect("valid UNLOCK method"),
                &target,
                &headers,
            )
            .expect("build UNLOCK headers");

        assert!(result.iter().any(|(name, value)| {
            name == "If" && value == "<https://dav.example/collection> (<opaquelocktoken:parent>)"
        }));
    }

    #[test]
    fn recursive_delete_removes_descendant_locks_only() {
        let mut session = session_with_current_path("/");
        session
            .add_lock(test_lock(
                "opaquelocktoken:descendant",
                "https://dav.example/collection/child",
                LockDepth::Zero,
            ))
            .expect("add descendant lock");
        session
            .add_lock(test_lock(
                "opaquelocktoken:sibling",
                "https://dav.example/collectionary/child",
                LockDepth::Zero,
            ))
            .expect("add sibling lock");

        session
            .remove_locks_for_path("/collection/", true)
            .expect("remove collection locks");

        assert_eq!(1, session.locks().len());
        assert_eq!(
            "opaquelocktoken:sibling",
            session.locks().first().expect("sibling lock remains").token
        );
    }

    #[test]
    fn failed_unlock_keeps_the_stored_lock() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind unlock server");
        let address = listener.local_addr().expect("get unlock server address");
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept unlock request");
            let mut request = [0_u8; 2048];
            let request_length = stream.read(&mut request).expect("read unlock request");
            assert_ne!(request_length, 0);
            stream
                .write_all(
                    b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .expect("write unlock failure");
        });
        let mut session = session_with_current_path("/");
        session.base_url = Url::parse(&format!("http://{address}/")).expect("valid server URL");
        session.host = "127.0.0.1".to_owned();
        session.port = address.port().to_string();
        session
            .add_lock(test_lock(
                "opaquelocktoken:retained",
                &format!("http://{address}/resource"),
                LockDepth::Zero,
            ))
            .expect("add stored lock");
        let mut terminal = Terminal::new().expect("create terminal");

        let result = crate::dav::locks::unlock(&mut session, "/resource", &mut terminal);
        server.join().expect("join unlock server");

        assert!(matches!(
            result,
            Err(crate::dav::locks::LockError::HttpStatus(500))
        ));
        assert!(
            session
                .stored_lock("/resource")
                .expect("find stored lock")
                .is_some()
        );
    }

    #[test]
    fn request_url_accepts_a_path_on_the_session_origin() {
        let base_url = Url::parse("https://dav.example/collection/").expect("valid base URL");

        let result = request_url(&base_url, "resource.txt");

        assert_eq!(
            result.expect("same-origin URL").as_str(),
            "https://dav.example/collection/resource.txt"
        );
    }

    #[test]
    fn cross_origin_redirect_does_not_forward_a_post_body() {
        let redirect_listener = TcpListener::bind("127.0.0.1:0").expect("bind redirect server");
        let redirect_address = redirect_listener
            .local_addr()
            .expect("get redirect server address");
        let target_listener = TcpListener::bind("127.0.0.1:0").expect("bind target server");
        target_listener
            .set_nonblocking(true)
            .expect("set target listener nonblocking");
        let target_address = target_listener
            .local_addr()
            .expect("get target server address");
        let target_server = thread::spawn(move || {
            let Some(mut stream) = accept_with_timeout(&target_listener) else {
                return false;
            };
            let mut request = [0_u8; 2048];
            let length = stream.read(&mut request).expect("read forwarded request");
            let body_was_forwarded = request
                .get(..length)
                .is_some_and(|request| request.windows(11).any(|part| part == b"secret body"));
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .expect("write target response");
            body_was_forwarded
        });
        let redirect_server = thread::spawn(move || {
            let (mut stream, _) = redirect_listener.accept().expect("accept source request");
            let mut request = [0_u8; 2048];
            let request_length = stream.read(&mut request).expect("read source request");
            assert_ne!(request_length, 0);
            let response = format!(
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{target_address}/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            stream
                .write_all(response.as_bytes())
                .expect("write source redirect");
        });
        install_crypto_provider().expect("install test crypto provider");
        let client = Client::builder()
            .redirect(session_redirect_policy())
            .timeout(Duration::from_secs(3))
            .build()
            .expect("build test client");

        let response = client
            .post(format!("http://{redirect_address}/upload"))
            .body("secret body")
            .send()
            .expect("send redirected request");
        let status = response.status();
        redirect_server.join().expect("join redirect server");
        let body_was_forwarded = target_server.join().expect("join target server");

        assert_eq!(status.as_u16(), 307);
        assert!(!body_was_forwarded);
    }

    #[test]
    fn accept_with_timeout_returns_a_blocking_stream() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        listener
            .set_nonblocking(true)
            .expect("set test server nonblocking");
        let address = listener.local_addr().expect("get test server address");
        let (connected_sender, connected_receiver) = std::sync::mpsc::channel();
        let (release_sender, release_receiver) = std::sync::mpsc::channel();
        let client = thread::spawn(move || {
            let _stream = TcpStream::connect(address).expect("connect test client");
            connected_sender.send(()).expect("signal client connection");
            release_receiver.recv().expect("wait for test read");
        });
        let mut stream = accept_with_timeout(&listener).expect("accept test connection");
        connected_receiver
            .recv()
            .expect("wait for client connection");
        stream
            .set_read_timeout(Some(Duration::from_millis(100)))
            .expect("set test read timeout");

        let mut byte = [0_u8; 1];
        let read_started = Instant::now();
        let read_result = stream.read(&mut byte);
        let read_duration = read_started.elapsed();
        release_sender.send(()).expect("release test client");
        client.join().expect("join test client");

        let read_error = read_result.expect_err("read should time out without request data");
        assert!(matches!(
            read_error.kind(),
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
        ));
        assert!(
            read_duration >= Duration::from_millis(50),
            "read returned before its timeout: {read_duration:?}"
        );
    }

    #[test]
    fn same_origin_redirect_is_followed() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind redirect server");
        listener
            .set_nonblocking(true)
            .expect("set redirect listener nonblocking");
        let address = listener.local_addr().expect("get redirect server address");
        let server = thread::spawn(move || {
            for request_number in 0..2 {
                let Some(mut stream) = accept_with_timeout(&listener) else {
                    return request_number;
                };
                let mut request = [0_u8; 2048];
                let request_length = stream.read(&mut request).expect("read redirect request");
                assert_ne!(request_length, 0);
                let response = if request_number == 0 {
                    format!(
                        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{address}/final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned()
                };
                stream
                    .write_all(response.as_bytes())
                    .expect("write redirect response");
            }
            2
        });
        install_crypto_provider().expect("install test crypto provider");
        let client = Client::builder()
            .redirect(session_redirect_policy())
            .timeout(Duration::from_secs(3))
            .build()
            .expect("build test client");

        let response = client
            .get(format!("http://{address}/start"))
            .send()
            .expect("send redirected request");
        let status = response.status();
        let request_count = server.join().expect("join redirect server");

        assert_eq!(status.as_u16(), 200);
        assert_eq!(request_count, 2);
    }

    fn accept_with_timeout(listener: &TcpListener) -> Option<TcpStream> {
        let deadline = Instant::now().checked_add(Duration::from_secs(2))?;
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream
                        .set_nonblocking(false)
                        .expect("set accepted stream blocking");
                    return Some(stream);
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return None;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => return None,
            }
        }
    }

    #[test]
    fn read_bounded_body_rejects_a_body_above_the_limit() {
        let body = Cursor::new(b"oversized".to_vec());

        let result = read_bounded_body(body, 4);

        assert!(matches!(result, Err(SessionError::Request(_))));
    }

    #[test]
    fn read_bounded_body_accepts_a_body_at_the_limit() {
        let body = Cursor::new(b"small".to_vec());

        let result = read_bounded_body(body, 5);

        assert_eq!(result.expect("body within limit"), b"small");
    }

    #[test]
    fn collection_prompt_escapes_bidi_markers_in_its_path() {
        let session = session_with_current_path("/collection/\u{202e}");
        let prompt = session.prompt();

        assert!(!prompt.contains('\u{202e}'));
        assert!(prompt.contains("\\u{202e}"));
    }

    #[test]
    fn session_path_errors_escape_bidi_markers() {
        let raw_path = "/collection/\u{202e}";
        let errors = [
            SessionError::NotWebDav {
                status: 404,
                reason: "Not Found".to_owned(),
                path: raw_path.to_owned(),
            },
            SessionError::AuthenticationAborted {
                path: raw_path.to_owned(),
            },
            SessionError::AuthenticationRejected {
                path: raw_path.to_owned(),
            },
        ];

        for error in errors {
            let message = error.to_string();

            assert!(!message.contains('\u{202e}'));
            assert!(message.contains("\\u{202e}"));
        }
    }

    #[test]
    fn detects_a_tls_request_sent_to_a_plain_http_server() {
        assert!(is_wrong_version_error(
            "received corrupt message of type InvalidContentType"
        ));
    }

    #[test]
    fn certificate_prompt_preserves_identity_digest_and_validity_fields() {
        let certificate = X509::from_pem(WRONG_IDENTITY_CERTIFICATE_FIXTURE)
            .expect("parse fixed certificate fixture");
        let presented = CertificateDer::from(
            certificate
                .to_der()
                .expect("encode fixed certificate fixture"),
        );
        let error = super::TlsError::InvalidCertificate(rustls::CertificateError::UnknownIssuer);

        let prompt = super::certificate_prompt("127.0.0.1", &error, &presented)
            .expect("format certificate prompt");

        assert_eq!(
            prompt,
            concat!(
                "WARNING: Untrusted server certificate presented for `wrong.example.test':\n",
                "Server certificate SHA-256 digest: d5:89:37:28:99:4b:0d:7d:5c:48:95:29:f1:05:4d:1f:e5:7a:c6:5c:62:d5:f8:9e:c9:2e:25:e5:76:8c:7b:c8\n",
                "Certificate was issued to hostname `wrong.example.test' rather than `127.0.0.1'\n",
                "This connection could have been intercepted.\n",
                "Issued to: wrong.example.test\n",
                "Issued by: wrong.example.test\n",
                "Certificate is valid from Fri, 13 Nov 2026 13:48:08 GMT to Mon, 10 Nov 2036 13:48:08 GMT\n",
                "Do you wish to accept the certificate? (y/n) "
            )
        );
    }

    #[test]
    fn certificate_prompt_escapes_control_characters_in_names() {
        let certificate = certificate_with_common_name("wrong\u{1b}[31m\u{202e}.example");
        let presented = CertificateDer::from(certificate);
        let error = super::TlsError::InvalidCertificate(rustls::CertificateError::UnknownIssuer);

        let prompt = super::certificate_prompt("127.0.0.1", &error, &presented)
            .expect("format certificate prompt");

        assert!(!prompt.as_bytes().contains(&0x1b));
        assert!(prompt.contains("wrong\\u{1b}[31m\\u{202e}.example"));
        assert!(prompt.contains("Issued to: wrong\\u{1b}[31m\\u{202e}.example\n"));
        assert!(prompt.contains("Issued by: wrong\\u{1b}[31m\\u{202e}.example\n"));
    }

    fn test_lock(token: &str, root: &str, depth: LockDepth) -> Lock {
        Lock {
            token: token.to_owned(),
            root: root.to_owned(),
            depth,
            scope: LockScope::Exclusive,
            timeout: Some(LockTimeout::Infinite),
            owner: None,
        }
    }

    fn session_with_current_path(current_path: &str) -> DavSession {
        install_crypto_provider().expect("install crypto provider");
        let (event_sender, event_receiver) = std::sync::mpsc::channel();
        let client = Client::builder().build().expect("build HTTP client");
        let base_url = Url::parse("https://dav.example/").expect("valid base URL");

        DavSession {
            client,
            base_url,
            host: "dav.example".to_owned(),
            port: "443".to_owned(),
            current_path: current_path.to_owned(),
            previous_path: None,
            dav_enabled: true,
            event_sender,
            event_receiver,
            connection_status_pending: false,
            proxy: None,
            credentials: None,
            locks: Vec::new(),
        }
    }

    fn certificate_with_common_name(common_name: &str) -> Vec<u8> {
        certificate_with_names(common_name, None)
    }

    fn certificate_with_dns_name(common_name: &str, dns_name: &str) -> Vec<u8> {
        certificate_with_names(common_name, Some(dns_name))
    }

    fn certificate_with_names(common_name: &str, dns_name: Option<&str>) -> Vec<u8> {
        let private_key = PKey::from_rsa(Rsa::generate(2048).expect("generate RSA key"))
            .expect("create private key");
        certificate_with_private_key(common_name, dns_name, &private_key)
    }

    fn certificate_with_private_key(
        common_name: &str,
        dns_name: Option<&str>,
        private_key: &PKey<openssl::pkey::Private>,
    ) -> Vec<u8> {
        let mut name = X509NameBuilder::new().expect("create certificate name");
        name.append_entry_by_nid(Nid::COMMONNAME, common_name)
            .expect("set certificate common name");
        let name = name.build();
        let serial_number =
            Asn1Integer::from_bn(&BigNum::from_u32(1).expect("create serial number"))
                .expect("encode serial number");
        let not_before = Asn1Time::days_from_now(0).expect("set start time");
        let not_after = Asn1Time::days_from_now(1).expect("set end time");
        let mut certificate = X509::builder().expect("create certificate");
        certificate.set_version(2).expect("set certificate version");
        certificate
            .set_serial_number(&serial_number)
            .expect("set certificate serial number");
        certificate
            .set_subject_name(&name)
            .expect("set certificate subject");
        certificate
            .set_issuer_name(&name)
            .expect("set certificate issuer");
        certificate
            .set_pubkey(private_key)
            .expect("set certificate public key");
        certificate
            .set_not_before(&not_before)
            .expect("set certificate start time");
        certificate
            .set_not_after(&not_after)
            .expect("set certificate end time");
        if let Some(dns_name) = dns_name {
            let extension = SubjectAlternativeName::new()
                .dns(dns_name)
                .build(&certificate.x509v3_context(None, None))
                .expect("create DNS subject alternative name");
            certificate
                .append_extension(extension)
                .expect("add DNS subject alternative name");
        }
        certificate
            .sign(private_key, MessageDigest::sha256())
            .expect("sign certificate");
        certificate.build().to_der().expect("encode certificate")
    }

    #[test]
    fn certificate_prompt_escapes_controls_in_dns_names() {
        let certificate = certificate_with_dns_name("safe.example", "wrong\u{1b}[31m.example");
        let presented = CertificateDer::from(certificate);
        let error = super::TlsError::InvalidCertificate(rustls::CertificateError::UnknownIssuer);

        let prompt = super::certificate_prompt("127.0.0.1", &error, &presented)
            .expect("format certificate prompt");

        assert!(!prompt.as_bytes().contains(&0x1b));
        assert!(prompt.contains("wrong\\u{1b}[31m.example"));
    }

    #[test]
    fn format_certificate_time_matches_the_contract_format() {
        let date = time::OffsetDateTime::parse(
            "2026-11-13T13:48:08Z",
            &time::format_description::well_known::Rfc3339,
        )
        .expect("parse certificate time");
        let result = super::format_certificate_time(date);

        assert_eq!(
            result.expect("valid certificate time"),
            "Fri, 13 Nov 2026 13:48:08 GMT"
        );
    }

    #[test]
    fn format_certificate_time_converts_offsets_to_gmt() {
        let date = time::OffsetDateTime::parse(
            "2026-11-03T15:48:08+02:00",
            &time::format_description::well_known::Rfc3339,
        )
        .expect("parse certificate time");
        let result = super::format_certificate_time(date);

        assert_eq!(
            result.expect("valid certificate time"),
            "Tue, 03 Nov 2026 13:48:08 GMT"
        );
    }

    #[test]
    fn reads_a_pkcs12_friendly_name_without_decrypting_the_archive() {
        let archive = pkcs12_with_friendly_name("Contract Client");

        assert_eq!(
            pkcs12_friendly_name(&archive).as_deref(),
            Some("Contract Client")
        );
    }

    #[test]
    fn loads_unencrypted_pem_identity() {
        let private_key = test_rsa_key();
        let certificate_der = certificate_with_private_key("client.example", None, &private_key);
        let certificate = X509::from_der(&certificate_der)
            .expect("decode test certificate")
            .to_pem()
            .expect("encode test certificate");
        let private_key = private_key
            .private_key_to_pem_pkcs8()
            .expect("encode test private key");
        let mut contents = certificate;
        contents.extend_from_slice(&private_key);
        let mut prompter = RecordingPrompter::default();

        let identity = load_pem_identity(&contents, "client.pem", &mut prompter)
            .expect("load unencrypted PEM identity");

        assert_eq!(identity.certificates.len(), 1);
        assert!(matches!(&*identity.private_key, PrivateKeyDer::Pkcs8(_)));
        assert_eq!(prompter.password_prompts, Vec::<String>::new());
        assert_client_identity_can_be_used(identity);
    }

    #[test]
    fn loads_encrypted_pkcs12_fixture_with_its_friendly_name() {
        let mut prompter = RecordingPrompter::default();

        let identity = load_pkcs12_identity(ENCRYPTED_PKCS12_FIXTURE, "fallback", &mut prompter)
            .expect("load encrypted PKCS#12 fixture");

        assert_eq!(identity.certificates.len(), 1);
        assert!(matches!(&*identity.private_key, PrivateKeyDer::Pkcs8(_)));
        assert!(
            prompter.displayed_messages.iter().any(|message| {
                message == "Client certificate `Contract Client' is encrypted.\n"
            })
        );
        assert_client_identity_can_be_used(identity);
    }

    #[test]
    fn pkcs12_identity_matches_key_when_local_key_ids_are_missing() {
        let matching_key = test_rsa_key();
        let other_key = test_rsa_key();
        let matching_certificate =
            certificate_with_private_key("matching.example", None, &matching_key);
        let other_certificate = certificate_with_private_key("other.example", None, &other_key);
        let bags = Pkcs12Bags {
            certificates: vec![
                (None, CertificateDer::from(other_certificate)),
                (None, CertificateDer::from(matching_certificate)),
            ],
            private_keys: vec![(None, private_key_der(&matching_key))],
        };

        let identity = client_identity_from_pkcs12_bags(bags)
            .expect("select the certificate matching the key");

        assert_client_identity_can_be_used(identity);
    }

    #[test]
    fn pkcs12_identity_matches_key_when_local_key_ids_are_unmatched() {
        let matching_key = test_rsa_key();
        let other_key = test_rsa_key();
        let matching_certificate =
            certificate_with_private_key("matching.example", None, &matching_key);
        let other_certificate = certificate_with_private_key("other.example", None, &other_key);
        let bags = Pkcs12Bags {
            certificates: vec![
                (Some(vec![2]), CertificateDer::from(other_certificate)),
                (Some(vec![3]), CertificateDer::from(matching_certificate)),
            ],
            private_keys: vec![(Some(vec![1]), private_key_der(&matching_key))],
        };

        let identity = client_identity_from_pkcs12_bags(bags)
            .expect("select the certificate matching the key");

        assert_client_identity_can_be_used(identity);
    }

    #[test]
    fn pkcs12_identity_does_not_trust_local_key_id_without_key_match() {
        let matching_key = test_rsa_key();
        let other_key = test_rsa_key();
        let matching_certificate =
            certificate_with_private_key("matching.example", None, &matching_key);
        let other_certificate = certificate_with_private_key("other.example", None, &other_key);
        let bags = Pkcs12Bags {
            certificates: vec![
                (Some(vec![1]), CertificateDer::from(other_certificate)),
                (Some(vec![2]), CertificateDer::from(matching_certificate)),
            ],
            private_keys: vec![(Some(vec![1]), private_key_der(&matching_key))],
        };

        let identity = client_identity_from_pkcs12_bags(bags)
            .expect("select the certificate matching the key");

        assert_client_identity_can_be_used(identity);
    }

    #[test]
    fn pkcs12_identity_rejects_mismatched_key_and_certificate() {
        let key = test_rsa_key();
        let other_key = test_rsa_key();
        let certificate = certificate_with_private_key("other.example", None, &other_key);
        let bags = Pkcs12Bags {
            certificates: vec![(None, CertificateDer::from(certificate))],
            private_keys: vec![(None, private_key_der(&key))],
        };

        let result = client_identity_from_pkcs12_bags(bags);

        assert!(matches!(result, Err(SessionError::Request(_))));
    }

    #[test]
    fn pkcs12_identity_rejects_ambiguous_key_certificate_pairs() {
        let key = test_rsa_key();
        let first_certificate = certificate_with_private_key("first.example", None, &key);
        let second_certificate = certificate_with_private_key("second.example", None, &key);
        let bags = Pkcs12Bags {
            certificates: vec![
                (None, CertificateDer::from(first_certificate)),
                (None, CertificateDer::from(second_certificate)),
            ],
            private_keys: vec![(None, private_key_der(&key))],
        };

        let result = client_identity_from_pkcs12_bags(bags);

        assert!(matches!(result, Err(SessionError::Request(_))));
    }

    #[test]
    fn pkcs12_identity_orders_certificate_chain_by_issuer() {
        let root_key = test_rsa_key();
        let intermediate_key = test_rsa_key();
        let leaf_key = test_rsa_key();
        let root = certificate_signed_by("Root", &root_key, "Root", &root_key, 1);
        let intermediate =
            certificate_signed_by("Intermediate", &intermediate_key, "Root", &root_key, 2);
        let leaf = certificate_signed_by("Client", &leaf_key, "Intermediate", &intermediate_key, 3);
        let bags = Pkcs12Bags {
            certificates: vec![
                (None, CertificateDer::from(root)),
                (None, CertificateDer::from(leaf)),
                (None, CertificateDer::from(intermediate)),
            ],
            private_keys: vec![(None, private_key_der(&leaf_key))],
        };

        let identity = client_identity_from_pkcs12_bags(bags).expect("build the certificate chain");
        let actual_subjects = identity
            .certificates
            .iter()
            .map(certificate_common_name)
            .collect::<Vec<_>>();
        let expected_subjects = vec![
            "Client".to_owned(),
            "Intermediate".to_owned(),
            "Root".to_owned(),
        ];

        assert_eq!(actual_subjects, expected_subjects);
        assert_eq!(identity.certificates.len(), expected_subjects.len());
        assert_client_identity_can_be_used(identity);
    }

    #[test]
    fn pkcs12_identity_matches_equivalent_name_encodings() {
        let root_key = test_rsa_key();
        let intermediate_key = test_rsa_key();
        let leaf_key = test_rsa_key();
        let root = certificate_signed_by_with_name_types(
            "Root",
            &root_key,
            "Root",
            &root_key,
            1,
            Some(Asn1Type::PRINTABLESTRING),
            Some(Asn1Type::PRINTABLESTRING),
        );
        let intermediate = certificate_signed_by_with_name_types(
            "Intermediate",
            &intermediate_key,
            "Root",
            &root_key,
            2,
            Some(Asn1Type::PRINTABLESTRING),
            Some(Asn1Type::PRINTABLESTRING),
        );
        let leaf = certificate_signed_by_with_name_types(
            "Client",
            &leaf_key,
            "Intermediate",
            &intermediate_key,
            3,
            Some(Asn1Type::PRINTABLESTRING),
            Some(Asn1Type::UTF8STRING),
        );
        let bags = Pkcs12Bags {
            certificates: vec![
                (None, CertificateDer::from(root)),
                (None, CertificateDer::from(leaf)),
                (None, CertificateDer::from(intermediate)),
            ],
            private_keys: vec![(None, private_key_der(&leaf_key))],
        };

        let identity = client_identity_from_pkcs12_bags(bags)
            .expect("match equivalent certificate name encodings");
        let actual_subjects = identity
            .certificates
            .iter()
            .map(certificate_common_name)
            .collect::<Vec<_>>();

        assert_eq!(actual_subjects, vec!["Client", "Intermediate", "Root"]);
    }

    #[test]
    fn x509_name_matching_supports_bmp_string_values() {
        let printable_name = parse_test_x509_name(&[
            0x30, 0x0c, 0x31, 0x0a, 0x30, 0x08, 0x06, 0x03, 0x55, 0x04, 0x03, 0x13, 0x01, b'A',
        ]);
        let bmp_name = parse_test_x509_name(&[
            0x30, 0x0d, 0x31, 0x0b, 0x30, 0x09, 0x06, 0x03, 0x55, 0x04, 0x03, 0x1e, 0x02, 0x00,
            b'A',
        ]);

        assert!(x509_names_match(&printable_name, &bmp_name).expect("compare X.509 names"));
    }

    #[test]
    fn x509_name_matching_supports_universal_string_values() {
        let printable_name = parse_test_x509_name(&[
            0x30, 0x0c, 0x31, 0x0a, 0x30, 0x08, 0x06, 0x03, 0x55, 0x04, 0x03, 0x13, 0x01, b'A',
        ]);
        let universal_name = parse_test_x509_name(&[
            0x30, 0x0f, 0x31, 0x0d, 0x30, 0x0b, 0x06, 0x03, 0x55, 0x04, 0x03, 0x1c, 0x04, 0x00,
            0x00, 0x00, b'A',
        ]);

        assert!(x509_names_match(&printable_name, &universal_name).expect("compare X.509 names"));
    }

    #[test]
    fn pkcs12_identity_omits_unrelated_certificates() {
        let key = test_rsa_key();
        let other_key = test_rsa_key();
        let certificate = certificate_with_private_key("client.example", None, &key);
        let unrelated = certificate_with_private_key("other.example", None, &other_key);
        let bags = Pkcs12Bags {
            certificates: vec![
                (None, CertificateDer::from(unrelated)),
                (None, CertificateDer::from(certificate.clone())),
            ],
            private_keys: vec![(None, private_key_der(&key))],
        };

        let identity = client_identity_from_pkcs12_bags(bags)
            .expect("select the matching self-signed certificate");

        assert_eq!(identity.certificates.len(), 1);
        assert_eq!(
            identity.certificates.first().map(certificate_common_name),
            Some("client.example".to_owned())
        );
        assert_client_identity_can_be_used(identity);
    }

    #[test]
    fn pkcs12_identity_rejects_ambiguous_issuer() {
        let leaf_key = test_rsa_key();
        let first_issuer_key = test_rsa_key();
        let second_issuer_key = test_rsa_key();
        let leaf = certificate_signed_by("Client", &leaf_key, "Intermediate", &first_issuer_key, 1);
        let first_issuer = certificate_signed_by(
            "Intermediate",
            &first_issuer_key,
            "Root A",
            &first_issuer_key,
            2,
        );
        let second_issuer = certificate_signed_by(
            "Intermediate",
            &second_issuer_key,
            "Root B",
            &second_issuer_key,
            3,
        );
        let bags = Pkcs12Bags {
            certificates: vec![
                (None, CertificateDer::from(leaf)),
                (None, CertificateDer::from(first_issuer)),
                (None, CertificateDer::from(second_issuer)),
            ],
            private_keys: vec![(None, private_key_der(&leaf_key))],
        };

        let result = client_identity_from_pkcs12_bags(bags);

        assert!(matches!(result, Err(SessionError::Request(_))));
    }

    #[test]
    fn decrypts_legacy_pem_key_with_selected_provider() {
        let pem =
            pem::parse(LEGACY_AES_256_CBC_KEY_FIXTURE).expect("parse encrypted legacy private key");
        let pem_block = super::SecretPemBlock::from(pem);
        let encryption =
            parse_legacy_pem_encryption(&pem_block).expect("parse legacy key encryption headers");

        let private_key = decrypt_traditional_pem_key(&pem_block, &encryption, b"secret")
            .map_err(|_| "invalid legacy private key")
            .expect("decrypt legacy key with AWS-LC");

        assert!(matches!(&*private_key, PrivateKeyDer::Pkcs1(_)));
    }

    #[test]
    fn loads_traditional_encrypted_pem_aes256() {
        let contents = legacy_pem_with_certificate(
            LEGACY_RSA_CERTIFICATE_FIXTURE,
            LEGACY_AES_256_CBC_KEY_FIXTURE,
        );
        let mut prompter = RecordingPrompter::default();

        let identity = load_pem_identity(&contents, "legacy-aes256.pem", &mut prompter)
            .expect("load traditional AES-256 encrypted PEM");

        assert!(matches!(&*identity.private_key, PrivateKeyDer::Pkcs1(_)));
        assert_client_identity_can_be_used(identity);
    }

    #[test]
    fn loads_traditional_encrypted_pem_ec_sec1() {
        let contents =
            legacy_pem_with_certificate(LEGACY_EC_CERTIFICATE_FIXTURE, LEGACY_EC_SEC1_KEY_FIXTURE);
        let mut prompter = RecordingPrompter::default();

        let identity = load_pem_identity(&contents, "legacy-ec.pem", &mut prompter)
            .expect("load traditional encrypted EC SEC1 PEM");

        assert!(matches!(&*identity.private_key, PrivateKeyDer::Sec1(_)));
        assert_client_identity_can_be_used(identity);
    }

    #[test]
    fn loads_traditional_encrypted_pem_for_supported_ciphers() {
        let fixtures = [
            LEGACY_AES_128_CBC_KEY_FIXTURE,
            LEGACY_AES_192_CBC_KEY_FIXTURE,
            LEGACY_DES_CBC_KEY_FIXTURE,
            LEGACY_DES_EDE_CBC_KEY_FIXTURE,
            LEGACY_DES_EDE3_CBC_KEY_FIXTURE,
        ];

        for key_fixture in fixtures {
            let contents = legacy_pem_with_certificate(LEGACY_RSA_CERTIFICATE_FIXTURE, key_fixture);
            let mut prompter = RecordingPrompter::default();
            let identity = load_pem_identity(&contents, "legacy-cipher.pem", &mut prompter)
                .expect("load supported traditional encrypted PEM cipher");
            assert_client_identity_can_be_used(identity);
        }
    }

    #[test]
    fn retries_traditional_pem_password_once() {
        let contents = legacy_pem_with_certificate(
            LEGACY_RSA_CERTIFICATE_FIXTURE,
            LEGACY_AES_256_CBC_KEY_FIXTURE,
        );
        let mut prompter = RecordingPrompter {
            passwords: VecDeque::from(["bad".to_owned(), "secret".to_owned()]),
            ..RecordingPrompter::default()
        };

        let identity = load_pem_identity(&contents, "legacy-aes256.pem", &mut prompter)
            .expect("load traditional PEM after password retry");

        assert_eq!(prompter.password_prompts.len(), 2);
        assert_client_identity_can_be_used(identity);
    }

    #[test]
    fn aborts_traditional_pem_prompt() {
        let contents = legacy_pem_with_certificate(
            LEGACY_RSA_CERTIFICATE_FIXTURE,
            LEGACY_AES_256_CBC_KEY_FIXTURE,
        );
        let mut prompter = RecordingPrompter {
            password_prompt_aborted: true,
            ..RecordingPrompter::default()
        };

        let result = load_pem_identity(&contents, "legacy-aes256.pem", &mut prompter);

        assert!(matches!(
            result,
            Err(SessionError::Request(message))
                if message == "Client certificate password prompt aborted"
        ));
        assert_eq!(prompter.password_prompts.len(), 1);
    }

    #[test]
    fn rejects_traditional_pem_after_two_wrong_passwords() {
        let contents = legacy_pem_with_certificate(
            LEGACY_RSA_CERTIFICATE_FIXTURE,
            LEGACY_AES_256_CBC_KEY_FIXTURE,
        );
        let mut prompter = RecordingPrompter {
            passwords: VecDeque::from(["bad".to_owned(), "wrong".to_owned()]),
            ..RecordingPrompter::default()
        };

        let result = load_pem_identity(&contents, "legacy-aes256.pem", &mut prompter);

        assert!(matches!(
            result,
            Err(SessionError::Request(message))
                if message == "Could not decrypt client certificate"
        ));
        assert_eq!(prompter.password_prompts.len(), 2);
    }

    #[test]
    fn rejects_malformed_traditional_pem_dek_info() {
        let malformed_key = String::from_utf8_lossy(LEGACY_AES_256_CBC_KEY_FIXTURE)
            .lines()
            .map(|line| {
                if line.starts_with("DEK-Info:") {
                    "DEK-Info: AES-256-CBC,01"
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let contents =
            legacy_pem_with_certificate(LEGACY_RSA_CERTIFICATE_FIXTURE, malformed_key.as_bytes());
        let mut prompter = RecordingPrompter::default();

        let result = load_pem_identity(&contents, "legacy-invalid.pem", &mut prompter);

        assert!(matches!(
            result,
            Err(SessionError::Request(message)) if message.contains("invalid DEK-Info")
        ));
        assert_eq!(prompter.password_prompts.len(), 0);
    }

    #[test]
    fn reports_unsupported_traditional_pem_cipher_without_prompting() {
        let certificate = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/contract/fixtures/tls/client-legacy-encrypted-unsupported.pem");
        let options = TlsOptions {
            client_certificate: Some(certificate),
            client_certificate_uri: None,
        };
        let mut prompter = RecordingPrompter::default();

        let identity = load_client_identity(&options, &mut prompter)
            .expect("report unsupported legacy PEM cipher");

        assert!(identity.is_none());
        let messages = prompter.displayed_messages.join("");
        assert!(messages.contains("Unsupported encrypted PEM cipher `UNKNOWN-CBC'"));
        assert!(messages.contains("openssl pkcs8"));
        assert_eq!(prompter.password_prompts.len(), 0);
    }

    #[test]
    fn aborts_encrypted_pkcs12_prompt() {
        let mut prompter = RecordingPrompter {
            password_prompt_aborted: true,
            ..RecordingPrompter::default()
        };

        let result = load_pkcs12_identity(ENCRYPTED_PKCS12_FIXTURE, "fallback", &mut prompter);

        assert!(matches!(
            result,
            Err(SessionError::Request(message))
                if message == "Client certificate password prompt aborted"
        ));
        assert_eq!(prompter.password_prompts.len(), 1);
    }

    #[test]
    fn retries_an_encrypted_pkcs12_password_once() {
        let mut prompter = RecordingPrompter {
            passwords: VecDeque::from(["bad".to_owned(), "secret".to_owned()]),
            ..RecordingPrompter::default()
        };

        let identity = load_pkcs12_identity(ENCRYPTED_PKCS12_FIXTURE, "fallback", &mut prompter)
            .expect("load encrypted PKCS#12 fixture after retry");

        assert_eq!(prompter.password_prompts.len(), 2);
        assert_eq!(
            prompter
                .displayed_messages
                .iter()
                .filter(|message| message.as_str() == "Password incorrect, try again.\n")
                .count(),
            1
        );
        assert_client_identity_can_be_used(identity);
    }

    #[test]
    fn rejects_an_encrypted_pkcs12_fixture_after_two_wrong_passwords() {
        let mut prompter = RecordingPrompter {
            passwords: VecDeque::from(["bad".to_owned(), "wrong".to_owned()]),
            ..RecordingPrompter::default()
        };

        let result = load_pkcs12_identity(ENCRYPTED_PKCS12_FIXTURE, "fallback", &mut prompter);

        assert!(matches!(
            result,
            Err(SessionError::Request(message))
                if message == "Could not decrypt client certificate"
        ));
        assert_eq!(prompter.password_prompts.len(), 2);
    }

    #[test]
    fn retries_encrypted_pkcs8_password_once() {
        let mut contents = ENCRYPTED_PEM_FIXTURE.to_vec();
        contents.extend_from_slice(WRONG_IDENTITY_CERTIFICATE_FIXTURE);
        let mut prompter = RecordingPrompter {
            passwords: VecDeque::from(["bad".to_owned(), "secret".to_owned()]),
            ..RecordingPrompter::default()
        };

        let identity = load_pem_identity(&contents, "encrypted.pem", &mut prompter)
            .expect("load encrypted PKCS#8 after password retry");

        assert_eq!(prompter.password_prompts.len(), 2);
        assert_eq!(
            prompter
                .displayed_messages
                .iter()
                .filter(|message| message.as_str() == "Password incorrect, try again.\n")
                .count(),
            1
        );
        assert_client_identity_can_be_used(identity);
    }

    #[test]
    fn aborts_encrypted_pkcs8_prompt() {
        let mut prompter = RecordingPrompter {
            password_prompt_aborted: true,
            ..RecordingPrompter::default()
        };

        let result = load_pem_identity(ENCRYPTED_PEM_FIXTURE, "encrypted.pem", &mut prompter);

        assert!(matches!(
            result,
            Err(SessionError::Request(message))
                if message == "Client certificate password prompt aborted"
        ));
        assert_eq!(prompter.password_prompts.len(), 1);
    }

    #[test]
    fn loads_encrypted_pem_fixture_and_preserves_its_certificate_chain() {
        let mut pem = ENCRYPTED_PEM_FIXTURE.to_vec();
        pem.extend_from_slice(WRONG_IDENTITY_CERTIFICATE_FIXTURE);
        let mut prompter = RecordingPrompter::default();

        let identity = load_pem_identity(&pem, "file:///client-encrypted.pem", &mut prompter)
            .expect("load encrypted PEM fixture");

        assert_eq!(identity.certificates.len(), 2);
        assert!(matches!(&*identity.private_key, PrivateKeyDer::Pkcs8(_)));
        assert!(prompter.displayed_messages.iter().any(|message| {
            message == "Client certificate `file:///client-encrypted.pem' is encrypted.\n"
        }));
        assert_client_identity_can_be_used(identity);
    }

    #[test]
    fn encrypted_pkcs12_prompt_escapes_friendly_name_controls() {
        let friendly_name = "Client\u{1b}[2J\u{202e}";
        let archive = encrypted_pkcs12_with_friendly_name(friendly_name, "secret");
        assert_eq!(
            pkcs12_friendly_name(&archive).as_deref(),
            Some(friendly_name)
        );
        let mut prompter = RecordingPrompter::default();

        assert!(load_pkcs12_identity(&archive, "fallback", &mut prompter).is_ok());

        let prompt = prompter.displayed_messages.join("");
        assert!(!prompt.as_bytes().contains(&0x1b));
        assert!(!prompt.contains('\u{202e}'));
        assert!(prompt.contains("Client\\u{1b}[2J\\u{202e}"));
    }

    #[test]
    fn rejects_an_indefinite_length_pkcs12_element() {
        assert_eq!(pkcs12_friendly_name(&[0x30, 0x80]), None);
    }

    #[derive(Default)]
    struct RecordingPrompter {
        displayed_messages: Vec<String>,
        password_prompts: Vec<String>,
        passwords: VecDeque<String>,
        password_prompt_aborted: bool,
    }

    impl CredentialPrompter for RecordingPrompter {
        fn prompt_username(&mut self, _prompt: &str) -> Result<Option<String>, TerminalError> {
            Ok(None)
        }

        fn prompt_password(&mut self, prompt: &str) -> Result<Option<String>, TerminalError> {
            self.password_prompts.push(prompt.to_owned());
            if self.password_prompt_aborted {
                return Ok(None);
            }
            Ok(Some(
                self.passwords
                    .pop_front()
                    .unwrap_or_else(|| "secret".to_owned()),
            ))
        }

        fn confirm_certificate(&mut self, _prompt: &str) -> Result<bool, TerminalError> {
            Ok(false)
        }

        fn display_message(&mut self, message: &str) -> Result<(), TerminalError> {
            self.displayed_messages.push(message.to_owned());
            Ok(())
        }
    }

    fn legacy_pem_with_certificate(certificate: &[u8], key: &[u8]) -> Vec<u8> {
        let mut contents = Vec::new();
        contents.extend_from_slice(certificate);
        contents.extend_from_slice(key);
        contents
    }

    fn certificate_common_name(certificate: &CertificateDer<'_>) -> String {
        let (_, parsed) = x509_parser::parse_x509_certificate(certificate.as_ref())
            .expect("parse test certificate");
        parsed
            .subject()
            .iter_common_name()
            .next()
            .expect("certificate common name")
            .as_str()
            .expect("common name is UTF-8")
            .to_owned()
    }

    fn test_rsa_key() -> PKey<openssl::pkey::Private> {
        PKey::from_rsa(Rsa::generate(2048).expect("generate RSA key")).expect("create private key")
    }

    fn private_key_der(
        private_key: &PKey<openssl::pkey::Private>,
    ) -> Zeroizing<PrivateKeyDer<'static>> {
        Zeroizing::new(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            private_key
                .private_key_to_pkcs8()
                .expect("encode test private key"),
        )))
    }

    fn parse_test_x509_name(der: &[u8]) -> X509Name<'_> {
        let (remaining, name) = X509Name::from_der(der).expect("parse test certificate name");
        assert_eq!(remaining, &[]);
        name
    }

    fn certificate_signed_by(
        subject_common_name: &str,
        subject_key: &PKey<openssl::pkey::Private>,
        issuer_common_name: &str,
        issuer_key: &PKey<openssl::pkey::Private>,
        serial: u32,
    ) -> Vec<u8> {
        certificate_signed_by_with_name_types(
            subject_common_name,
            subject_key,
            issuer_common_name,
            issuer_key,
            serial,
            None,
            None,
        )
    }

    fn certificate_signed_by_with_name_types(
        subject_common_name: &str,
        subject_key: &PKey<openssl::pkey::Private>,
        issuer_common_name: &str,
        issuer_key: &PKey<openssl::pkey::Private>,
        serial: u32,
        subject_name_type: Option<Asn1Type>,
        issuer_name_type: Option<Asn1Type>,
    ) -> Vec<u8> {
        let mut subject_name = X509NameBuilder::new().expect("create subject name");
        if let Some(name_type) = subject_name_type {
            subject_name
                .append_entry_by_nid_with_type(Nid::COMMONNAME, subject_common_name, name_type)
                .expect("set subject name");
        } else {
            subject_name
                .append_entry_by_nid(Nid::COMMONNAME, subject_common_name)
                .expect("set subject name");
        }
        let subject_name = subject_name.build();
        let mut issuer_name = X509NameBuilder::new().expect("create issuer name");
        if let Some(name_type) = issuer_name_type {
            issuer_name
                .append_entry_by_nid_with_type(Nid::COMMONNAME, issuer_common_name, name_type)
                .expect("set issuer name");
        } else {
            issuer_name
                .append_entry_by_nid(Nid::COMMONNAME, issuer_common_name)
                .expect("set issuer name");
        }
        let issuer_name = issuer_name.build();
        let serial_number =
            Asn1Integer::from_bn(&BigNum::from_u32(serial).expect("create serial number"))
                .expect("encode serial number");
        let not_before = Asn1Time::days_from_now(0).expect("set certificate start time");
        let not_after = Asn1Time::days_from_now(1).expect("set certificate end time");
        let mut certificate = X509::builder().expect("create certificate");
        certificate.set_version(2).expect("set certificate version");
        certificate
            .set_serial_number(&serial_number)
            .expect("set certificate serial number");
        certificate
            .set_subject_name(&subject_name)
            .expect("set certificate subject");
        certificate
            .set_issuer_name(&issuer_name)
            .expect("set certificate issuer");
        certificate
            .set_pubkey(subject_key)
            .expect("set certificate public key");
        certificate
            .set_not_before(&not_before)
            .expect("set certificate start time");
        certificate
            .set_not_after(&not_after)
            .expect("set certificate end time");
        certificate
            .sign(issuer_key, MessageDigest::sha256())
            .expect("sign certificate");
        certificate.build().to_der().expect("encode certificate")
    }

    fn assert_client_identity_can_be_used(identity: super::ClientIdentity) {
        let provider = Arc::new(rustls_crypto_provider());
        let _config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("select TLS protocol versions")
            .with_root_certificates(rustls::RootCertStore::empty())
            .with_client_auth_cert(identity.certificates, identity.private_key.clone_key())
            .expect("client certificate matches its private key");
    }

    fn encrypted_pkcs12_with_friendly_name(name: &str, password: &str) -> Vec<u8> {
        let private_key = PKey::from_rsa(Rsa::generate(2048).expect("generate RSA key"))
            .expect("create private key");
        let certificate_der = certificate_with_private_key("safe.example", None, &private_key);
        let certificate = X509::from_der(&certificate_der).expect("decode certificate");
        let mut builder = Pkcs12::builder();
        builder.name(name).pkey(&private_key).cert(&certificate);
        builder
            .build2(password)
            .expect("build encrypted PKCS#12 archive")
            .to_der()
            .expect("encode encrypted PKCS#12 archive")
    }

    fn pkcs12_with_friendly_name(name: &str) -> Vec<u8> {
        let encoded_name = name
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<_>>();
        let attribute = encode_der(
            0x30,
            &combine_der_elements(vec![
                encode_der(0x06, super::PKCS9_FRIENDLY_NAME_OID),
                encode_der(0x31, &encode_der(0x1e, &encoded_name)),
            ]),
        );
        let bag = encode_der(
            0x30,
            &combine_der_elements(vec![
                encode_der(0x06, &[0x2a]),
                encode_der(0xa0, &[]),
                encode_der(0x31, &attribute),
            ]),
        );
        let safe_contents = encode_der(0x30, &bag);
        let safe_info = encode_der(
            0x30,
            &combine_der_elements(vec![
                encode_der(0x06, super::PKCS7_DATA_OID),
                encode_der(0xa0, &encode_der(0x04, &safe_contents)),
            ]),
        );
        let authenticated_safe = encode_der(0x30, &safe_info);
        let content_info = encode_der(
            0x30,
            &combine_der_elements(vec![
                encode_der(0x06, super::PKCS7_DATA_OID),
                encode_der(0xa0, &encode_der(0x04, &authenticated_safe)),
            ]),
        );
        encode_der(
            0x30,
            &combine_der_elements(vec![encode_der(0x02, &[3]), content_info]),
        )
    }

    fn encode_der(tag: u8, value: &[u8]) -> Vec<u8> {
        let length = u8::try_from(value.len()).expect("test DER value fits short length");
        let mut encoded = vec![tag, length];
        encoded.extend_from_slice(value);
        encoded
    }

    fn combine_der_elements(elements: Vec<Vec<u8>>) -> Vec<u8> {
        let mut combined = Vec::new();
        for element in elements {
            combined.extend_from_slice(&element);
        }
        combined
    }
}
