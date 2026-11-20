use std::{
    collections::BTreeSet,
    fmt::{self, Debug, Formatter},
    path::PathBuf,
};

use crate::cli::CliOptions;

const DEFAULT_NAMESPACE: &str = "http://webdav.org/cadaver/custom-properties/";

const DEBUG_OPTIONS: &[(DebugOption, &str)] = &[
    (DebugOption::Xml, "xml"),
    (DebugOption::XmlParse, "xmlparse"),
    (DebugOption::Http, "http"),
    (DebugOption::Socket, "socket"),
    (DebugOption::Ssl, "ssl"),
    (DebugOption::HttpAuth, "httpauth"),
    (DebugOption::HttpBody, "httpbody"),
    (DebugOption::Cleartext, "cleartext"),
    (DebugOption::Files, "files"),
    (DebugOption::Locks, "locks"),
];

/// Values read from the process environment when defaults are created.
#[derive(Debug, Eq, PartialEq)]
pub struct ConfigEnvironment {
    /// Home directory used for persistent files.
    pub home: PathBuf,
    /// Login name used for the default lock owner.
    pub user: Option<String>,
    /// Host name used for the default lock owner.
    pub hostname: Option<String>,
    /// Whether the active locale uses UTF-8 by default.
    pub utf8_default: bool,
}

/// Indicates whether an option command changed state or printed text.
#[must_use]
#[derive(Debug, Eq, PartialEq)]
pub enum OptionResponse {
    /// The option changed without output.
    Quiet,
    /// Text that the command must print.
    Print(String),
}

/// Stores runtime options and their defaults.
#[derive(Debug)]
pub struct Config {
    tolerant: Toggle,
    overwrite: Toggle,
    expect100: Toggle,
    utf8: Toggle,
    quiet: Toggle,
    searchall: Toggle,
    keepalive: Toggle,
    lockowner: Option<String>,
    lockstore: Option<PathBuf>,
    editor: Option<String>,
    client_cert: Option<PathBuf>,
    client_cert_uri: Option<String>,
    namespace: Option<String>,
    pager: Option<String>,
    proxy: Option<String>,
    proxy_port: Option<String>,
    system_proxy: Toggle,
    searchorder: Option<String>,
    searchdorder: Option<String>,
    debug: BTreeSet<DebugOption>,
    lockscope: LockScope,
    lockdepth: LockDepth,
    searchdepth: SearchDepth,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum DebugOption {
    Xml,
    XmlParse,
    Http,
    Socket,
    Ssl,
    HttpAuth,
    HttpBody,
    Cleartext,
    Files,
    Locks,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LockScope {
    Exclusive,
    Shared,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LockDepth {
    Zero,
    Infinite,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SearchDepth {
    Zero,
    One,
    Infinite,
}

/// Represents whether a boolean option is on or off.
#[must_use]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Toggle {
    /// The option is off.
    Off,
    /// The option is on.
    On,
}

impl Toggle {
    /// Returns whether the option is on.
    #[must_use]
    pub const fn is_on(self) -> bool {
        matches!(self, Self::On)
    }
}

/// Holds connection settings passed to the `WebDAV` session.
#[non_exhaustive]
pub struct ConnectionOptions {
    /// `WebDAV` URL supplied at startup or by the `open` command.
    pub url: String,
    /// Proxy settings, if a proxy host was configured.
    pub proxy: Option<ProxySettings>,
    /// Client certificate settings.
    pub tls: TlsOptions,
    /// Whether non-WebDAV collections are accepted.
    pub tolerant: Toggle,
    /// Whether existing resources may be overwritten.
    pub overwrite: Toggle,
    /// Whether to send `Expect: 100-continue`.
    pub expect100: Toggle,
    /// Whether filenames are treated as UTF-8.
    pub utf8: Toggle,
    /// Whether connection status messages are suppressed.
    pub quiet: Toggle,
    /// Whether persistent connections are enabled.
    pub keepalive: Toggle,
    /// Whether system proxy settings are used.
    pub system_proxy: Toggle,
}

impl Debug for ConnectionOptions {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConnectionOptions")
            .field("url", &"[redacted]")
            .field("proxy", &self.proxy)
            .field("tls", &self.tls)
            .field("tolerant", &self.tolerant)
            .field("overwrite", &self.overwrite)
            .field("expect100", &self.expect100)
            .field("utf8", &self.utf8)
            .field("quiet", &self.quiet)
            .field("keepalive", &self.keepalive)
            .field("system_proxy", &self.system_proxy)
            .finish()
    }
}

/// Holds a proxy host and optional port.
#[derive(Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct ProxySettings {
    /// Proxy host name.
    pub host: String,
    /// Explicit proxy port, if provided.
    pub port: Option<String>,
}

/// Holds TLS client certificate settings.
#[derive(Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct TlsOptions {
    /// Path to a client certificate.
    pub client_certificate: Option<PathBuf>,
    /// URI identifying a client certificate.
    pub client_certificate_uri: Option<String>,
}

impl Config {
    /// Creates runtime options from the process environment.
    #[must_use]
    pub fn new(environment: ConfigEnvironment) -> Self {
        let ConfigEnvironment {
            home,
            user,
            hostname,
            utf8_default,
        } = environment;
        let lockowner = user
            .zip(hostname)
            .map(|(user, hostname)| format!("mailto:{user}@{hostname}"));

        Self {
            tolerant: Toggle::Off,
            overwrite: Toggle::On,
            expect100: Toggle::Off,
            utf8: if utf8_default {
                Toggle::On
            } else {
                Toggle::Off
            },
            quiet: Toggle::On,
            searchall: Toggle::On,
            keepalive: Toggle::On,
            lockowner,
            lockstore: Some(home.join(".cadaver-locks")),
            editor: None,
            client_cert: None,
            client_cert_uri: None,
            namespace: Some(DEFAULT_NAMESPACE.to_owned()),
            pager: None,
            proxy: None,
            proxy_port: None,
            system_proxy: Toggle::Off,
            searchorder: None,
            searchdorder: None,
            debug: BTreeSet::new(),
            lockscope: LockScope::Exclusive,
            lockdepth: LockDepth::Infinite,
            searchdepth: SearchDepth::Infinite,
        }
    }

    /// Sets a named option and returns any text to print.
    pub fn set_option(&mut self, name: &str, value: Option<&str>) -> OptionResponse {
        if name.eq_ignore_ascii_case("tolerant") {
            return set_boolean(name, value, &mut self.tolerant);
        }
        if name.eq_ignore_ascii_case("overwrite") {
            return set_boolean(name, value, &mut self.overwrite);
        }
        if name.eq_ignore_ascii_case("expect100") {
            return set_boolean(name, value, &mut self.expect100);
        }
        if name.eq_ignore_ascii_case("utf8") {
            return set_boolean(name, value, &mut self.utf8);
        }
        if name.eq_ignore_ascii_case("quiet") {
            return set_boolean(name, value, &mut self.quiet);
        }
        if name.eq_ignore_ascii_case("searchall") {
            return set_boolean(name, value, &mut self.searchall);
        }
        if name.eq_ignore_ascii_case("keepalive") {
            return set_boolean(name, value, &mut self.keepalive);
        }
        if name.eq_ignore_ascii_case("systemproxy") {
            return set_boolean(name, value, &mut self.system_proxy);
        }
        if name.eq_ignore_ascii_case("lockowner") {
            return set_string(name, value, &mut self.lockowner);
        }
        if name.eq_ignore_ascii_case("editor") {
            return set_string(name, value, &mut self.editor);
        }
        if name.eq_ignore_ascii_case("client-cert") {
            return set_path(name, value, &mut self.client_cert);
        }
        if name.eq_ignore_ascii_case("client-cert-uri") {
            return set_string(name, value, &mut self.client_cert_uri);
        }
        if name.eq_ignore_ascii_case("namespace") {
            return set_string(name, value, &mut self.namespace);
        }
        if name.eq_ignore_ascii_case("pager") {
            return set_string(name, value, &mut self.pager);
        }
        if name.eq_ignore_ascii_case("proxy") {
            return set_string(name, value, &mut self.proxy);
        }
        if name.eq_ignore_ascii_case("proxy-port") {
            return set_string(name, value, &mut self.proxy_port);
        }
        if name.eq_ignore_ascii_case("searchorder") {
            return set_string(name, value, &mut self.searchorder);
        }
        if name.eq_ignore_ascii_case("searchdorder") {
            return set_string(name, value, &mut self.searchdorder);
        }
        if name.eq_ignore_ascii_case("lockstore") {
            return set_path(name, value, &mut self.lockstore);
        }
        if name.eq_ignore_ascii_case("debug") {
            return self.set_debug(value);
        }
        if name.eq_ignore_ascii_case("lockscope") {
            return self.set_lockscope(value);
        }
        if name.eq_ignore_ascii_case("lockdepth") {
            return self.set_lockdepth(value);
        }
        if name.eq_ignore_ascii_case("searchdepth") {
            return self.set_searchdepth(value);
        }

        OptionResponse::Print(format!("Unknown option: {name}.\n"))
    }

    /// Unsets a named option and returns any text to print.
    pub fn unset_option(&mut self, name: &str, value: Option<&str>) -> OptionResponse {
        if name.eq_ignore_ascii_case("tolerant") {
            return unset_boolean(name, value, &mut self.tolerant);
        }
        if name.eq_ignore_ascii_case("overwrite") {
            return unset_boolean(name, value, &mut self.overwrite);
        }
        if name.eq_ignore_ascii_case("expect100") {
            return unset_boolean(name, value, &mut self.expect100);
        }
        if name.eq_ignore_ascii_case("utf8") {
            return unset_boolean(name, value, &mut self.utf8);
        }
        if name.eq_ignore_ascii_case("quiet") {
            return unset_boolean(name, value, &mut self.quiet);
        }
        if name.eq_ignore_ascii_case("searchall") {
            return unset_boolean(name, value, &mut self.searchall);
        }
        if name.eq_ignore_ascii_case("keepalive") {
            return unset_boolean(name, value, &mut self.keepalive);
        }
        if name.eq_ignore_ascii_case("systemproxy") {
            return unset_boolean(name, value, &mut self.system_proxy);
        }
        if name.eq_ignore_ascii_case("lockowner") {
            return unset_string(name, value, &mut self.lockowner);
        }
        if name.eq_ignore_ascii_case("editor") {
            return unset_string(name, value, &mut self.editor);
        }
        if name.eq_ignore_ascii_case("client-cert") {
            return unset_path(name, value, &mut self.client_cert);
        }
        if name.eq_ignore_ascii_case("client-cert-uri") {
            return unset_string(name, value, &mut self.client_cert_uri);
        }
        if name.eq_ignore_ascii_case("namespace") {
            return unset_string(name, value, &mut self.namespace);
        }
        if name.eq_ignore_ascii_case("pager") {
            return unset_string(name, value, &mut self.pager);
        }
        if name.eq_ignore_ascii_case("proxy") {
            return unset_string(name, value, &mut self.proxy);
        }
        if name.eq_ignore_ascii_case("proxy-port") {
            return unset_string(name, value, &mut self.proxy_port);
        }
        if name.eq_ignore_ascii_case("searchorder") {
            return unset_string(name, value, &mut self.searchorder);
        }
        if name.eq_ignore_ascii_case("searchdorder") {
            return unset_string(name, value, &mut self.searchdorder);
        }
        if name.eq_ignore_ascii_case("lockstore") {
            return unset_path(name, value, &mut self.lockstore);
        }
        if name.eq_ignore_ascii_case("debug") {
            return self.unset_debug(value);
        }
        if name.eq_ignore_ascii_case("lockscope") {
            self.lockscope = LockScope::Exclusive;
            return OptionResponse::Quiet;
        }
        if name.eq_ignore_ascii_case("lockdepth") {
            self.lockdepth = LockDepth::Infinite;
            return OptionResponse::Quiet;
        }
        if name.eq_ignore_ascii_case("searchdepth") {
            self.searchdepth = SearchDepth::Infinite;
            return OptionResponse::Quiet;
        }

        OptionResponse::Print(format!("Unknown option: {name}.\n"))
    }

    /// Describes an option and returns the text to print.
    pub fn describe_option(&self, name: &str) -> OptionResponse {
        let Some((canonical_name, description, detail)) = option_description(name) else {
            return OptionResponse::Print(format!("Option `{name}' not known.\n"));
        };
        let mut text = format!("Option `{canonical_name}': {description}\n");
        if let Some(detail) = detail {
            text.push_str(detail);
            text.push('\n');
        }
        OptionResponse::Print(text)
    }

    /// Formats all runtime options in the C command's display order.
    #[must_use]
    pub fn options_text(&self) -> String {
        let lockstore = display_path(self.lockstore.as_ref());
        let client_cert = display_path(self.client_cert.as_ref());
        let debug = self.debug_text();

        format!(
            concat!(
                "Options:\n",
                " {tolerant_name:>15}: {tolerant}\n",
                " {overwrite_name:>15}: {overwrite}\n",
                " {expect100_name:>15}: {expect100}\n",
                " {utf8_name:>15}: {utf8}\n",
                " {quiet_name:>15}: {quiet}\n",
                " {searchall_name:>15}: {searchall}\n",
                " {keepalive_name:>15}: {keepalive}\n",
                " {lockowner_name:>15}: {lockowner}\n",
                " {lockstore_name:>15}: {lockstore}\n",
                " {editor_name:>15}: {editor}\n",
                " {client_cert_name:>15}: {client_cert}\n",
                " {client_cert_uri_name:>15}: {client_cert_uri}\n",
                " {namespace_name:>15}: {namespace}\n",
                " {pager_name:>15}: {pager}\n",
                " {proxy_name:>15}: {proxy}\n",
                " {proxy_port_name:>15}: {proxy_port}\n",
                " {system_proxy_name:>15}: {system_proxy}\n",
                " {searchorder_name:>15}: {searchorder}\n",
                " {searchdorder_name:>15}: {searchdorder}\n",
                " {debug_name:>15}: {debug}\n",
                " {lockscope_name:>15}: {lockscope}\n",
                " {lockdepth_name:>15}: {lockdepth}\n",
                " {searchdepth_name:>15}: {searchdepth}\n",
            ),
            tolerant_name = "tolerant",
            tolerant = bool_text(self.tolerant),
            overwrite_name = "overwrite",
            overwrite = bool_text(self.overwrite),
            expect100_name = "expect100",
            expect100 = bool_text(self.expect100),
            utf8_name = "utf8",
            utf8 = bool_text(self.utf8),
            quiet_name = "quiet",
            quiet = bool_text(self.quiet),
            searchall_name = "searchall",
            searchall = bool_text(self.searchall),
            keepalive_name = "keepalive",
            keepalive = bool_text(self.keepalive),
            lockowner_name = "lockowner",
            lockowner = option_text(self.lockowner.as_deref()),
            lockstore_name = "lockstore",
            lockstore = lockstore,
            editor_name = "editor",
            editor = option_text(self.editor.as_deref()),
            client_cert_name = "client-cert",
            client_cert = client_cert,
            client_cert_uri_name = "client-cert-uri",
            client_cert_uri = option_text(self.client_cert_uri.as_deref()),
            namespace_name = "namespace",
            namespace = option_text(self.namespace.as_deref()),
            pager_name = "pager",
            pager = option_text(self.pager.as_deref()),
            proxy_name = "proxy",
            proxy = option_text(self.proxy.as_deref()),
            proxy_port_name = "proxy-port",
            proxy_port = option_text(self.proxy_port.as_deref()),
            system_proxy_name = "systemproxy",
            system_proxy = bool_text(self.system_proxy),
            searchorder_name = "searchorder",
            searchorder = option_text(self.searchorder.as_deref()),
            searchdorder_name = "searchdorder",
            searchdorder = option_text(self.searchdorder.as_deref()),
            debug_name = "debug",
            debug = debug,
            lockscope_name = "lockscope",
            lockscope = match self.lockscope {
                LockScope::Exclusive => "exclusive",
                LockScope::Shared => "shared",
            },
            lockdepth_name = "lockdepth",
            lockdepth = match self.lockdepth {
                LockDepth::Zero => "zero",
                LockDepth::Infinite => "infinite",
            },
            searchdepth_name = "searchdepth",
            searchdepth = match self.searchdepth {
                SearchDepth::Zero => "0",
                SearchDepth::One => "1",
                SearchDepth::Infinite => "infinity",
            },
        )
    }

    /// Applies startup options before rc-file commands run.
    pub fn apply_cli_options(&mut self, options: &CliOptions) {
        if options.tolerant {
            self.tolerant = Toggle::On;
        }
        if let Some(proxy) = &options.proxy {
            self.proxy = Some(proxy.host.clone());
            if let Some(port) = &proxy.port {
                self.proxy_port = Some(port.clone());
            }
        }
    }

    /// Builds connection settings from a URL and the current runtime options.
    #[must_use]
    pub const fn overwrite_enabled(&self) -> bool {
        self.overwrite.is_on()
    }

    #[must_use]
    pub fn connection_options(&self, url: String) -> ConnectionOptions {
        ConnectionOptions {
            url,
            proxy: self.proxy.as_ref().map(|host| ProxySettings {
                host: host.clone(),
                port: self.proxy_port.clone(),
            }),
            tls: TlsOptions {
                client_certificate: self.client_cert.clone(),
                client_certificate_uri: self.client_cert_uri.clone(),
            },
            tolerant: self.tolerant,
            overwrite: self.overwrite,
            expect100: self.expect100,
            utf8: self.utf8,
            quiet: self.quiet,
            keepalive: self.keepalive,
            system_proxy: self.system_proxy,
        }
    }

    pub(crate) fn property_namespace(&self) -> Option<&str> {
        self.namespace.as_deref()
    }

    pub(crate) fn lock_owner(&self) -> Option<&str> {
        self.lockowner.as_deref()
    }

    pub(crate) fn editor(&self) -> Option<&str> {
        self.editor.as_deref()
    }

    pub(crate) fn pager(&self) -> Option<&str> {
        self.pager.as_deref()
    }

    pub(crate) const fn utf8_enabled(&self) -> bool {
        self.utf8.is_on()
    }

    pub(crate) const fn lock_scope(&self) -> &'static str {
        match self.lockscope {
            LockScope::Exclusive => "exclusive",
            LockScope::Shared => "shared",
        }
    }

    pub(crate) const fn lock_depth(&self) -> &'static str {
        match self.lockdepth {
            LockDepth::Zero => "0",
            LockDepth::Infinite => "infinity",
        }
    }

    pub(crate) const fn search_depth(&self) -> &'static str {
        match self.searchdepth {
            SearchDepth::Zero => "0",
            SearchDepth::One => "1",
            SearchDepth::Infinite => "infinity",
        }
    }

    pub(crate) const fn search_all_enabled(&self) -> bool {
        self.searchall.is_on()
    }

    pub(crate) fn search_order(&self) -> (Option<&str>, Option<&str>) {
        (self.searchorder.as_deref(), self.searchdorder.as_deref())
    }

    fn set_debug(&mut self, value: Option<&str>) -> OptionResponse {
        let Some(value) = value else {
            return OptionResponse::Print(
                concat!(
                    "debug must be given a value:\n",
                    "The debug value is a list of comma-separated keywords.\n",
                    "Valid keywords are: socket, http, xml, httpauth, cleartext.\n",
                )
                .to_owned(),
            );
        };

        let mut output = String::new();
        for keyword in value.split(',') {
            match debug_option(keyword) {
                Some(option) => {
                    self.debug.insert(option);
                }
                None => append_unknown_debug_option(&mut output, keyword),
            }
        }
        response_from_text(output)
    }

    fn unset_debug(&mut self, value: Option<&str>) -> OptionResponse {
        let Some(value) = value else {
            self.debug.clear();
            return OptionResponse::Quiet;
        };

        let mut output = String::new();
        for keyword in value.split(',') {
            match debug_option(keyword) {
                Some(option) => {
                    self.debug.remove(&option);
                }
                None => append_unknown_debug_option(&mut output, keyword),
            }
        }
        response_from_text(output)
    }

    fn debug_text(&self) -> String {
        let names = DEBUG_OPTIONS
            .iter()
            .filter_map(|(option, name)| self.debug.contains(option).then_some(*name))
            .collect::<Vec<_>>()
            .join(",");
        format!("{{{names}}}")
    }

    fn set_lockscope(&mut self, value: Option<&str>) -> OptionResponse {
        let Some(value) = value else {
            return handled_value_required(
                "lockscope",
                "The lockscope value must be one of two valid keywords: exclusive or shared.",
            );
        };

        if value.eq_ignore_ascii_case("exclusive") {
            self.lockscope = LockScope::Exclusive;
            OptionResponse::Quiet
        } else if value.eq_ignore_ascii_case("shared") {
            self.lockscope = LockScope::Shared;
            OptionResponse::Quiet
        } else {
            OptionResponse::Print(
                "Invalid value for lockscope. Try `set lockscope' for more info.\n".to_owned(),
            )
        }
    }

    fn set_lockdepth(&mut self, value: Option<&str>) -> OptionResponse {
        let Some(value) = value else {
            return handled_value_required(
                "lockdepth",
                "The lockdepth value must be 0 or infinity.",
            );
        };

        if value == "0" || value.eq_ignore_ascii_case("zero") {
            self.lockdepth = LockDepth::Zero;
            OptionResponse::Quiet
        } else if value.eq_ignore_ascii_case("infinite") || value.eq_ignore_ascii_case("infinity") {
            self.lockdepth = LockDepth::Infinite;
            OptionResponse::Quiet
        } else {
            OptionResponse::Print(
                "Invalid value for lockdepth. Try `set lockdepth' for more info.\n".to_owned(),
            )
        }
    }

    fn set_searchdepth(&mut self, value: Option<&str>) -> OptionResponse {
        let Some(value) = value else {
            return handled_value_required(
                "searchdepth",
                "The searchdepth value must be 0, 1 or infinity.",
            );
        };

        self.searchdepth = if value == "0" || value.eq_ignore_ascii_case("zero") {
            SearchDepth::Zero
        } else if value == "1" || value.eq_ignore_ascii_case("one") {
            SearchDepth::One
        } else {
            SearchDepth::Infinite
        };
        OptionResponse::Quiet
    }
}

fn set_boolean(name: &str, value: Option<&str>, target: &mut Toggle) -> OptionResponse {
    if value.is_some() {
        OptionResponse::Print(format!("{name} is a boolean option.\n"))
    } else {
        *target = Toggle::On;
        OptionResponse::Quiet
    }
}

fn unset_boolean(name: &str, value: Option<&str>, target: &mut Toggle) -> OptionResponse {
    if value.is_some() {
        OptionResponse::Print(format!("{name} ia a boolean option.\n"))
    } else {
        *target = Toggle::Off;
        OptionResponse::Quiet
    }
}

fn set_string(name: &str, value: Option<&str>, target: &mut Option<String>) -> OptionResponse {
    match value {
        Some(value) => {
            *target = Some(value.to_owned());
            OptionResponse::Quiet
        }
        None => OptionResponse::Print(format!("You must give a new value for {name}\n")),
    }
}

fn set_path(name: &str, value: Option<&str>, target: &mut Option<PathBuf>) -> OptionResponse {
    match value {
        Some(value) => {
            *target = Some(PathBuf::from(value));
            OptionResponse::Quiet
        }
        None => OptionResponse::Print(format!("You must give a new value for {name}\n")),
    }
}

fn unset_string(name: &str, value: Option<&str>, target: &mut Option<String>) -> OptionResponse {
    if value.is_some() {
        OptionResponse::Print(format!("{name} cannot take a value to unset.\n"))
    } else {
        *target = None;
        OptionResponse::Quiet
    }
}

fn unset_path(name: &str, value: Option<&str>, target: &mut Option<PathBuf>) -> OptionResponse {
    if value.is_some() {
        OptionResponse::Print(format!("{name} cannot take a value to unset.\n"))
    } else {
        *target = None;
        OptionResponse::Quiet
    }
}

fn handled_value_required(name: &str, help: &str) -> OptionResponse {
    OptionResponse::Print(format!("{name} must be given a value:\n{help}\n"))
}

fn append_unknown_debug_option(output: &mut String, keyword: &str) {
    output.push_str("Debug option ");
    output.push_str(keyword);
    output.push_str(" unknown.\n");
}

fn response_from_text(text: String) -> OptionResponse {
    if text.is_empty() {
        OptionResponse::Quiet
    } else {
        OptionResponse::Print(text)
    }
}

fn debug_option(name: &str) -> Option<DebugOption> {
    DEBUG_OPTIONS
        .iter()
        .find(|(_, keyword)| name.eq_ignore_ascii_case(keyword))
        .map(|(option, _)| *option)
}

fn option_description(name: &str) -> Option<(&'static str, &'static str, Option<&'static str>)> {
    let options = [
        ("tolerant", "Tolerate non-WebDAV collections", None),
        (
            "overwrite",
            "Enable overwrite (e.g. on copy/move operations",
            None,
        ),
        (
            "expect100",
            "Enable use of 'Expect: 100-continue' header",
            None,
        ),
        ("utf8", "Presume filenames etc are UTF-8 encoded", None),
        (
            "quiet",
            "Whether to display connection status messages",
            None,
        ),
        (
            "searchall",
            "Whether to search and display all props including dead props",
            None,
        ),
        (
            "keepalive",
            "Whether to enable persistent connections when opening a connection",
            None,
        ),
        ("lockowner", "Lock owner URI", None),
        ("lockstore", "Persistent lock storage file", None),
        ("editor", "Editor to use with `edit' command", None),
        (
            "client-cert",
            "Client certificate to use for SSL connections.",
            None,
        ),
        (
            "client-cert-uri",
            "Client certificate URI to use for SSL connections.",
            None,
        ),
        (
            "namespace",
            "Namespace to use for propset/propget commands.",
            None,
        ),
        ("pager", "Command to run for less/more commands", None),
        ("proxy", "Hostname of proxy server", None),
        ("proxy-port", "Port to use on proxy server", None),
        ("systemproxy", "Use system-wide proxy configuration", None),
        ("searchorder", "Search ascending props options", None),
        ("searchdorder", "Search descending props options", None),
        (
            "debug",
            "Debugging options",
            Some(concat!(
                "The debug value is a list of comma-separated keywords.\n",
                "Valid keywords are: socket, http, xml, httpauth, cleartext."
            )),
        ),
        (
            "lockscope",
            "Lock scope options",
            Some("The lockscope value must be one of two valid keywords: exclusive or shared."),
        ),
        (
            "lockdepth",
            "Lock depth options",
            Some("The lockdepth value must be 0 or infinity."),
        ),
        (
            "searchdepth",
            "Search depth options",
            Some("The searchdepth value must be 0, 1 or infinity."),
        ),
    ];

    options
        .iter()
        .find(|(option, _, _)| name.eq_ignore_ascii_case(option))
        .map(|(option, description, detail)| (*option, *description, *detail))
}

fn bool_text(value: Toggle) -> &'static str {
    if value.is_on() { "on" } else { "off" }
}

fn option_text(value: Option<&str>) -> &str {
    match value {
        Some(value) => value,
        None => "unset",
    }
}

fn display_path(path: Option<&PathBuf>) -> String {
    match path {
        Some(path) => path.display().to_string(),
        None => "unset".to_owned(),
    }
}
