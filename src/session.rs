use std::{
    env,
    error::Error,
    fmt::{self, Display, Formatter, Write as FmtWrite},
    fs,
    io::Read,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender, SyncSender},
    },
    thread,
};

use openssl::{
    pkcs12::Pkcs12,
    pkey::{PKey, Private},
    x509::{X509, X509Ref},
};
use reqwest::{
    Method, Url,
    blocking::{Client, Response},
    header::{HeaderName, HeaderValue},
};
use rustls::{
    ClientConfig, DigitallySignedStruct, Error as TlsError, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
};
use rustls_platform_verifier::Verifier;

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

#[derive(Clone, Debug, Default)]
struct Credentials {
    username: String,
    password: String,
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
            if username.len() >= 256 {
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
            if password.len() >= 256 {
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
    let provider = Arc::new(rustls::crypto::ring::default_provider());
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
            .with_client_auth_cert(identity.certificates, identity.private_key)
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

fn install_crypto_provider() -> Result<(), SessionError> {
    if rustls::crypto::CryptoProvider::get_default().is_some() {
        return Ok(());
    }
    match rustls::crypto::ring::default_provider().install_default() {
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
    private_key: PrivateKeyDer<'static>,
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
    let identity = if contents.starts_with(b"-----BEGIN") {
        load_pem_identity(&contents, &certificate_label, prompter)
    } else {
        load_pkcs12_identity(&contents, &certificate_label, prompter)
    };
    match identity {
        Ok(identity) => {
            prompter.display_message("Using client certificate.\n")?;
            Ok(Some(identity))
        }
        Err(SessionError::Terminal(error)) => Err(SessionError::Terminal(error)),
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
    let archive =
        Pkcs12::from_der(contents).map_err(|error| SessionError::Request(error.to_string()))?;
    let parsed = if let Ok(parsed) = archive.parse2("") {
        parsed
    } else {
        let label = pkcs12_friendly_name(contents).unwrap_or_else(|| fallback_label.to_owned());
        let label = output::escape_terminal_controls(&label);
        prompter.display_message(&format!("Client certificate `{label}' is encrypted.\n"))?;
        let mut parsed = None;
        for _attempt in 0..2 {
            let Some(password) = prompter.prompt_password("Decryption password: ")? else {
                return Err(SessionError::Request(
                    "Client certificate password prompt aborted".to_owned(),
                ));
            };
            match archive.parse2(&password) {
                Ok(result) => {
                    parsed = Some(result);
                    break;
                }
                Err(_) => prompter.display_message("Password incorrect, try again.\n")?,
            }
        }
        parsed.ok_or_else(|| {
            SessionError::Request("Could not decrypt client certificate".to_owned())
        })?
    };
    let certificate = parsed
        .cert
        .ok_or_else(|| SessionError::Request("Client certificate has no identity".to_owned()))?;
    let private_key = parsed
        .pkey
        .ok_or_else(|| SessionError::Request("Client certificate has no private key".to_owned()))?;
    let mut certificates = vec![certificate_der(&certificate)?];
    if let Some(chain) = parsed.ca {
        certificates.extend(
            chain
                .iter()
                .map(|certificate| certificate_der(certificate))
                .collect::<Result<Vec<_>, _>>()?,
        );
    }
    Ok(ClientIdentity {
        certificates,
        private_key: private_key_der(&private_key)?,
    })
}

fn load_pem_identity(
    contents: &[u8],
    certificate_label: &str,
    prompter: &mut impl CredentialPrompter,
) -> Result<ClientIdentity, SessionError> {
    let certificates = X509::stack_from_pem(contents)
        .map_err(|error| SessionError::Request(error.to_string()))?
        .iter()
        .map(|certificate| certificate_der(certificate))
        .collect::<Result<Vec<_>, _>>()?;
    if certificates.is_empty() {
        return Err(SessionError::Request(
            "Client certificate has no identity".to_owned(),
        ));
    }
    let encrypted = [
        b"ENCRYPTED PRIVATE KEY".as_slice(),
        b"Proc-Type: 4,ENCRYPTED",
    ]
    .iter()
    .any(|marker| {
        contents
            .windows(marker.len())
            .any(|window| window == *marker)
    });
    let private_key = if encrypted {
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
            match PKey::<Private>::private_key_from_pem_passphrase(contents, password.as_bytes()) {
                Ok(key) => {
                    private_key = Some(key);
                    break;
                }
                Err(_) => prompter.display_message("Password incorrect, try again.\n")?,
            }
        }
        private_key.ok_or_else(|| {
            SessionError::Request("Could not decrypt client certificate".to_owned())
        })?
    } else {
        PKey::<Private>::private_key_from_pem(contents)
            .map_err(|error| SessionError::Request(error.to_string()))?
    };
    Ok(ClientIdentity {
        certificates,
        private_key: private_key_der(&private_key)?,
    })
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

fn certificate_der(certificate: &X509Ref) -> Result<CertificateDer<'static>, SessionError> {
    certificate
        .to_der()
        .map(CertificateDer::from)
        .map_err(|error| SessionError::Request(error.to_string()))
}

fn private_key_der(private_key: &PKey<Private>) -> Result<PrivateKeyDer<'static>, SessionError> {
    private_key
        .private_key_to_pkcs8()
        .map(PrivatePkcs8KeyDer::from)
        .map(PrivateKeyDer::Pkcs8)
        .map_err(|error| SessionError::Request(error.to_string()))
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
        builder = builder.basic_auth(credentials.username, Some(credentials.password));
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
    let contents = fs::read_to_string(std::path::PathBuf::from(home).join(".netrc")).ok()?;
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
                "login" => username = tokens.next().map(str::to_owned),
                "password" => password = tokens.next().map(str::to_owned),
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
    let certificate = X509::from_der(presented.as_ref())
        .map_err(|error| SessionError::Request(error.to_string()))?;
    let identity = certificate_identity(&certificate)?;
    let display_identity = identity.as_deref().map(output::escape_terminal_controls);
    let mut prompt = match display_identity.as_deref() {
        Some(identity) => {
            format!("WARNING: Untrusted server certificate presented for `{identity}':\n")
        }
        None => "WARNING: Untrusted server certificate presented:\n\n".to_owned(),
    };
    let digest = certificate
        .digest(openssl::hash::MessageDigest::sha256())
        .map_err(|error| SessionError::Request(error.to_string()))?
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
    let subject = certificate_common_name(certificate.subject_name())?;
    writeln!(
        prompt,
        "Issued to: {}",
        output::escape_terminal_controls(&subject)
    )
    .map_err(|error| SessionError::Request(error.to_string()))?;
    let issuer = certificate_common_name(certificate.issuer_name())?;
    writeln!(
        prompt,
        "Issued by: {}",
        output::escape_terminal_controls(&issuer)
    )
    .map_err(|error| SessionError::Request(error.to_string()))?;
    let not_before = format_certificate_time(&certificate.not_before().to_string())?;
    let not_after = format_certificate_time(&certificate.not_after().to_string())?;
    writeln!(
        prompt,
        "Certificate is valid from {not_before} to {not_after}"
    )
    .map_err(|error| SessionError::Request(error.to_string()))?;
    prompt.push_str("Do you wish to accept the certificate? (y/n) ");
    Ok(prompt)
}

fn certificate_identity(certificate: &X509) -> Result<Option<String>, SessionError> {
    let identity = certificate.subject_alt_names().and_then(|names| {
        names
            .iter()
            .find_map(|name| name.dnsname().map(str::to_owned))
    });
    if let Some(identity) = identity {
        return Ok(Some(identity));
    }
    let common_name = certificate_common_name(certificate.subject_name())?;
    Ok((!common_name.is_empty()).then_some(common_name))
}

fn certificate_common_name(name: &openssl::x509::X509NameRef) -> Result<String, SessionError> {
    let Some(entry) = name.entries_by_nid(openssl::nid::Nid::COMMONNAME).next() else {
        return Ok(String::new());
    };
    entry
        .data()
        .to_string()
        .map_err(|error| SessionError::Request(error.to_string()))
}

fn format_certificate_time(value: &str) -> Result<String, SessionError> {
    let input_format = time::format_description::parse_borrowed::<3>(
        "[month repr:short] [day padding:space] [hour]:[minute]:[second] [year] GMT",
    )
    .map_err(|error| SessionError::Request(error.to_string()))?;
    let output_format = time::format_description::parse_borrowed::<3>(
        "[weekday repr:short], [day padding:zero] [month repr:short] [year] [hour]:[minute]:[second] GMT",
    )
    .map_err(|error| SessionError::Request(error.to_string()))?;
    let datetime = time::PrimitiveDateTime::parse(value, &input_format)
        .map_err(|error| SessionError::Request(error.to_string()))?;
    datetime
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
        DavSession, Pkcs12, SessionError, can_prompt_for_certificate, install_crypto_provider,
        is_wrong_version_error, load_pkcs12_identity, pkcs12_friendly_name, read_bounded_body,
        request_url, session_redirect_policy,
    };
    use crate::{
        dav::locks::{Lock, LockDepth, LockScope, LockTimeout},
        terminal::{CredentialPrompter, Terminal, TerminalError},
    };
    use openssl::{
        asn1::{Asn1Integer, Asn1Time},
        bn::BigNum,
        hash::MessageDigest,
        nid::Nid,
        pkey::PKey,
        rsa::Rsa,
        x509::{X509, X509NameBuilder, extension::SubjectAlternativeName},
    };
    use reqwest::{Method, Url, blocking::Client};
    use rustls::pki_types::CertificateDer;
    use std::{
        io::{Cursor, Read, Write},
        net::{TcpListener, TcpStream},
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };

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
        let result = super::format_certificate_time("Nov 13 13:48:08 2026 GMT");

        assert_eq!(
            result.expect("valid certificate time"),
            "Fri, 13 Nov 2026 13:48:08 GMT"
        );
    }

    #[test]
    fn format_certificate_time_accepts_space_padded_day() {
        let result = super::format_certificate_time("Nov  3 13:48:08 2026 GMT");

        assert_eq!(
            result.expect("valid OpenSSL certificate time"),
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
    }

    impl CredentialPrompter for RecordingPrompter {
        fn prompt_username(&mut self, _prompt: &str) -> Result<Option<String>, TerminalError> {
            Ok(None)
        }

        fn prompt_password(&mut self, _prompt: &str) -> Result<Option<String>, TerminalError> {
            Ok(Some("secret".to_owned()))
        }

        fn confirm_certificate(&mut self, _prompt: &str) -> Result<bool, TerminalError> {
            Ok(false)
        }

        fn display_message(&mut self, message: &str) -> Result<(), TerminalError> {
            self.displayed_messages.push(message.to_owned());
            Ok(())
        }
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
