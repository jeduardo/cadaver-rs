use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

#[cfg(unix)]
use std::os::unix::process::CommandExt;

use crate::{
    cli::{self, CliAction, CliError},
    command::{self, CommandInvocation},
    config::{Config, ConfigEnvironment, OptionResponse},
    output,
    session::{DavSession, SessionError},
    terminal::{Terminal, TerminalError},
};

const CONTRACT_FAILURE_STATUS: u8 = 255;
const DISCONNECTED_PROMPT: &str = "dav:!> ";
const DISCONNECTED_COMMAND_ERROR: &str = " can only be used when connected to the server.\nTry running `open' first (see `help open' for more details).\n";

#[derive(Clone, Copy)]
struct CommandSpec {
    name: &'static str,
    call: &'static str,
    short_help: Option<&'static str>,
    min_args: usize,
    max_args: Option<usize>,
    needs_connection: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum LoopOutcome {
    Continue,
    Quit,
}

pub fn run(args: impl IntoIterator<Item = OsString>) -> ExitCode {
    let Some(home) = env::var_os("HOME") else {
        return display(
            "Environment variable $HOME needs to be set!\n",
            CONTRACT_FAILURE_STATUS,
        );
    };
    let home = PathBuf::from(home);
    let mut config = Config::new(config_environment(home.clone()));
    let options = match cli::parse(args) {
        Ok(options) => options,
        Err(error) => return report_cli_error(&error),
    };

    match options.action {
        CliAction::Help => return display(output::HELP_TEXT, CONTRACT_FAILURE_STATUS),
        CliAction::Version => return display(output::VERSION_TEXT, CONTRACT_FAILURE_STATUS),
        CliAction::Run => {}
    }

    config.apply_cli_options(&options);
    let explicit_rcfile = options.rc_file.is_some();
    let rcfile = options.rc_file.unwrap_or_else(|| home.join(".cadaverrc"));
    let mut app = match App::new(config) {
        Ok(app) => app,
        Err(error) => return report_startup_error(error),
    };
    match app.run(options.url, &rcfile, explicit_rcfile) {
        Ok(status) => status,
        Err(error) => report_io_error(&error),
    }
}

struct App {
    config: Config,
    terminal: Terminal,
    session: Option<DavSession>,
}

impl App {
    fn new(config: Config) -> Result<Self, TerminalError> {
        Ok(Self {
            config,
            terminal: Terminal::new()?,
            session: None,
        })
    }

    fn run(
        &mut self,
        initial_url: Option<String>,
        rcfile: &Path,
        explicit_rcfile: bool,
    ) -> io::Result<ExitCode> {
        if let Some(url) = initial_url {
            self.open_url(&url)?;
        }

        if self.run_rcfile(rcfile, explicit_rcfile)? == LoopOutcome::Quit {
            self.close_connection()?;
            return Ok(ExitCode::SUCCESS);
        }

        self.command_loop()
    }

    fn run_rcfile(&mut self, path: &Path, explicit: bool) -> io::Result<LoopOutcome> {
        if !explicit && fs::metadata(path).is_err() {
            return Ok(LoopOutcome::Continue);
        }

        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) => {
                write_stdout(&format!(
                    "Could not read rcfile {}: {}\n",
                    path.display(),
                    io_error_message(&error)
                ))?;
                return Ok(LoopOutcome::Continue);
            }
        };

        let mut reader = BufReader::new(file);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => return Ok(LoopOutcome::Continue),
                Ok(_) => {
                    if self.execute_line(&line)? == LoopOutcome::Quit {
                        return Ok(LoopOutcome::Quit);
                    }
                }
            }
        }
    }

    fn command_loop(&mut self) -> io::Result<ExitCode> {
        loop {
            let prompt = self
                .session
                .as_ref()
                .map(DavSession::prompt)
                .unwrap_or_else(|| DISCONNECTED_PROMPT.to_owned());
            match self.terminal.read_line(&prompt) {
                Ok(Some(line)) => {
                    if self.execute_line(&line)? == LoopOutcome::Quit {
                        self.close_connection()?;
                        return Ok(ExitCode::SUCCESS);
                    }
                }
                Ok(None) => {
                    self.close_connection()?;
                    write_stdout("\n")?;
                    return Ok(ExitCode::SUCCESS);
                }
                Err(TerminalError::Signal(signal)) => {
                    write_stdout(&format!("Terminated by signal {signal}.\n"))?;
                    self.close_connection()?;
                    return Ok(ExitCode::from(CONTRACT_FAILURE_STATUS));
                }
                Err(error) => return Err(io::Error::other(error)),
            }
        }
    }

    fn execute_line(&mut self, line: &str) -> io::Result<LoopOutcome> {
        let invocation = match command::parse(line) {
            Ok(invocation) => invocation,
            Err(error) => {
                write_stdout(&format!("Could not parse command: {error}\n"))?;
                return Ok(LoopOutcome::Continue);
            }
        };

        match invocation {
            CommandInvocation::Blank => Ok(LoopOutcome::Continue),
            CommandInvocation::Command { name, arguments } => {
                self.execute_command(&name, &arguments)
            }
        }
    }

    fn execute_command(&mut self, name: &str, arguments: &[String]) -> io::Result<LoopOutcome> {
        let Some(canonical_name) = command::canonical_name(name) else {
            write_stdout("Unrecognised command. Type 'help' for a list of commands.\n")?;
            return Ok(LoopOutcome::Continue);
        };
        let Some(spec) = command_spec(canonical_name) else {
            write_stdout("Unrecognised command. Type 'help' for a list of commands.\n")?;
            return Ok(LoopOutcome::Continue);
        };

        if let Some(error) = argument_error(name, arguments.len(), spec) {
            write_stdout(&error)?;
            return Ok(LoopOutcome::Continue);
        }
        if spec.needs_connection && self.session.is_none() {
            write_stdout(&format!("The `{name}' command{DISCONNECTED_COMMAND_ERROR}"))?;
            return Ok(LoopOutcome::Continue);
        }

        match canonical_name {
            "quit" => Ok(LoopOutcome::Quit),
            "close" => {
                self.close_connection()?;
                Ok(LoopOutcome::Continue)
            }
            "logout" => {
                if let Some(session) = &mut self.session {
                    session.logout();
                }
                Ok(LoopOutcome::Continue)
            }
            "open" => {
                if let Some(url) = arguments.first() {
                    self.open_url(url)?;
                }
                Ok(LoopOutcome::Continue)
            }
            "set" => {
                if let Some(option) = arguments.first() {
                    let value = arguments.get(1).map(String::as_str);
                    let response = self.config.set_option(option, value);
                    Self::print_option_response(response)?;
                } else {
                    write_stdout(&self.config.options_text())?;
                }
                Ok(LoopOutcome::Continue)
            }
            "unset" => {
                if let Some(option) = arguments.first() {
                    let value = arguments.get(1).map(String::as_str);
                    let response = self.config.unset_option(option, value);
                    Self::print_option_response(response)?;
                }
                Ok(LoopOutcome::Continue)
            }
            "describe" => {
                if let Some(option) = arguments.first() {
                    let response = self.config.describe_option(option);
                    Self::print_option_response(response)?;
                }
                Ok(LoopOutcome::Continue)
            }
            "help" => {
                Self::print_help(arguments.first().map(String::as_str))?;
                Ok(LoopOutcome::Continue)
            }
            "about" => {
                write_stdout(output::VERSION_TEXT)?;
                Ok(LoopOutcome::Continue)
            }
            "echo" => {
                let mut text = String::new();
                for argument in arguments {
                    text.push_str(argument);
                    text.push(' ');
                }
                text.push('\n');
                write_stdout(&text)?;
                Ok(LoopOutcome::Continue)
            }
            "lls" => {
                Self::list_local_directory(arguments)?;
                Ok(LoopOutcome::Continue)
            }
            "lcd" => {
                Self::change_local_directory(arguments.first().map(String::as_str))?;
                Ok(LoopOutcome::Continue)
            }
            "lpwd" => {
                Self::print_local_directory()?;
                Ok(LoopOutcome::Continue)
            }
            _ => Ok(LoopOutcome::Continue),
        }
    }

    fn open_url(&mut self, url: &str) -> io::Result<()> {
        if let Some(error) = url_error(url) {
            write_stdout(&error)?;
            return Ok(());
        }
        self.close_connection()?;
        let connection_options = self.config.connection_options(url.to_owned());
        match DavSession::connect(&connection_options, &mut self.terminal) {
            Ok(session) => self.session = Some(session),
            Err(error) => Self::print_session_error(error)?,
        }
        Ok(())
    }

    fn close_connection(&mut self) -> io::Result<()> {
        if let Some(session) = self.session.take() {
            write_stdout(&session.close_message())?;
        }
        Ok(())
    }

    fn print_session_error(error: SessionError) -> io::Result<()> {
        write_stdout(&format!("{error}\n"))
    }

    fn print_option_response(response: OptionResponse) -> io::Result<()> {
        match response {
            OptionResponse::Quiet => Ok(()),
            OptionResponse::Print(text) => write_stdout(&text),
        }
    }

    fn print_help(name: Option<&str>) -> io::Result<()> {
        let Some(name) = name else {
            return write_stdout(output::COMMANDS_HELP_TEXT);
        };
        let Some(canonical_name) = command::canonical_name(name) else {
            write_stdout(&format!("Command name not known: {name}\n"))?;
            return Ok(());
        };
        let Some(spec) = command_spec(canonical_name) else {
            write_stdout(&format!("Command name not known: {name}\n"))?;
            return Ok(());
        };

        let short_help = spec.short_help.unwrap_or("");
        write_stdout(&format!(" `{}'   {short_help}\n", spec.call))?;
        if spec.needs_connection {
            write_stdout("This command can only be used when connected to a server.\n")?;
        }
        Ok(())
    }

    fn list_local_directory(arguments: &[String]) -> io::Result<()> {
        let mut command = Command::new("ls");
        #[cfg(unix)]
        command.arg0("lls");
        command.args(arguments);

        match command.status() {
            Ok(status) if status.success() => Ok(()),
            Ok(_) => Ok(()),
            Err(error) => write_stdout(&format!("Error executing ls: {error}\n")),
        }
    }

    fn change_local_directory(directory: Option<&str>) -> io::Result<()> {
        let home = env::var_os("HOME");
        let target = directory
            .map(PathBuf::from)
            .or_else(|| home.map(PathBuf::from));
        let Some(target) = target else {
            write_stdout("Could not determine home directory from environment.\n")?;
            return Ok(());
        };

        if let Err(error) = env::set_current_dir(target) {
            write_stdout(&format!(
                "Could not change local directory:\nchdir: {error}\n"
            ))?;
        }
        Ok(())
    }

    fn print_local_directory() -> io::Result<()> {
        match env::current_dir() {
            Ok(path) => write_stdout(&format!("Local directory: {}\n", path.display())),
            Err(error) => write_stdout(&format!("Could not determine local directory: {error}\n")),
        }
    }
}

fn config_environment(home: PathBuf) -> ConfigEnvironment {
    ConfigEnvironment {
        home,
        user: env::var("USER").ok(),
        hostname: env::var("HOSTNAME").ok(),
        utf8_default: locale_uses_utf8(),
    }
}

fn locale_uses_utf8() -> bool {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .into_iter()
        .find_map(|name| env::var(name).ok())
        .is_some_and(|locale| {
            let locale = locale.to_ascii_uppercase();
            locale.contains("UTF-8") || locale.contains("UTF8")
        })
}

const COMMAND_SPECS: &[CommandSpec] = &[
    command_spec_entry(
        "ls",
        "ls [path]",
        Some("List contents of current [or other] collection"),
        0,
        Some(1),
        true,
    ),
    command_spec_entry(
        "cd",
        "cd path",
        Some("Change to specified collection"),
        1,
        Some(1),
        true,
    ),
    command_spec_entry(
        "pwd",
        "pwd",
        Some("Display name of current collection"),
        0,
        Some(0),
        true,
    ),
    command_spec_entry(
        "put",
        "put local [remote]",
        Some("Upload local file"),
        1,
        Some(2),
        true,
    ),
    command_spec_entry(
        "get",
        "get remote [local]",
        Some("Download remote resource"),
        1,
        Some(2),
        true,
    ),
    command_spec_entry(
        "resumeget",
        "resumeget remote [local]",
        Some("Resume download of remote resource"),
        1,
        Some(2),
        true,
    ),
    command_spec_entry(
        "mget",
        "mget remote...",
        Some("Download many remote resources"),
        1,
        None,
        true,
    ),
    command_spec_entry(
        "mput",
        "mput local...",
        Some("Upload many local files"),
        1,
        None,
        true,
    ),
    command_spec_entry(
        "edit",
        "edit resource",
        Some("Edit given resource"),
        1,
        Some(1),
        true,
    ),
    command_spec_entry(
        "head",
        "head remote",
        Some("Show resource metadata"),
        1,
        Some(1),
        true,
    ),
    command_spec_entry(
        "less",
        "less remote...",
        Some("Display remote resource through pager"),
        1,
        None,
        true,
    ),
    command_spec_entry(
        "mkcol",
        "mkcol remote...",
        Some("Create remote collection(s)"),
        1,
        None,
        true,
    ),
    command_spec_entry(
        "cat",
        "cat remote...",
        Some("Display remote resource(s)"),
        1,
        None,
        true,
    ),
    command_spec_entry(
        "delete",
        "delete remote...",
        Some("Delete non-collection resource(s)"),
        1,
        None,
        true,
    ),
    command_spec_entry(
        "rmcol",
        "rmcol remote...",
        Some("Delete remote collections and ALL contents"),
        1,
        None,
        true,
    ),
    command_spec_entry(
        "copy",
        "copy source... dest",
        Some("Copy resource(s) from source to dest"),
        2,
        None,
        true,
    ),
    command_spec_entry(
        "move",
        "move source... dest",
        Some("Move resource(s) from source to dest"),
        2,
        None,
        true,
    ),
    command_spec_entry(
        "rename",
        "rename source dest",
        Some("Rename resource from source to dest"),
        2,
        Some(2),
        true,
    ),
    command_spec_entry(
        "lock",
        "lock resource",
        Some("Lock given resource"),
        1,
        Some(1),
        true,
    ),
    command_spec_entry(
        "unlock",
        "unlock resource",
        Some("Unlock given resource"),
        1,
        Some(1),
        true,
    ),
    command_spec_entry(
        "discover",
        "discover resource",
        Some("Display lock information for resource"),
        1,
        Some(1),
        true,
    ),
    command_spec_entry(
        "steal",
        "steal resource",
        Some("Steal lock token for resource"),
        1,
        Some(1),
        true,
    ),
    command_spec_entry(
        "showlocks",
        "showlocks",
        Some("Display list of owned locks"),
        0,
        Some(0),
        true,
    ),
    command_spec_entry(
        "version",
        "version resource",
        Some("Place given resource under version control"),
        1,
        Some(1),
        true,
    ),
    command_spec_entry(
        "checkin",
        "checkin resource",
        Some("Checkin given resource"),
        1,
        Some(1),
        true,
    ),
    command_spec_entry(
        "checkout",
        "checkout resource",
        Some("Checkout given resource"),
        1,
        Some(1),
        true,
    ),
    command_spec_entry(
        "uncheckout",
        "uncheckin resource",
        Some("Uncheckout given resource"),
        1,
        Some(1),
        true,
    ),
    command_spec_entry(
        "history",
        "history resource",
        Some("Show version history of resource"),
        1,
        Some(1),
        true,
    ),
    command_spec_entry(
        "label",
        "label res [add|set|remove] labelname",
        Some("Set/Del/Edit label on resource"),
        3,
        Some(3),
        true,
    ),
    command_spec_entry(
        "propnames",
        "propnames res",
        Some("Names of properties defined on resource"),
        1,
        Some(1),
        true,
    ),
    command_spec_entry(
        "chexec",
        "chexec [+|-] remote",
        Some("Change isexecutable property of resource"),
        2,
        Some(2),
        true,
    ),
    command_spec_entry(
        "propget",
        "propget res [propname]",
        Some("Retrieve properties of resource"),
        1,
        Some(2),
        true,
    ),
    command_spec_entry(
        "propdel",
        "propdel res propname",
        Some("Delete property from resource"),
        2,
        Some(2),
        true,
    ),
    command_spec_entry(
        "propset",
        "propset res propname value",
        Some("Set property on resource"),
        3,
        Some(3),
        true,
    ),
    command_spec_entry(
        "search",
        "search query",
        Some("DASL Search resource in current collection"),
        1,
        None,
        true,
    ),
    command_spec_entry(
        "set",
        "set [option] [value]",
        Some("Set an option, or display options"),
        0,
        Some(2),
        false,
    ),
    command_spec_entry(
        "open",
        "open URL",
        Some("Open connection to given URL"),
        1,
        Some(1),
        false,
    ),
    command_spec_entry(
        "close",
        "close",
        Some("Close current connection"),
        0,
        Some(0),
        true,
    ),
    command_spec_entry("echo", "echo", None, 1, None, false),
    command_spec_entry("quit", "quit", Some("Exit program"), 0, Some(1), false),
    command_spec_entry(
        "unset",
        "unset [option] [value]",
        Some("Unsets or clears value from option."),
        1,
        Some(2),
        false,
    ),
    command_spec_entry(
        "lcd",
        "lcd [directory]",
        Some("Change local working directory"),
        0,
        Some(1),
        false,
    ),
    command_spec_entry(
        "lls",
        "lls [options]",
        Some("Display local directory listing"),
        0,
        None,
        false,
    ),
    command_spec_entry(
        "lpwd",
        "lpwd",
        Some("Print local working directory"),
        0,
        Some(0),
        false,
    ),
    command_spec_entry(
        "logout",
        "logout",
        Some("Logout of authentication session"),
        0,
        Some(0),
        true,
    ),
    command_spec_entry(
        "help",
        "help [command]",
        Some("Display help message"),
        0,
        Some(1),
        false,
    ),
    command_spec_entry(
        "describe",
        "describe option",
        Some("Describe an option variable"),
        1,
        Some(1),
        false,
    ),
    command_spec_entry(
        "about",
        "about",
        Some("Information about this version of cadaver"),
        0,
        Some(0),
        false,
    ),
];

const fn command_spec_entry(
    name: &'static str,
    call: &'static str,
    short_help: Option<&'static str>,
    min_args: usize,
    max_args: Option<usize>,
    needs_connection: bool,
) -> CommandSpec {
    CommandSpec {
        name,
        call,
        short_help,
        min_args,
        max_args,
        needs_connection,
    }
}

fn command_spec(name: &str) -> Option<CommandSpec> {
    COMMAND_SPECS.iter().find(|spec| spec.name == name).copied()
}

fn argument_error(name: &str, count: usize, spec: CommandSpec) -> Option<String> {
    if count < spec.min_args {
        let plural = if spec.min_args == 1 { "" } else { "s" };
        return Some(match spec.short_help {
            Some(help) => format!(
                "The `{name}' command requires {} argument{plural}:\n  {} : {help}\n",
                spec.min_args, spec.call
            ),
            None => format!(
                "The `{name}' command requires {} argument{plural}.\n",
                spec.min_args
            ),
        });
    }

    if let Some(max_args) = spec.max_args
        && count > max_args
    {
        let detail = if max_args == 0 {
            format!("The `{name}' command takes no arguments")
        } else {
            let plural = if max_args == 1 { "" } else { "s" };
            format!("The `{name}' command takes at most {max_args} argument{plural}")
        };
        return Some(match spec.short_help {
            Some(help) => format!("{detail}:\n  {} : {help}\n", spec.call),
            None => format!("{detail}.\n"),
        });
    }

    None
}

fn url_error(url: &str) -> Option<String> {
    let Some((scheme, remaining)) = url.split_once("://") else {
        return Some(format!("Could not parse URL `{url}'\n"));
    };
    let authority = match remaining.split_once('/') {
        Some((authority, _)) => authority,
        None => remaining,
    };
    if scheme.is_empty() || authority.is_empty() {
        return Some(format!("Could not parse URL `{url}'\n"));
    }
    if authority.contains('@') {
        return Some(format!("User info must not be used in URL `{url}'\n"));
    }
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Some(format!("URL scheme '{scheme}' not supported.\n"));
    }
    None
}

fn write_stdout(text: &str) -> io::Result<()> {
    output::write_stdout(text)
}

fn display(text: &str, status: u8) -> ExitCode {
    match write_stdout(text) {
        Ok(()) => ExitCode::from(status),
        Err(_) => ExitCode::FAILURE,
    }
}

fn io_error_message(error: &io::Error) -> String {
    let message = error.to_string();
    match message.rsplit_once(" (os error ") {
        Some((message, suffix)) if suffix.ends_with(')') => message.to_owned(),
        _ => message,
    }
}

fn report_cli_error(error: &CliError) -> ExitCode {
    if let Some(message) = error.stderr_message()
        && output::write_stderr(&message).is_err()
    {
        return ExitCode::FAILURE;
    }
    display(&error.to_string(), CONTRACT_FAILURE_STATUS)
}

fn report_startup_error(error: TerminalError) -> ExitCode {
    let error = io::Error::other(error);
    report_io_error(&error)
}

fn report_io_error(error: &io::Error) -> ExitCode {
    let message = format!("cadaver: {error}\n");
    let stderr = io::stderr();
    let mut output = stderr.lock();
    match output.write_all(message.as_bytes()) {
        Ok(()) | Err(_) => ExitCode::FAILURE,
    }
}
