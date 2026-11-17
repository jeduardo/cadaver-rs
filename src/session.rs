use std::{
    env,
    error::Error,
    fmt::{self, Display, Formatter},
    fs,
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
    terminal::{CredentialPrompter, TerminalError},
};

const AUTHENTICATION_RETRIES: usize = 2;
const DEFAULT_PROXY_PORT: &str = "8080";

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
    CertificateRejected,
    Terminal(TerminalError),
}

impl Display for SessionError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl(message) => formatter.write_str(message),
            Self::InvalidProxy(message) => formatter.write_str(message),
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
            Self::Request(message) => formatter.write_str(message),
            Self::HttpStatus { status, reason, .. } => {
                write!(formatter, "Could not open collection:\n{status} {reason}")
            }
            Self::NotWebDav {
                status,
                reason,
                path,
            } => write!(
                formatter,
                "Could not access {path} (not WebDAV-enabled?):\n{status} {reason}"
            ),
            Self::AuthenticationRejected { path } => write!(
                formatter,
                "Could not access {path} (not WebDAV-enabled?):\n\
                 Could not authenticate to server: rejected Basic challenge"
            ),
            Self::CertificateRejected => formatter.write_str("Server certificate rejected"),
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
                let message = certificate_prompt(&self.host, &error);
                self.sender
                    .send(SessionEvent::Certificate(CertificatePrompt {
                        message,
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

#[derive(Debug)]
pub struct DavSession {
    client: Client,
    base_url: Url,
    host: String,
    port: String,
    current_path: String,
    dav_enabled: bool,
    event_sender: Sender<SessionEvent>,
    event_receiver: Receiver<SessionEvent>,
    connection_status_pending: bool,
    proxy: Option<ProxyAddress>,
    credentials: Option<Credentials>,
}

impl DavSession {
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
        let credentials = netrc_credentials(&host);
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
            dav_enabled: false,
            event_sender,
            event_receiver,
            connection_status_pending: !options.quiet.is_on(),
            proxy,
            credentials,
        };

        if !options.quiet.is_on() && session.host.parse::<std::net::IpAddr>().is_err() {
            prompter.display_message("Looking up hostname... ")?;
        }
        if !options.quiet.is_on() {
            prompter.display_message("Connecting to server... ")?;
        }
        let response = session.request("OPTIONS", "", Vec::new(), prompter)?;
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
        .as_bytes()
        .to_vec();
        let probe = session.request_with_headers(
            "PROPFIND",
            "",
            vec![("Depth".to_owned(), "0".to_owned())],
            body,
            prompter,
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
            prompter.display_message(&format!(
                "Ignored error: {} not WebDAV-enabled:\n{} {}\n",
                session.current_path, probe.status, reason
            ))?;
        }
        Ok(session)
    }

    pub fn request(
        &mut self,
        method: &str,
        path: &str,
        body: Vec<u8>,
        prompter: &mut impl CredentialPrompter,
    ) -> Result<DavResponse, SessionError> {
        self.request_with_headers(method, path, Vec::new(), body, prompter)
    }

    pub fn request_with_headers(
        &mut self,
        method: &str,
        path: &str,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        prompter: &mut impl CredentialPrompter,
    ) -> Result<DavResponse, SessionError> {
        let request_url = self
            .base_url
            .join(path)
            .map_err(|error| SessionError::InvalidUrl(error.to_string()))?;
        let method = Method::from_bytes(method.as_bytes())
            .map_err(|error| SessionError::Request(error.to_string()))?;
        let mut credentials = self.credentials.clone();
        let mut attempts = 0_usize;

        loop {
            let response = self.perform_request(
                method.clone(),
                request_url.clone(),
                headers.clone(),
                body.clone(),
                credentials.clone(),
                prompter,
            )?;
            if response.status != 401 {
                self.credentials = credentials;
                return Ok(response);
            }
            if attempts >= AUTHENTICATION_RETRIES {
                self.credentials = None;
                return Err(SessionError::AuthenticationRejected {
                    path: self.current_path.clone(),
                });
            }
            prompter.display_message(&format!(
                "Authentication required for WebDAV on server `{}':\n",
                self.host
            ))?;
            let Some(username) = prompter.prompt_username("Username: ")? else {
                prompter.display_message("\nAuthentication aborted!\n")?;
                return Err(SessionError::AuthenticationRejected {
                    path: self.current_path.clone(),
                });
            };
            if username.len() > 256 {
                prompter.display_message("\nUsername too long (>256)\n")?;
                return Err(SessionError::AuthenticationRejected {
                    path: self.current_path.clone(),
                });
            }
            let Some(password) = prompter.prompt_password("Password: ")? else {
                prompter.display_message("Authentication aborted!\n")?;
                return Err(SessionError::AuthenticationRejected {
                    path: self.current_path.clone(),
                });
            };
            if password.len() > 256 {
                prompter.display_message("\nPassword too long (>256)\n")?;
                return Err(SessionError::AuthenticationRejected {
                    path: self.current_path.clone(),
                });
            }
            credentials = Some(Credentials { username, password });
            attempts = attempts
                .checked_add(1)
                .ok_or_else(|| SessionError::Request("authentication retry overflow".to_owned()))?;
        }
    }

    #[must_use]
    pub fn prompt(&self) -> String {
        if self.dav_enabled {
            format!("dav:{}> ", self.current_path)
        } else {
            format!("dav:{}? ", self.current_path)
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

    pub fn logout(&mut self) {
        self.credentials = None;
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
        let host = self.host.clone();
        let port = self.port.clone();
        let proxy = self.proxy.clone();
        thread::Builder::new()
            .name("cadaver-http".to_owned())
            .spawn(move || {
                let result = send_request(
                    client,
                    method,
                    url,
                    headers,
                    body,
                    credentials,
                    &host,
                    &port,
                    proxy,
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
                        prompt_error = Some(SessionError::CertificateRejected);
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
    let mut builder = Client::builder().tls_backend_preconfigured(tls);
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
    let contents = fs::read(&path).map_err(|error| {
        SessionError::Request(format!("Could not read client certificate: {}", error))
    })?;
    let identity = if contents.starts_with(b"-----BEGIN") {
        load_pem_identity(&contents, prompter)?
    } else {
        load_pkcs12_identity(&contents, prompter)?
    };
    Ok(Some(identity))
}

fn load_pkcs12_identity(
    contents: &[u8],
    prompter: &mut impl CredentialPrompter,
) -> Result<ClientIdentity, SessionError> {
    let archive =
        Pkcs12::from_der(contents).map_err(|error| SessionError::Request(error.to_string()))?;
    let parsed = match archive.parse2("") {
        Ok(parsed) => parsed,
        Err(_) => {
            prompter.display_message("Client certificate is encrypted.\n")?;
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
        }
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
        private_key: private_key_der(private_key)?,
    })
}

fn load_pem_identity(
    contents: &[u8],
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
    let private_key = match PKey::<Private>::private_key_from_pem(contents) {
        Ok(private_key) => private_key,
        Err(error) => {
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
            if !encrypted {
                return Err(SessionError::Request(error.to_string()));
            }
            prompter.display_message("Client certificate is encrypted.\n")?;
            let mut private_key = None;
            for _attempt in 0..2 {
                let Some(password) = prompter.prompt_password("Decryption password: ")? else {
                    return Err(SessionError::Request(
                        "Client certificate password prompt aborted".to_owned(),
                    ));
                };
                match PKey::<Private>::private_key_from_pem_passphrase(
                    contents,
                    password.as_bytes(),
                ) {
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
        }
    };
    Ok(ClientIdentity {
        certificates,
        private_key: private_key_der(private_key)?,
    })
}

fn certificate_der(certificate: &X509Ref) -> Result<CertificateDer<'static>, SessionError> {
    certificate
        .to_der()
        .map(CertificateDer::from)
        .map_err(|error| SessionError::Request(error.to_string()))
}

fn private_key_der(private_key: PKey<Private>) -> Result<PrivateKeyDer<'static>, SessionError> {
    private_key
        .private_key_to_pkcs8()
        .map(PrivatePkcs8KeyDer::from)
        .map(PrivateKeyDer::Pkcs8)
        .map_err(|error| SessionError::Request(error.to_string()))
}

fn send_request(
    client: Client,
    method: Method,
    url: Url,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    credentials: Option<Credentials>,
    host: &str,
    port: &str,
    proxy: Option<ProxyAddress>,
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
                host: host.to_owned(),
            }
        } else if is_connect {
            let detail = if detail.to_ascii_lowercase().contains("connection refused") {
                "Connection refused".to_owned()
            } else {
                detail
            };
            match proxy {
                Some(proxy) => SessionError::ProxyConnect {
                    host: proxy.host,
                    port: proxy.port,
                    detail,
                },
                None => SessionError::Connect {
                    host: host.to_owned(),
                    port: port.to_owned(),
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

fn is_name_resolution_error(detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    detail.contains("name or service not known")
        || detail.contains("failed to lookup")
        || detail.contains("error resolving dns")
}

fn collect_response(response: Response) -> Result<DavResponse, SessionError> {
    let status = response.status().as_u16();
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
    let body = response
        .bytes()
        .map_err(|error| SessionError::Request(error.without_url().to_string()))?
        .to_vec();
    Ok(DavResponse {
        status,
        headers,
        body,
    })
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

fn can_prompt_for_certificate(error: &TlsError) -> bool {
    matches!(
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

fn certificate_prompt(host: &str, error: &TlsError) -> String {
    let reason = error.to_string();
    format!(
        "WARNING: Untrusted server certificate presented for `{host}':\n\
         Certificate verification failed: {reason}\n\
         This connection could have been intercepted.\n\
         Do you wish to accept the certificate? (y/n) "
    )
}
