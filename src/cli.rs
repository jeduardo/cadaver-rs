use std::{
    collections::VecDeque,
    error::Error,
    ffi::OsString,
    fmt::{self, Display, Formatter},
    path::PathBuf,
};

const HELP_HINT: &str = "Try `cadaver-rs --help' for more information.\n";
const NON_UNICODE: &str = concat!(
    "cadaver-rs: command-line argument is not valid ",
    "UTF-8.\n",
);

/// Selects the startup action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CliAction {
    /// Enter the interactive command loop.
    Run,
    /// Print the command-line help.
    Help,
    /// Print version information.
    Version,
}

/// Stores the proxy host and optional port from startup arguments.
#[derive(Debug, Eq, PartialEq)]
pub struct ProxyOptions {
    /// Proxy host name.
    pub host: String,
    /// Explicit proxy port, if provided.
    pub port: Option<String>,
}

/// Holds the options parsed before the command loop starts.
#[derive(Debug, Eq, PartialEq)]
pub struct CliOptions {
    /// Startup action selected by the user.
    pub action: CliAction,
    /// Optional `WebDAV` URL.
    pub url: Option<String>,
    /// Optional rc file path.
    pub rc_file: Option<PathBuf>,
    /// Optional proxy configuration.
    pub proxy: Option<ProxyOptions>,
    /// Whether non-WebDAV collections are accepted.
    pub tolerant: bool,
}

/// Describes invalid command-line input.
#[derive(Debug, Eq, PartialEq)]
pub enum CliError {
    /// The argument list contains an unsupported option.
    InvalidOption,
    /// The argument list contains an unknown long option.
    UnknownLongOption(String),
    /// The argument list contains an unknown short option.
    UnknownShortOption(char),
    /// An option that needs a value has none.
    MissingValue,
    /// More than one positional URL was provided.
    TooManyUrls,
    /// An argument needed for a text option is not valid UTF-8.
    NonUnicodeArgument(OsString),
}

impl Display for CliError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidOption
            | Self::UnknownLongOption(_)
            | Self::UnknownShortOption(_)
            | Self::MissingValue => formatter.write_str(HELP_HINT),
            Self::TooManyUrls => formatter.write_str(crate::output::HELP_TEXT),
            Self::NonUnicodeArgument(_) => formatter.write_str(NON_UNICODE),
        }
    }
}

impl Error for CliError {}

impl CliError {
    /// Returns any diagnostic that belongs on standard error.
    #[must_use]
    pub fn stderr_message(&self) -> Option<String> {
        match self {
            Self::UnknownLongOption(option) => {
                Some(format!("cadaver-rs: unrecognized option '{option}'\n"))
            }
            Self::UnknownShortOption(option) => {
                Some(format!("cadaver-rs: invalid option -- '{option}'\n"))
            }
            Self::InvalidOption
            | Self::MissingValue
            | Self::TooManyUrls
            | Self::NonUnicodeArgument(_) => None,
        }
    }
}

#[doc = concat!(
    "Parses startup arguments.\n\n# Errors\n",
    "Returns `CliError` when options or URL counts are invalid."
)]
pub fn parse(arguments: impl IntoIterator<Item = OsString>) -> Result<CliOptions, CliError> {
    let mut arguments: VecDeque<OsString> = arguments.into_iter().collect();
    let mut options = CliOptions {
        action: CliAction::Run,
        url: None,
        rc_file: None,
        proxy: None,
        tolerant: false,
    };
    let mut parse_options = true;

    while let Some(argument) = arguments.pop_front() {
        let Some(argument_text) = argument.to_str() else {
            return Err(CliError::NonUnicodeArgument(argument));
        };

        if !parse_options {
            add_url(&mut options, argument)?;
            continue;
        }

        if argument_text == "--" {
            parse_options = false;
        } else if argument_text == "-h" || argument_text == "--help" {
            options.action = CliAction::Help;
            return Ok(options);
        } else if argument_text == "-V" || argument_text == "--version" {
            options.action = CliAction::Version;
            return Ok(options);
        } else if argument_text == "-t" || argument_text == "--tolerant" {
            options.tolerant = true;
        } else if argument_text == "-p" || argument_text == "--proxy" {
            let value = required_value(&mut arguments)?;
            options.proxy = Some(parse_proxy(value)?);
        } else if let Some(value) = argument_text.strip_prefix("--proxy=") {
            options.proxy = Some(parse_proxy(OsString::from(value))?);
        } else if argument_text == "-r" || argument_text == "--rcfile" {
            options.rc_file = Some(PathBuf::from(required_value(&mut arguments)?));
        } else if let Some(value) = argument_text.strip_prefix("--rcfile=") {
            options.rc_file = Some(PathBuf::from(value));
        } else if argument_text.starts_with("--") {
            return Err(CliError::UnknownLongOption(argument_text.to_owned()));
        } else if let Some(flags) = argument_text.strip_prefix('-') {
            if flags.is_empty() {
                add_url(&mut options, argument)?;
            } else if let Some(action) = parse_short_options(flags, &mut options, &mut arguments)? {
                options.action = action;
                return Ok(options);
            }
        } else {
            add_url(&mut options, argument)?;
        }
    }

    Ok(options)
}

fn parse_short_options(
    flags: &str,
    options: &mut CliOptions,
    arguments: &mut VecDeque<OsString>,
) -> Result<Option<CliAction>, CliError> {
    let mut flags = flags.chars();

    while let Some(flag) = flags.next() {
        match flag {
            'h' => return Ok(Some(CliAction::Help)),
            'V' => return Ok(Some(CliAction::Version)),
            't' => options.tolerant = true,
            'e' => return Err(CliError::InvalidOption),
            'p' => {
                let value = short_option_value(&mut flags, arguments)?;
                options.proxy = Some(parse_proxy(value)?);
                return Ok(None);
            }
            'r' => {
                options.rc_file = Some(PathBuf::from(short_option_value(&mut flags, arguments)?));
                return Ok(None);
            }
            _ => return Err(CliError::UnknownShortOption(flag)),
        }
    }

    Ok(None)
}

fn short_option_value(
    flags: &mut std::str::Chars<'_>,
    arguments: &mut VecDeque<OsString>,
) -> Result<OsString, CliError> {
    let attached_value: String = flags.collect();
    if attached_value.is_empty() {
        required_value(arguments)
    } else {
        Ok(OsString::from(attached_value))
    }
}

fn required_value(arguments: &mut VecDeque<OsString>) -> Result<OsString, CliError> {
    arguments.pop_front().ok_or(CliError::MissingValue)
}

fn parse_proxy(value: OsString) -> Result<ProxyOptions, CliError> {
    let value = value.into_string().map_err(CliError::NonUnicodeArgument)?;
    let (host, port) = if let Some(address) = value.strip_prefix('[') {
        let Some((host, suffix)) = address.split_once(']') else {
            return Err(CliError::InvalidOption);
        };
        if host.parse::<std::net::Ipv6Addr>().is_err() {
            return Err(CliError::InvalidOption);
        }
        let port = match suffix {
            "" => None,
            suffix => {
                let port = suffix.strip_prefix(':').ok_or(CliError::InvalidOption)?;
                parse_proxy_port(port)?
            }
        };
        (host.to_owned(), port)
    } else if value.parse::<std::net::Ipv6Addr>().is_ok() {
        (value, None)
    } else if let Some((host, port)) = value.split_once(':') {
        (host.to_owned(), parse_proxy_port(port)?)
    } else {
        (value, None)
    };
    if host.is_empty() {
        return Err(CliError::InvalidOption);
    }
    Ok(ProxyOptions { host, port })
}

fn parse_proxy_port(port: &str) -> Result<Option<String>, CliError> {
    if port.is_empty() {
        return Ok(None);
    }
    match port.parse::<u16>() {
        Ok(parsed_port) if parsed_port > 0 => Ok(Some(port.to_owned())),
        _ => Err(CliError::InvalidOption),
    }
}

fn add_url(options: &mut CliOptions, argument: OsString) -> Result<(), CliError> {
    if options.url.is_some() {
        return Err(CliError::TooManyUrls);
    }

    options.url = Some(
        argument
            .into_string()
            .map_err(CliError::NonUnicodeArgument)?,
    );
    Ok(())
}
