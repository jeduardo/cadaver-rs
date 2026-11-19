use std::{
    env,
    ffi::OsString,
    fmt::Display,
    fs::{self, File},
    io::{self, BufRead, BufReader, IsTerminal, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    sync::{Arc, atomic::AtomicBool},
};

#[cfg(unix)]
use std::os::unix::process::CommandExt;

use percent_encoding::percent_decode_str;
use reqwest::Url;

use crate::{
    cli::{self, CliAction, CliError},
    command::{self, CommandInvocation},
    config::{Config, ConfigEnvironment, OptionResponse},
    dav::{
        glob, locks,
        path::{PathKind, native_path_from_uri, resolve_remote_path},
        properties, resources, search, transfer, versioning,
    },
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

struct DownloadTarget {
    local_name: String,
    local_path: PathBuf,
    resume_offset: Option<u64>,
}

enum DownloadPreparation {
    Ready(DownloadTarget),
    Cancelled,
    Failed(String),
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
        CliAction::Help => {
            return display(output::HELP_TEXT, CONTRACT_FAILURE_STATUS);
        }
        CliAction::Version => {
            return display(output::VERSION_TEXT, CONTRACT_FAILURE_STATUS);
        }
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
            let prompt = match self.session.as_ref() {
                Some(session) => session.prompt(),
                None => DISCONNECTED_PROMPT.to_owned(),
            };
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
                #[cfg(feature = "readline")]
                self.terminal.set_remote_completions(Vec::new());
                Ok(LoopOutcome::Continue)
            }
            "pwd" | "cd" | "ls" | "get" | "resumeget" | "open" | "mkcol" | "delete" | "rmcol"
            | "copy" | "move" | "rename" | "cat" | "less" | "mget" | "put" | "mput" | "lock"
            | "unlock" | "discover" | "steal" | "showlocks" | "propnames" | "chexec"
            | "propget" | "propdel" | "propset" | "search" | "version" | "checkin" | "checkout"
            | "uncheckout" | "history" | "label" => {
                self.execute_remote_command(canonical_name, arguments)
            }
            "set" | "unset" | "describe" => self.execute_option(canonical_name, arguments),
            "help" => {
                Self::print_help(arguments.first().map(String::as_str))?;
                Ok(LoopOutcome::Continue)
            }
            "about" => {
                write_stdout(output::VERSION_TEXT)?;
                Ok(LoopOutcome::Continue)
            }
            "echo" => {
                self.execute_echo(arguments)?;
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

    fn execute_remote_command(
        &mut self,
        name: &str,
        arguments: &[String],
    ) -> io::Result<LoopOutcome> {
        match name {
            "pwd" => {
                let session = self.session.as_ref().ok_or_else(connection_unavailable)?;
                match session.current_url() {
                    Ok(url) => {
                        let mut message = String::from("Current collection is `");
                        message.push_str(&url);
                        message.push_str("'.\n");
                        write_stdout(&message)?;
                    }
                    Err(error) => Self::print_session_error(&error)?,
                }
            }
            "cd" => {
                let session = self.session.as_mut().ok_or_else(connection_unavailable)?;
                let result = resources::change_directory(
                    session,
                    arguments.first().map_or("", String::as_str),
                    &mut self.terminal,
                );
                if let Err(error) = result {
                    write_stdout(&format!("{error}\n"))?;
                } else {
                    #[cfg(feature = "readline")]
                    self.refresh_remote_completions();
                }
            }
            "ls" => {
                let session = self.session.as_mut().ok_or_else(connection_unavailable)?;
                match resources::list_collection(
                    session,
                    arguments.first().map(String::as_str),
                    &mut self.terminal,
                ) {
                    Ok(listing) => {
                        let text = output::collection_listing_text(&listing);
                        write_stdout(&text)?;
                    }
                    Err(resources::ResourceError::HttpStatus { status, path }) => {
                        let display_path = native_uri_path(&path);
                        let reason = reqwest::StatusCode::from_u16(status)
                            .ok()
                            .and_then(|status| status.canonical_reason())
                            .unwrap_or("Unknown status");
                        write_stdout(&format!(
                            "Listing collection `{display_path}': failed:\n{status} {}\n",
                            output::escape_terminal_controls(reason)
                        ))?;
                    }
                    Err(error) => write_stdout(&format!("{error}\n"))?,
                }
            }
            "get" | "resumeget" => {
                if let Some(remote_path) = arguments.first() {
                    let local_path = arguments.get(1).map(String::as_str);
                    self.download_remote_file(
                        remote_path,
                        local_path,
                        true,
                        false,
                        name == "resumeget",
                    )?;
                }
            }
            "open" => {
                if let Some(url) = arguments.first() {
                    self.open_url(url)?;
                }
            }
            "mkcol" | "delete" | "rmcol" => {
                self.execute_collection_commands(name, arguments)?;
            }
            "copy" | "move" => {
                self.execute_copy_move(name, arguments)?;
            }
            "rename" => {
                self.execute_rename(arguments)?;
            }
            "cat" | "less" => {
                if let Some(remote_path) = arguments.first() {
                    self.display_remote_content(name, remote_path)?;
                }
            }
            "mget" => self.execute_mget(arguments)?,
            "put" | "mput" => self.execute_upload_commands(name, arguments)?,
            "lock" | "unlock" | "discover" | "steal" | "showlocks" | "propnames" | "chexec"
            | "propget" | "propdel" | "propset" => {
                self.execute_properties_and_locks(name, arguments)?;
            }
            "search" => self.execute_search(arguments)?,
            "version" | "checkin" | "checkout" | "uncheckout" | "history" | "label" => {
                self.execute_versioning_commands(name, arguments)?;
            }
            _ => {}
        }
        Ok(LoopOutcome::Continue)
    }

    fn execute_versioning_commands(&mut self, name: &str, arguments: &[String]) -> io::Result<()> {
        let label_action = arguments.get(1).map_or("", String::as_str);
        if name == "label"
            && !["add", "remove", "set"]
                .iter()
                .any(|action| action.eq_ignore_ascii_case(label_action))
        {
            return write_stdout(&invalid_label_action_message(label_action));
        }

        let remote_path = arguments.first().map_or("", String::as_str);
        let current_path = self
            .session
            .as_ref()
            .ok_or_else(connection_unavailable)?
            .current_path()
            .to_owned();
        let uri_path = match resolve_remote_path(&current_path, remote_path, PathKind::Collection) {
            Ok(path) => path,
            Err(error) => {
                write_stdout(&format!("{error}\n"))?;
                return Ok(());
            }
        };
        let display_path = output::escape_terminal_controls(&native_uri_path(&uri_path));
        let (verb, method) = match name {
            "version" => ("Versioning", "VERSION-CONTROL"),
            "checkin" => ("Checking in", "CHECKIN"),
            "checkout" => ("Checking out", "CHECKOUT"),
            "uncheckout" => ("Cancelling check out of", "UNCHECKOUT"),
            "history" => ("Version history of", "REPORT"),
            "label" => ("Labelling", "LABEL"),
            _ => return Ok(()),
        };
        write_stdout(&format!("{verb} `{display_path}':"))?;

        let result = if name == "history" {
            self.session
                .as_mut()
                .ok_or_else(connection_unavailable)
                .and_then(|session| {
                    versioning::history(session, &uri_path, &mut self.terminal)
                        .map_err(|error| io::Error::other(error.to_string()))
                })
                .and_then(|entries| versioning::history_text(&entries).map_err(io::Error::other))
        } else if name == "label" {
            let session = self.session.as_mut().ok_or_else(connection_unavailable)?;
            versioning::request_label(
                session,
                &uri_path,
                label_action,
                arguments.get(2).map_or("", String::as_str),
                &mut self.terminal,
            )
            .map(|()| " succeeded.\n".to_owned())
            .map_err(|error| io::Error::other(error.to_string()))
        } else {
            let session = self.session.as_mut().ok_or_else(connection_unavailable)?;
            versioning::request_action(session, method, &uri_path, &mut self.terminal)
                .map(|()| " succeeded.\n".to_owned())
                .map_err(|error| io::Error::other(error.to_string()))
        };
        match result {
            Ok(text) => write_stdout(&text),
            Err(error) => write_stdout(&format!(" failed:\n{error}\n")),
        }
    }

    fn execute_properties_and_locks(&mut self, name: &str, arguments: &[String]) -> io::Result<()> {
        if name == "showlocks" {
            let session = self.session.as_ref().ok_or_else(connection_unavailable)?;
            if session.locks().is_empty() {
                return write_stdout("No owned locks.\n");
            }
            for lock in session.locks() {
                write_stdout(&output::lock_text(lock))?;
            }
            return Ok(());
        }

        let path = if name == "chexec" {
            arguments.get(1).map_or("", String::as_str)
        } else {
            arguments.first().map_or("", String::as_str)
        };
        let display_path = output::escape_terminal_controls(path);
        let current_path = self
            .session
            .as_ref()
            .ok_or_else(connection_unavailable)?
            .current_path()
            .to_owned();
        let uri_path = match resolve_remote_path(&current_path, path, PathKind::Resource) {
            Ok(path) => path,
            Err(error) => {
                write_stdout(&format!("{error}\n"))?;
                return Ok(());
            }
        };

        match name {
            "propnames" => self.execute_property_names(&uri_path, &display_path),
            "propget" => self.execute_property_get(
                &uri_path,
                &display_path,
                arguments.get(1).map(String::as_str),
            ),
            "propset" | "propdel" => {
                let value = if name == "propset" {
                    arguments.get(2).map(String::as_str)
                } else {
                    None
                };
                self.execute_property_patch(
                    name,
                    &uri_path,
                    &display_path,
                    arguments.get(1).map_or("", String::as_str),
                    value,
                )
            }
            "chexec" => self.execute_chexec(
                arguments.first().map_or("", String::as_str),
                &uri_path,
                &display_path,
            ),
            "lock" => self.execute_lock(&uri_path, &display_path),
            "unlock" => self.execute_unlock(path, &uri_path, &display_path),
            "discover" | "steal" => {
                self.execute_lock_discovery(name, path, &uri_path, &display_path)
            }
            _ => Ok(()),
        }
    }

    fn execute_search(&mut self, arguments: &[String]) -> io::Result<()> {
        let mut expanded_arguments = Vec::new();
        for argument in arguments {
            let (expanded, _, _) = self.expand_remote_argument(argument)?;
            expanded_arguments.extend(expanded);
        }
        let query = search::query_text(&expanded_arguments);
        write_stdout(&format!(
            "Using query: {}, ",
            output::escape_terminal_controls(&query)
        ))?;
        let current_path = self
            .session
            .as_ref()
            .ok_or_else(connection_unavailable)?
            .current_path()
            .to_owned();
        let depth = self.config.search_depth();
        let include_dead = self.config.search_all_enabled();
        let (ascending, descending) = self.config.search_order();
        let result = {
            let session = self.session.as_mut().ok_or_else(connection_unavailable)?;
            search::fetch(
                session,
                &current_path,
                search::SearchOptions {
                    query: &query,
                    depth,
                    include_dead_properties: include_dead,
                    ascending,
                    descending,
                },
                &mut self.terminal,
            )
        };
        let results = match result {
            Ok(results) => results,
            Err(error) => return write_stdout(&format!(" failed:\n{error}\n")),
        };
        #[cfg(feature = "readline")]
        {
            Self::display_search_results(&results)
        }
        #[cfg(not(feature = "readline"))]
        {
            let pager_exit_prompt = format!("dav:{current_path}> ");
            Self::display_search_results(&results, &mut self.terminal, &pager_exit_prompt)
        }
    }

    fn display_search_results(
        results: &[search::SearchResult],
        #[cfg(not(feature = "readline"))] terminal: &mut Terminal,
        #[cfg(not(feature = "readline"))] pager_exit_prompt: &str,
    ) -> io::Result<()> {
        #[cfg(not(feature = "readline"))]
        let mut show_pager_exit_prompt = false;
        for (index, result) in results.iter().enumerate() {
            let number = index.saturating_add(1);
            if index % 15 == 0 {
                write_stdout(&search::result_heading(results.len(), number))?;
            }
            write_stdout(&search::result_line(result, number))?;
            for property in &result.dead_properties {
                write_stdout(&search::dead_property_line(property))?;
            }
            if index % 15 == 14 {
                write_stdout("-- Enter to More, 'q' to QUIT --\n")?;
                let more = {
                    #[cfg(feature = "readline")]
                    {
                        Terminal::read_line_without_prompt()
                    }
                    #[cfg(not(feature = "readline"))]
                    {
                        terminal.read_line_without_prompt()
                    }
                };
                if more
                    .map_err(io::Error::other)?
                    .is_none_or(|line| line.starts_with('q'))
                {
                    #[cfg(not(feature = "readline"))]
                    {
                        show_pager_exit_prompt = true;
                    }
                    break;
                }
            }
        }
        write_stdout(" succeeded.\n")?;
        #[cfg(not(feature = "readline"))]
        if show_pager_exit_prompt {
            write_stdout(pager_exit_prompt)?;
        }
        Ok(())
    }

    fn execute_property_names(&mut self, uri_path: &str, display_path: &str) -> io::Result<()> {
        write_stdout(&format!("Fetching property names for {display_path}:"))?;
        let Some(session) = self.session.as_mut() else {
            return Err(connection_unavailable());
        };
        let result = properties::fetch(
            session,
            uri_path,
            &properties::PropertySelection::Names,
            &mut self.terminal,
        );
        match result {
            Ok(results) => {
                for property in results.iter().flat_map(|result| &result.properties) {
                    write_stdout(&format!(
                        "\n {}",
                        output::property_name(&property.namespace, &property.name)
                    ))?;
                }
                write_stdout("\n")
            }
            Err(error) => write_failure_status(&error, |status| {
                format!(" failed:\n{status} {}\n", status_reason(status))
            }),
        }
    }

    fn execute_property_get(
        &mut self,
        uri_path: &str,
        display_path: &str,
        name: Option<&str>,
    ) -> io::Result<()> {
        write_stdout(&format!("Fetching properties for `{display_path}':\n"))?;
        let namespace = self.config.property_namespace().map(str::to_owned);
        let selection = name.map_or(properties::PropertySelection::All, |name| {
            properties::PropertySelection::Named {
                namespace,
                name: name.to_owned(),
            }
        });
        let Some(session) = self.session.as_mut() else {
            return Err(connection_unavailable());
        };
        match properties::fetch(session, uri_path, &selection, &mut self.terminal) {
            Ok(results) => {
                if let Some(name) = name {
                    let namespace = self.config.property_namespace().unwrap_or("");
                    let property = results
                        .iter()
                        .flat_map(|result| &result.properties)
                        .find(|property| property.name == name && property.namespace == namespace);
                    match property {
                        Some(property)
                            if property
                                .status
                                .as_ref()
                                .is_some_and(|status| (200..300).contains(&status.code)) =>
                        {
                            let value = property.value.as_deref().unwrap_or("");
                            write_stdout(&format!(
                                "Value of {name} is: {}\n",
                                output::escape_terminal_controls(value)
                            ))
                        }
                        Some(property) if property.status.is_some() => {
                            let status = property
                                .status
                                .as_ref()
                                .ok_or_else(connection_unavailable)?;
                            write_stdout(&format!(
                                "Could not fetch property: {} {}\n",
                                status.code,
                                output::escape_terminal_controls(&status.reason)
                            ))
                        }
                        _ => write_stdout(&format!("Server did not return result for {name}\n")),
                    }
                } else {
                    for property in results.iter().flat_map(|result| &result.properties) {
                        let property_name =
                            output::property_name(&property.namespace, &property.name);
                        match property.status.as_ref() {
                            Some(status) if !(200..300).contains(&status.code) => {
                                write_stdout(&format!(
                                    "-- failed for {property_name}: {}\n",
                                    output::escape_terminal_controls(&status.reason)
                                ))?;
                            }
                            _ => {
                                let value = property.value.as_deref().unwrap_or("");
                                let value = value.trim_matches([' ', '\r', '\n', '\t']);
                                write_stdout(&format!(
                                    "• {property_name} = {}\n",
                                    output::escape_terminal_controls(value)
                                ))?;
                            }
                        }
                    }
                    Ok(())
                }
            }
            Err(error) => write_failure_status(&error, |status| {
                format!(
                    "Could not fetch property: {status} {}\n",
                    status_reason(status)
                )
            }),
        }
    }

    fn execute_property_patch(
        &mut self,
        name: &str,
        uri_path: &str,
        display_path: &str,
        property_name: &str,
        value: Option<&str>,
    ) -> io::Result<()> {
        let verb = if name == "propset" {
            "Setting property on"
        } else {
            "Deleting property on"
        };
        write_stdout(&format!("{verb} `{display_path}': "))?;
        let namespace = self.config.property_namespace().map(str::to_owned);
        let Some(session) = self.session.as_mut() else {
            return Err(connection_unavailable());
        };
        match properties::patch(
            session,
            uri_path,
            namespace.as_deref(),
            property_name,
            value,
            &mut self.terminal,
        ) {
            Ok(()) => write_stdout("succeeded.\n"),
            Err(error) => write_failure_status(&error, |status| {
                format!("failed:\n{status} {}\n", status_reason(status))
            }),
        }
    }

    fn execute_chexec(
        &mut self,
        value: &str,
        uri_path: &str,
        display_path: &str,
    ) -> io::Result<()> {
        if !matches!(value, "+" | "-") {
            return write_stdout(&format!(
                "Use:\n   chexec + {display_path}   to make the resource executable\nor chexec - {display_path}   to make the resource unexecutable\n"
            ));
        }
        write_stdout(&format!("Setting isexecutable `{display_path}': "))?;
        let Some(session) = self.session.as_mut() else {
            return Err(connection_unavailable());
        };
        let options = session.request("OPTIONS", uri_path, &[], &mut self.terminal);
        let response = match options {
            Ok(response) if (200..300).contains(&response.status) => response,
            Ok(response) => {
                return write_stdout(&format!(
                    "failed:\n{} {}\n",
                    response.status,
                    status_reason(response.status)
                ));
            }
            Err(error) => return write_stdout(&format!("failed:\n{error}\n")),
        };
        let supports_executable = response.header("DAV").is_some_and(|header| {
            header.split(',').any(|capability| {
                capability.trim().trim_matches(['<', '>']) == "http://apache.org/dav/propset/fs/1"
            })
        });
        if !supports_executable {
            return write_stdout(
                "failed:\nThe server does not support the 'isexecutable' property.\n",
            );
        }
        let executable_value = if value == "+" { "T" } else { "F" };
        match properties::patch(
            session,
            uri_path,
            Some("http://apache.org/dav/props/"),
            "executable",
            Some(executable_value),
            &mut self.terminal,
        ) {
            Ok(()) => write_stdout("succeeded.\n"),
            Err(error) => write_failure_status(&error, |status| {
                format!("failed:\n{status} {}\n", status_reason(status))
            }),
        }
    }

    fn execute_lock(&mut self, uri_path: &str, display_path: &str) -> io::Result<()> {
        let Some(session) = self.session.as_mut() else {
            return Err(connection_unavailable());
        };
        let resource = match resources::inspect_resource(session, uri_path, &mut self.terminal) {
            Ok(resource) => resource,
            Err(error) => {
                write_stdout(&format!("Locking `{display_path}': failed:\n{error}\n"))?;
                return Ok(());
            }
        };
        let is_collection = resource.as_ref().is_some_and(|item| item.is_collection);
        let lock_path = resource
            .as_ref()
            .filter(|item| item.is_collection)
            .map_or_else(|| uri_path.to_owned(), |item| item.href.clone());
        let verb = if is_collection {
            "Locking collection"
        } else {
            "Locking"
        };
        write_stdout(&format!("{verb} `{display_path}': "))?;
        let scope = self.config.lock_scope();
        let depth = self.config.lock_depth();
        let owner = self.config.lock_owner().map(str::to_owned);
        match locks::create(
            session,
            &lock_path,
            is_collection,
            scope,
            depth,
            owner.as_deref(),
            &mut self.terminal,
        ) {
            Ok(_) => write_stdout("succeeded.\n"),
            Err(error) => write_lock_failure(error),
        }
    }

    fn execute_unlock(
        &mut self,
        _path: &str,
        uri_path: &str,
        display_path: &str,
    ) -> io::Result<()> {
        let Some(session) = self.session.as_mut() else {
            return Err(connection_unavailable());
        };
        let stored = session
            .stored_lock(uri_path)
            .map_err(io::Error::other)?
            .is_some();
        let separator = if stored { " " } else { "" };
        write_stdout(&format!("Unlocking `{display_path}':{separator}"))?;
        io::stdout().flush()?;
        match locks::unlock(session, uri_path, &mut self.terminal) {
            Ok(true) if stored => write_stdout("succeeded.\n"),
            Ok(true) => write_unlock_prompt_result(),
            Ok(false) => Ok(()),
            Err(error) => write_lock_failure(error),
        }
    }

    fn execute_lock_discovery(
        &mut self,
        name: &str,
        _path: &str,
        uri_path: &str,
        display_path: &str,
    ) -> io::Result<()> {
        let verb = if name == "discover" {
            "Discovering locks on"
        } else {
            "Stealing locks on"
        };
        write_stdout(&format!("{verb} `{display_path}':"))?;
        let Some(session) = self.session.as_mut() else {
            return Err(connection_unavailable());
        };
        match locks::discover(session, uri_path, &mut self.terminal) {
            Ok(results) => {
                let mut found = false;
                for result in results {
                    if let Some((status, reason)) = result.status {
                        write_stdout(&format!(
                            "\nFailed on {}: {status} {}",
                            output::escape_terminal_controls(&result.href),
                            output::escape_terminal_controls(&reason)
                        ))?;
                    }
                    for mut lock in result.locks {
                        found = true;
                        if name == "steal" {
                            if reqwest::Url::parse(&lock.root).is_err() {
                                lock.root =
                                    session.url_for_path(&lock.root).map_err(io::Error::other)?;
                            }
                            write_stdout(&format!(
                                "\n{}: <{}>\n",
                                output::escape_terminal_controls(&lock.root),
                                output::escape_terminal_controls(&lock.token)
                            ))?;
                            session.add_lock(lock).map_err(io::Error::other)?;
                        } else {
                            write_stdout(&format!("\n{}", output::lock_text(&lock)))?;
                        }
                    }
                }
                if found {
                    Ok(())
                } else {
                    write_stdout(" no locks found.\n")
                }
            }
            Err(error) => write_lock_discovery_failure(error),
        }
    }

    fn execute_option(&mut self, name: &str, arguments: &[String]) -> io::Result<LoopOutcome> {
        match name {
            "set" => {
                if let Some(option) = arguments.first() {
                    let value = arguments.get(1).map(String::as_str);
                    let response = self.config.set_option(option, value);
                    Self::print_option_response(response)?;
                } else {
                    write_stdout(&self.config.options_text())?;
                }
            }
            "unset" => {
                if let Some(option) = arguments.first() {
                    let value = arguments.get(1).map(String::as_str);
                    let response = self.config.unset_option(option, value);
                    Self::print_option_response(response)?;
                }
            }
            "describe" => {
                if let Some(option) = arguments.first() {
                    let response = self.config.describe_option(option);
                    Self::print_option_response(response)?;
                }
            }
            _ => {}
        }
        Ok(LoopOutcome::Continue)
    }

    fn prepare_download_target(
        &mut self,
        remote_path: &str,
        uri_path: &str,
        requested_local_path: Option<&str>,
        resume: bool,
    ) -> io::Result<DownloadPreparation> {
        let mut local_name = match requested_local_path {
            Some(path) => path.to_owned(),
            None => match local_name_from_uri(uri_path) {
                Ok(Some(path)) => path,
                Ok(None) => {
                    return Ok(DownloadPreparation::Failed(
                        "Could not determine local filename.".to_owned(),
                    ));
                }
                Err(error) => {
                    return Ok(DownloadPreparation::Failed(format!(
                        "Could not decode remote filename: {error}"
                    )));
                }
            },
        };
        let mut local_path = PathBuf::from(&local_name);
        let resume_offset = if resume {
            let metadata = match fs::metadata(&local_path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    let display_name = output::escape_terminal_controls(&local_name);
                    return Ok(DownloadPreparation::Failed(format!(
                        "Cannot resume download to `{display_name}': {}",
                        io_error_message(&error)
                    )));
                }
            };
            if !metadata.is_file() {
                let display_name = output::escape_terminal_controls(&local_name);
                return Ok(DownloadPreparation::Failed(format!(
                    "Cannot resume download to `{display_name}' - not a regular file."
                )));
            }
            Some(metadata.len())
        } else {
            None
        };
        if !resume && fs::metadata(&local_path).is_ok() {
            let display_remote_path = output::escape_terminal_controls(remote_path);
            let prompt = format!("Enter local filename for `{display_remote_path}': ");
            local_name = match self.terminal.read_line(&prompt) {
                Ok(Some(name)) if !name.is_empty() => name,
                Ok(_) => return Ok(DownloadPreparation::Cancelled),
                Err(error) => return Err(io::Error::other(error)),
            };
            local_path = PathBuf::from(&local_name);
        }
        Ok(DownloadPreparation::Ready(DownloadTarget {
            local_name,
            local_path,
            resume_offset,
        }))
    }

    fn download_remote_file(
        &mut self,
        remote_path: &str,
        requested_local_path: Option<&str>,
        show_progress: bool,
        show_error_progress: bool,
        resume: bool,
    ) -> io::Result<()> {
        let Some(session) = self.session.as_ref() else {
            return Err(io::Error::other("connection is unavailable"));
        };
        let current_path = session.current_path();
        let resolved_path = resolve_remote_path(current_path, remote_path, PathKind::Resource);
        let uri_path = match resolved_path {
            Ok(path) => path,
            Err(error) => {
                write_stdout(&format!("{error}\n"))?;
                return Ok(());
            }
        };
        let target = match self.prepare_download_target(
            remote_path,
            &uri_path,
            requested_local_path,
            resume,
        )? {
            DownloadPreparation::Ready(target) => target,
            DownloadPreparation::Cancelled => {
                write_stdout("cancelled.\n")?;
                return Ok(());
            }
            DownloadPreparation::Failed(message) => {
                write_stdout(&format!("{message}\n"))?;
                return Ok(());
            }
        };
        let display_remote_path = output::escape_terminal_controls(remote_path);
        let display_local_name = output::escape_terminal_controls(&target.local_name);
        let mut message = String::from("Downloading `");
        message.push_str(&display_remote_path);
        message.push_str("' to `");
        message.push_str(&display_local_name);
        message.push_str(if show_progress { "':" } else { "':\n" });
        write_stdout(&message)?;

        let Some(session) = self.session.as_mut() else {
            return Err(io::Error::other("connection is unavailable"));
        };
        let terminal = &mut self.terminal;
        let result = if let Some(offset) = target.resume_offset {
            transfer::resume_download(session, &uri_path, &target.local_path, offset, terminal)
        } else {
            transfer::download(session, &uri_path, &target.local_path, terminal)
        };
        match result {
            Ok(summary) if summary.authentication_retries > 0 && show_progress => {
                write_stdout("Retrying [.. succeeded.\n")
            }
            Ok(summary) if summary.authentication_retries > 0 => {
                write_stdout("Retrying succeeded.\n")
            }
            Ok(summary) if show_progress && summary.bytes_written == 0 => {
                write_stdout(" [.] succeeded.\n")
            }
            Ok(_) if show_progress && io::stdin().is_terminal() => write_stdout("\n succeeded.\n"),
            Ok(_) if show_progress => write_stdout(" [.. succeeded.\n"),
            Ok(_) => write_stdout(" succeeded.\n"),
            Err(transfer::TransferError::HttpStatus {
                status,
                response_size,
                ..
            }) => {
                if show_error_progress && response_size > 0 {
                    write_stdout(&failed_transfer_progress(response_size))?;
                }
                let reason = reqwest::StatusCode::from_u16(status)
                    .ok()
                    .and_then(|status| status.canonical_reason())
                    .unwrap_or("Unknown status");
                let prefix = if show_progress {
                    "\n failed:"
                } else {
                    " failed:"
                };
                write_stdout(&format!("{prefix}\n{status} {reason}\n"))
            }
            Err(transfer::TransferError::Session(
                SessionError::AuthenticationRejected { .. }
                | SessionError::AuthenticationAborted { .. },
            )) => write_stdout("authentication failed.\n"),
            Err(transfer::TransferError::LocalFile(error)) => {
                write_stdout(&format!(" failed:\n{}\n", io_error_message(&error)))
            }
            Err(error) => {
                let prefix = if show_progress {
                    "\n failed:"
                } else {
                    " failed:"
                };
                write_stdout(&format!("{prefix}\n{error}\n"))
            }
        }
    }

    fn execute_upload_commands(&mut self, name: &str, arguments: &[String]) -> io::Result<()> {
        let current_path = self
            .session
            .as_ref()
            .map(|session| session.current_path().to_owned())
            .ok_or_else(connection_unavailable)?;

        let upload_count = if name == "put" { 1 } else { arguments.len() };
        for local_name in arguments.iter().take(upload_count).map(String::as_str) {
            let local_path = Path::new(local_name);
            let remote_name = if name == "put" {
                arguments.get(1).map(String::as_str)
            } else {
                None
            };
            let Some(default_remote_name) = local_path.file_name().and_then(|name| name.to_str())
            else {
                write_stdout("Could not determine remote filename.\n")?;
                continue;
            };
            let remote_path = match resolve_remote_path(
                &current_path,
                remote_name.unwrap_or(default_remote_name),
                PathKind::Resource,
            ) {
                Ok(path) => path,
                Err(error) => {
                    write_stdout(&format!("{error}\n"))?;
                    continue;
                }
            };
            let display_local_name = output::escape_terminal_controls(local_name);
            let lowercase_remote_path = lowercase_percent_escapes(&remote_path);
            let display_remote_path = output::escape_terminal_controls(&lowercase_remote_path);
            write_stdout(&format!(
                "Uploading {display_local_name} to `{display_remote_path}':"
            ))?;

            let Some(session) = &mut self.session else {
                return Err(connection_unavailable());
            };
            let terminal = &mut self.terminal;
            match transfer::upload(session, local_path, &remote_path, terminal) {
                Ok(summary) if summary.authentication_retries > 0 => {
                    write_stdout("Retrying: succeeded.\n")?;
                }
                Ok(summary) if io::stdin().is_terminal() => {
                    write_stdout(&upload_progress(summary.bytes_uploaded))?;
                    write_stdout(" succeeded.\n")?;
                }
                Ok(_) => write_stdout("\n succeeded.\n")?,
                Err(transfer::TransferError::HttpStatus { status, .. }) => {
                    let reason = reqwest::StatusCode::from_u16(status)
                        .ok()
                        .and_then(|status| status.canonical_reason())
                        .unwrap_or("Unknown status");
                    write_stdout(&format!("\n failed:\n{status} {reason}\n"))?;
                }
                Err(transfer::TransferError::LocalFile(error)) => {
                    write_stdout(&format!(
                        " Could not open file: {}\n",
                        io_error_message(&error)
                    ))?;
                }
                Err(transfer::TransferError::Session(
                    SessionError::AuthenticationRejected { .. }
                    | SessionError::AuthenticationAborted { .. },
                )) => write_stdout("\nauthentication failed.\n")?,
                Err(error) => write_stdout(&format!("\n failed:\n{error}\n"))?,
            }
        }
        Ok(())
    }

    fn execute_collection_commands(&mut self, name: &str, arguments: &[String]) -> io::Result<()> {
        let Some(session) = &mut self.session else {
            return Err(connection_unavailable());
        };
        let current_path = session.current_path().to_owned();
        let terminal = &mut self.terminal;

        for argument in arguments {
            let uri_path = match resolve_remote_path(&current_path, argument, PathKind::Resource) {
                Ok(path) => path,
                Err(error) => {
                    write_stdout(&format!("{error}\n"))?;
                    continue;
                }
            };
            let resource = if name == "mkcol" {
                None
            } else {
                match resources::inspect_resource(session, &uri_path, terminal) {
                    Ok(resource) => resource,
                    Err(error) => {
                        write_stdout(&format!("{error}\n"))?;
                        continue;
                    }
                }
            };
            let resource_is_collection = resource
                .as_ref()
                .is_some_and(|resource| resource.is_collection);
            let operation_path = resource
                .as_ref()
                .filter(|resource| resource.is_collection)
                .map_or(uri_path.as_str(), |resource| resource.href.as_str());
            let (verb, result) = match name {
                "mkcol" => (
                    "Creating",
                    resources::make_collection(session, &uri_path, terminal),
                ),
                "delete" if resource_is_collection => {
                    let display_path = native_uri_path(operation_path);
                    let display_argument = output::escape_terminal_controls(argument);
                    write_stdout(&format!(
                        "Deleting `{display_path}': is a collection resource.\n\
                         The `rm' command cannot be used to delete a collection.\n\
                         Use `rmcol {display_argument}' to delete this collection and ALL its contents.\n"
                    ))?;
                    continue;
                }
                "delete" => (
                    "Deleting",
                    resources::delete_resource(session, operation_path, terminal),
                ),
                "rmcol" if !resource_is_collection => {
                    let display_path = native_uri_path(&uri_path);
                    let display_argument = output::escape_terminal_controls(argument);
                    write_stdout(&format!(
                        "Deleting collection `{display_path}': is not a collection.\n\
                         The `rmcol' command can only be used to delete collections.\n\
                         Use `rm {display_argument}' to delete this resource.\n"
                    ))?;
                    continue;
                }
                "rmcol" => (
                    "Deleting collection",
                    resources::delete_resource(session, operation_path, terminal),
                ),
                _ => continue,
            };
            let display_path = if name == "mkcol" {
                output::escape_terminal_controls(argument)
            } else {
                native_uri_path(operation_path)
            };
            write_single_operation(verb, &display_path, result)?;
        }
        Ok(())
    }

    fn execute_copy_move(&mut self, name: &str, arguments: &[String]) -> io::Result<()> {
        let Some(session) = &mut self.session else {
            return Err(connection_unavailable());
        };
        let Some((destination_argument, source_arguments)) = arguments.split_last() else {
            return Ok(());
        };
        let current_path = session.current_path().to_owned();
        let destination_path =
            match resolve_remote_path(&current_path, destination_argument, PathKind::Resource) {
                Ok(path) => path,
                Err(error) => {
                    write_stdout(&format!("{error}\n"))?;
                    return Ok(());
                }
            };
        let terminal = &mut self.terminal;
        let destination_info =
            match resources::inspect_resource(session, &destination_path, terminal) {
                Ok(resource) => resource,
                Err(error) => {
                    write_stdout(&format!("{error}\n"))?;
                    return Ok(());
                }
            };
        let destination_is_collection = destination_info
            .as_ref()
            .is_some_and(|resource| resource.is_collection);
        let destination_uri = destination_info
            .as_ref()
            .filter(|resource| resource.is_collection)
            .map_or(destination_path, |resource| resource.href.clone());
        let mut operations = Vec::new();

        for source_argument in source_arguments {
            let source_path =
                match resolve_remote_path(&current_path, source_argument, PathKind::Resource) {
                    Ok(path) => path,
                    Err(error) => {
                        write_stdout(&format!("{error}\n"))?;
                        return Ok(());
                    }
                };
            let source_info = match resources::inspect_resource(session, &source_path, terminal) {
                Ok(resource) => resource,
                Err(error) => {
                    write_stdout(&format!("{error}\n"))?;
                    return Ok(());
                }
            };
            let source_is_collection = source_info
                .as_ref()
                .is_some_and(|resource| resource.is_collection);
            let source_uri = source_info
                .as_ref()
                .filter(|resource| resource.is_collection)
                .map_or(source_path, |resource| resource.href.clone());
            if source_uri == "/" {
                write_stdout(&format!("Error: Refusing to {name} the server root '/'\n"))?;
                return Ok(());
            }
            if source_is_collection && !destination_is_collection {
                let source_display = output::escape_terminal_controls(&source_uri);
                let destination_display = output::escape_terminal_controls(&destination_uri);
                write_stdout(&format!(
                    "Error: Refusing to {name} collection '{source_display}' to non-collection '{destination_display}'\n"
                ))?;
                return Ok(());
            }
            let target_uri = if destination_is_collection {
                let basename = source_uri
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or("");
                format!("{}{basename}", ensure_trailing_slash(&destination_uri))
            } else {
                destination_uri.clone()
            };
            operations.push((source_uri, target_uri));
        }

        let overwrite = self.config.overwrite_enabled();
        let verb = if name == "copy" { "Copying" } else { "Moving" };
        for (source, destination) in operations {
            let result = if name == "copy" {
                resources::copy_resource(session, &source, &destination, overwrite, terminal)
            } else {
                resources::move_resource(session, &source, &destination, overwrite, terminal)
            };
            write_pair_operation(verb, &source, &destination, result)?;
        }
        Ok(())
    }

    fn execute_rename(&mut self, arguments: &[String]) -> io::Result<()> {
        let Some(session) = &mut self.session else {
            return Err(connection_unavailable());
        };
        let (Some(source_argument), Some(destination_argument)) =
            (arguments.first(), arguments.get(1))
        else {
            return Ok(());
        };
        let current_path = session.current_path().to_owned();
        let source_path =
            match resolve_remote_path(&current_path, source_argument, PathKind::Resource) {
                Ok(path) => path,
                Err(error) => {
                    write_stdout(&format!("{error}\n"))?;
                    return Ok(());
                }
            };
        let terminal = &mut self.terminal;
        let source_info = match resources::inspect_resource(session, &source_path, terminal) {
            Ok(resource) => resource,
            Err(error) => {
                write_stdout(&format!("{error}\n"))?;
                return Ok(());
            }
        };
        let source_is_collection = source_info
            .as_ref()
            .is_some_and(|resource| resource.is_collection);
        let source_uri = source_info
            .as_ref()
            .filter(|resource| resource.is_collection)
            .map_or(source_path, |resource| resource.href.clone());
        let destination_uri =
            match resolve_remote_path(&current_path, destination_argument, PathKind::Resource) {
                Ok(path) => path,
                Err(error) => {
                    write_stdout(&format!("{error}\n"))?;
                    return Ok(());
                }
            };
        if !source_is_collection && destination_uri.ends_with('/') {
            let source_display = native_uri_path(&source_uri);
            let destination_display = native_uri_path(&destination_uri);
            write_stdout(&format!(
                "Renaming `{source_display}' to `{destination_display}': failed, source path is not a collection.\n"
            ))?;
            return Ok(());
        }
        let result =
            resources::move_resource(session, &source_uri, &destination_uri, false, terminal);
        write_pair_operation("Renaming", &source_uri, &destination_uri, result)
    }

    fn execute_echo(&mut self, arguments: &[String]) -> io::Result<()> {
        let mut text = String::new();
        for argument in arguments {
            let (expanded_arguments, _authentication_failed, _expansion_error) =
                self.expand_remote_argument(argument)?;
            for expanded_argument in expanded_arguments {
                text.push_str(&expanded_argument);
                text.push(' ');
            }
        }
        text.push('\n');
        write_stdout(&text)
    }

    fn execute_mget(&mut self, arguments: &[String]) -> io::Result<()> {
        for argument in arguments {
            let is_glob_pattern = has_glob_pattern(argument);
            let (expanded_paths, authentication_failed, expansion_error) =
                self.expand_remote_argument(argument)?;
            for remote_path in expanded_paths {
                if remote_path.ends_with('/') {
                    let display_path = output::escape_terminal_controls(&remote_path);
                    let display_path = if is_glob_pattern {
                        format!("{display_path}/")
                    } else {
                        display_path
                    };
                    write_stdout(&format!(
                        "Downloading `{display_path}' to `': failed:\nNo such file or directory\n"
                    ))?;
                } else {
                    self.download_remote_file(
                        &remote_path,
                        None,
                        authentication_failed,
                        expansion_error,
                        false,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn expand_remote_argument(&mut self, pattern: &str) -> io::Result<(Vec<String>, bool, bool)> {
        if !has_glob_pattern(pattern) || self.session.is_none() {
            return Ok((vec![pattern.to_owned()], false, false));
        }

        let signal_id = signal_hook::flag::register(
            signal_hook::consts::SIGINT,
            Arc::new(AtomicBool::new(false)),
        )
        .map_err(io::Error::other)?;
        self.terminal.suppress_sigint(true);
        let marker_result =
            output::write_stdout("[Matching... ").and_then(|()| io::stdout().flush());
        if let Err(error) = marker_result {
            self.terminal.suppress_sigint(false);
            signal_hook::low_level::unregister(signal_id);
            return Err(error);
        }
        let Some(session) = &mut self.session else {
            self.terminal.suppress_sigint(false);
            signal_hook::low_level::unregister(signal_id);
            return Ok((vec![pattern.to_owned()], false, false));
        };
        let expansion = glob::expand_remote_glob(session, pattern, &mut self.terminal);
        self.terminal.suppress_sigint(false);
        signal_hook::low_level::unregister(signal_id);

        let matching_message = match expansion.error.as_deref() {
            Some(error) => format!("{error}\n no matches.]\n"),
            None if expansion.matches.is_empty() => "no matches.]\n".to_owned(),
            None if expansion.matches.len() == 1 => "1 match.]\n".to_owned(),
            None => format!("{} matches.]\n", expansion.matches.len()),
        };
        write_stdout(&matching_message)?;
        let authentication_failed = expansion
            .error
            .as_deref()
            .is_some_and(|error| error.contains("Permission denied"));
        let expansion_error = expansion.error.is_some() && !authentication_failed;
        if expansion.matches.is_empty() {
            Ok((
                vec![pattern.to_owned()],
                authentication_failed,
                expansion_error,
            ))
        } else {
            Ok((expansion.matches, false, false))
        }
    }

    #[cfg(feature = "readline")]
    fn refresh_remote_completions(&mut self) {
        let Some(session) = &mut self.session else {
            self.terminal.set_remote_completions(Vec::new());
            return;
        };
        let current_path = session.current_path().to_owned();
        let terminal = &mut self.terminal;
        let mut candidates = Vec::new();
        if current_path != "/" {
            candidates.push("../".to_owned());
        }
        if let Ok(listing) = resources::list_collection(session, None, terminal) {
            for resource in listing.resources {
                let Some(relative_href) = resource.href.strip_prefix(&listing.path) else {
                    continue;
                };
                let encoded_name = relative_href.trim_end_matches('/');
                if encoded_name.is_empty() || encoded_name.contains('/') {
                    continue;
                }
                let name = native_path_from_uri(encoded_name);
                let mut candidate = name.clone();
                if resource.is_collection {
                    candidate.push('/');
                }
                candidates.push(candidate);
                if !resource.is_collection {
                    continue;
                }
                if let Ok(nested_listing) =
                    resources::list_collection(session, Some(&name), terminal)
                {
                    for nested_resource in nested_listing.resources {
                        let Some(nested_href) =
                            nested_resource.href.strip_prefix(&nested_listing.path)
                        else {
                            continue;
                        };
                        let nested_name = nested_href.trim_end_matches('/');
                        if nested_name.is_empty() || nested_name.contains('/') {
                            continue;
                        }
                        let nested_name = native_path_from_uri(nested_name);
                        let mut nested_candidate = format!("{name}/{nested_name}");
                        if nested_resource.is_collection {
                            nested_candidate.push('/');
                        }
                        candidates.push(nested_candidate);
                    }
                }
            }
        }
        self.terminal.set_remote_completions(candidates);
    }

    fn display_remote_content(&mut self, command: &str, remote_path: &str) -> io::Result<()> {
        let Some(session) = &mut self.session else {
            return Err(connection_unavailable());
        };
        let uri_path =
            match resolve_remote_path(session.current_path(), remote_path, PathKind::Resource) {
                Ok(path) => path,
                Err(error) => {
                    write_stdout(&format!("{error}\n"))?;
                    return Ok(());
                }
            };
        if command == "less" {
            let display_path = output::escape_terminal_controls(remote_path);
            write_stdout(&format!("Displaying `{display_path}':\n"))?;
        }
        let response = session.request("GET", &uri_path, &[], &mut self.terminal);
        match response {
            Ok(response) if (200..300).contains(&response.status) => {
                if command == "cat" {
                    io::stdout().write_all(&response.body)?;
                }
            }
            Ok(response) => {
                let reason = reqwest::StatusCode::from_u16(response.status)
                    .ok()
                    .and_then(|status| status.canonical_reason())
                    .unwrap_or("Unknown status");
                if command == "less" {
                    write_stdout(&format!(" failed:\n{} {reason}\n", response.status))?;
                } else {
                    let display_path = output::escape_terminal_controls(remote_path);
                    write_stdout(&format!(
                        "Fetching `{display_path}': failed:\n{} {reason}\n",
                        response.status
                    ))?;
                }
            }
            Err(error) => {
                if command == "less" {
                    write_stdout(&format!(" failed:\n{error}\n"))?;
                } else {
                    let display_path = output::escape_terminal_controls(remote_path);
                    write_stdout(&format!("Fetching `{display_path}': failed:\n{error}\n"))?;
                }
            }
        }
        Ok(())
    }

    fn open_url(&mut self, url: &str) -> io::Result<()> {
        if let Some(error) = url_error(url) {
            write_stdout(&error)?;
            return Ok(());
        }
        self.close_connection()?;
        let connection_options = self.config.connection_options(url.to_owned());
        match DavSession::connect(&connection_options, &mut self.terminal) {
            Ok(session) => {
                self.session = Some(session);
                #[cfg(feature = "readline")]
                self.refresh_remote_completions();
            }
            Err(error) => Self::print_session_error(&error)?,
        }
        Ok(())
    }

    fn close_connection(&mut self) -> io::Result<()> {
        if let Some(session) = self.session.take() {
            write_stdout(&session.close_message())?;
        }
        Ok(())
    }

    fn print_session_error(error: &SessionError) -> io::Result<()> {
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

fn upload_progress(bytes_uploaded: u64) -> String {
    let empty_bar = " ".repeat(30);
    let completed_bar = "=".repeat(29);
    format!(
        "\n\rProgress: [{empty_bar}]   0.0% of {bytes_uploaded} bytes\rProgress: [{completed_bar}>] 100.0% of {bytes_uploaded} bytes"
    )
}

fn failed_transfer_progress(response_size: u64) -> String {
    let empty_bar = " ".repeat(30);
    let complete_bar = format!("{}>", "=".repeat(29));
    format!(
        "\rProgress: [{empty_bar}]   0.0% of {response_size} bytes\r\
         Progress: [{complete_bar}] 100.0% of {response_size} bytes"
    )
}

fn has_glob_pattern(value: &str) -> bool {
    value
        .chars()
        .any(|character| matches!(character, '*' | '?' | '['))
}

fn write_single_operation(
    verb: &str,
    display_path: &str,
    result: Result<(), resources::ResourceError>,
) -> io::Result<()> {
    write_stdout(&format!("{verb} `{display_path}': "))?;
    write_operation_result(result)
}

fn write_pair_operation(
    verb: &str,
    source: &str,
    destination: &str,
    result: Result<(), resources::ResourceError>,
) -> io::Result<()> {
    let source = native_uri_path(source);
    let destination = native_uri_path(destination);
    write_stdout(&format!("{verb} `{source}' to `{destination}': "))?;
    write_operation_result(result)
}

trait HttpStatusError {
    fn http_status(&self) -> Option<u16>;
}

impl HttpStatusError for properties::PropertyError {
    fn http_status(&self) -> Option<u16> {
        match self {
            Self::HttpStatus(status) => Some(*status),
            _ => None,
        }
    }
}

impl HttpStatusError for locks::LockError {
    fn http_status(&self) -> Option<u16> {
        match self {
            Self::HttpStatus(status) => Some(*status),
            _ => None,
        }
    }
}

fn write_failure_status<E: Display + HttpStatusError>(
    error: &E,
    format_http: impl FnOnce(u16) -> String,
) -> io::Result<()> {
    match error.http_status() {
        Some(status) => write_stdout(&format_http(status)),
        None => write_stdout(&format!("failed:\n{error}\n")),
    }
}

fn write_lock_failure(error: locks::LockError) -> io::Result<()> {
    match error {
        locks::LockError::HttpStatus(status) => {
            write_stdout(&format!("failed:\n{status} {}\n", status_reason(status)))
        }
        locks::LockError::Redirect(url) => write_stdout(&format!(
            "redirect to {}\n",
            output::escape_terminal_controls(&url)
        )),
        error => write_stdout(&format!("failed:\n{error}\n")),
    }
}

fn write_unlock_prompt_result() -> io::Result<()> {
    #[cfg(feature = "readline")]
    {
        write_stdout("\r succeeded.\n")
    }
    #[cfg(not(feature = "readline"))]
    {
        write_stdout(" succeeded.\n")
    }
}

fn write_lock_discovery_failure(error: locks::LockError) -> io::Result<()> {
    match error {
        locks::LockError::HttpStatus(status) => {
            write_stdout(&format!(" failed:\n{status} {}\n", status_reason(status)))
        }
        locks::LockError::Redirect(url) => write_stdout(&format!(
            " redirect to {}\n",
            output::escape_terminal_controls(&url)
        )),
        error => write_stdout(&format!(" failed:\n{error}\n")),
    }
}

fn status_reason(status: u16) -> &'static str {
    reqwest::StatusCode::from_u16(status)
        .ok()
        .and_then(|status| status.canonical_reason())
        .unwrap_or("Unknown status")
}

fn write_operation_result(result: Result<(), resources::ResourceError>) -> io::Result<()> {
    match result {
        Ok(()) => write_stdout("succeeded.\n"),
        Err(resources::ResourceError::OperationStatus(status)) => {
            let reason = reqwest::StatusCode::from_u16(status)
                .ok()
                .and_then(|status| status.canonical_reason())
                .unwrap_or("Unknown status");
            write_stdout(&format!("failed:\n{status} {reason}\n"))
        }
        Err(error) => write_stdout(&format!("failed:\n{error}\n")),
    }
}

fn lowercase_percent_escapes(value: &str) -> String {
    #[derive(Clone, Copy)]
    enum EscapeState {
        Normal,
        FirstDigit,
        SecondDigit,
    }

    let mut state = EscapeState::Normal;
    value
        .chars()
        .map(|character| match state {
            EscapeState::Normal if character == '%' => {
                state = EscapeState::FirstDigit;
                character
            }
            EscapeState::Normal => character,
            EscapeState::FirstDigit => {
                state = EscapeState::SecondDigit;
                character.to_ascii_lowercase()
            }
            EscapeState::SecondDigit => {
                state = EscapeState::Normal;
                character.to_ascii_lowercase()
            }
        })
        .collect()
}

fn native_uri_path(uri_path: &str) -> String {
    output::escape_terminal_controls(&native_path_from_uri(uri_path))
}

fn ensure_trailing_slash(path: &str) -> String {
    if path.ends_with('/') {
        path.to_owned()
    } else {
        format!("{path}/")
    }
}

fn connection_unavailable() -> io::Error {
    io::Error::other("connection is unavailable")
}

fn config_environment(home: PathBuf) -> ConfigEnvironment {
    ConfigEnvironment {
        home,
        user: env::var("USER").ok(),
        hostname: env::var("HOSTNAME").ok(),
        utf8_default: locale_uses_utf8(),
    }
}

#[derive(Debug)]
enum LocalNameError {
    InvalidEncoding(std::str::Utf8Error),
    UnsafeComponent,
}

type LocalNameResult = Result<Option<String>, LocalNameError>;

impl std::fmt::Display for LocalNameError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidEncoding(error) => write!(formatter, "{error}"),
            Self::UnsafeComponent => formatter.write_str(concat!(
                "remote filename is not a safe ",
                "local path component"
            )),
        }
    }
}

impl std::error::Error for LocalNameError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidEncoding(error) => Some(error),
            Self::UnsafeComponent => None,
        }
    }
}

fn local_name_from_uri(uri_path: &str) -> LocalNameResult {
    let Some(name) = uri_path.trim_end_matches('/').rsplit('/').next() else {
        return Ok(None);
    };
    if name.is_empty() {
        return Ok(None);
    }
    let name = percent_decode_str(name)
        .decode_utf8()
        .map_err(LocalNameError::InvalidEncoding)?
        .into_owned();
    let unsafe_component =
        name.contains('/') || name.contains('\\') || matches!(name.as_str(), "." | "..");
    if unsafe_component {
        return Err(LocalNameError::UnsafeComponent);
    }
    #[cfg(windows)]
    if is_windows_unsafe_filename(&name) {
        return Err(LocalNameError::UnsafeComponent);
    }
    Ok(Some(name))
}

#[cfg(any(windows, test))]
fn is_windows_unsafe_filename(name: &str) -> bool {
    if name.contains(':') {
        return true;
    }
    let without_trailing_dots_or_spaces = name.trim_end_matches([' ', '.']);
    if without_trailing_dots_or_spaces != name {
        return true;
    }
    let base_name = without_trailing_dots_or_spaces
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches([' ', '.'])
        .to_ascii_uppercase();
    if matches!(
        base_name.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let reserved_suffixes = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "¹", "²", "³"];
    ["COM", "LPT"].into_iter().any(|prefix| {
        base_name
            .strip_prefix(prefix)
            .is_some_and(|suffix| reserved_suffixes.contains(&suffix))
    })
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

fn invalid_label_action_message(action: &str) -> String {
    format!(
        "Invalid action `{}' given.\n",
        output::escape_terminal_controls(action)
    )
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
    let display_url = output::escape_terminal_controls(url);
    let Ok(parsed) = Url::parse(url) else {
        return Some(format!("Could not parse URL `{display_url}'\n"));
    };
    if parsed.host_str().is_none() {
        return Some(format!("Could not parse URL `{display_url}'\n"));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Some(format!(
            "User info must not be used in URL `{display_url}'\n"
        ));
    }
    if !matches!(parsed.scheme(), "http" | "https") {
        let scheme = url
            .split_once("://")
            .map_or(parsed.scheme(), |(scheme, _)| scheme);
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

#[cfg(test)]
mod tests {
    use super::{
        invalid_label_action_message, is_windows_unsafe_filename, local_name_from_uri,
        lowercase_percent_escapes, url_error,
    };

    #[test]
    fn invalid_label_action_message_escapes_terminal_controls() {
        let message = invalid_label_action_message("invalid\u{1b}[2J");

        assert_eq!("Invalid action `invalid\\u{1b}[2J' given.\n", message);
    }

    #[test]
    fn percent_escapes_use_lowercase_hex_for_uri_output() {
        assert_eq!(
            lowercase_percent_escapes("/collection/name%20%E2%98%83"),
            "/collection/name%20%e2%98%83"
        );
    }

    #[test]
    fn rejects_a_download_name_with_a_decoded_parent_path() {
        let result = local_name_from_uri("/collection/%2e%2e%2foutside.txt");

        assert!(result.is_err());
    }

    #[test]
    fn rejects_a_download_name_with_a_decoded_windows_separator() {
        let result = local_name_from_uri("/collection/%5c..%5coutside.txt");

        assert!(result.is_err());
    }

    #[test]
    fn rejects_encoded_dot_path_components_in_download_names() {
        assert!(
            ["/collection/%2e", "/collection/%2e%2e",]
                .into_iter()
                .all(|path| local_name_from_uri(path).is_err())
        );
    }

    #[test]
    fn escapes_terminal_controls_in_derived_download_names() {
        assert!(matches!(
            local_name_from_uri("/collection/name%1b[31m.txt"),
            Ok(Some(name))
                if crate::output::escape_terminal_controls(&name)
                    == "name\\u{1b}[31m.txt"
        ));
    }

    #[test]
    fn rejects_windows_drive_and_alternate_stream_names() {
        assert!(is_windows_unsafe_filename("C:outside.txt"));
        assert!(is_windows_unsafe_filename("file.txt:stream"));
    }

    #[test]
    fn rejects_windows_device_names_and_aliases() {
        for name in ["NUL", "NUL.txt", "aux.log", "COM1", "LPT9", "COM¹.txt"] {
            assert!(is_windows_unsafe_filename(name));
        }
    }

    #[test]
    fn accepts_ordinary_windows_filename_components() {
        assert!(!is_windows_unsafe_filename("report.txt"));
        assert!(!is_windows_unsafe_filename("photo-01.dat"));
    }

    #[cfg(windows)]
    #[test]
    fn rejects_windows_unsafe_download_names() {
        for uri_path in [
            "/collection/C%3Aoutside.txt",
            "/collection/NUL.txt",
            "/collection/report.txt%3Astream",
        ] {
            assert!(local_name_from_uri(uri_path).is_err());
        }
    }

    #[test]
    fn rejects_a_url_with_an_invalid_port() {
        assert_eq!(
            url_error("http://127.0.0.1:99999/"),
            Some("Could not parse URL `http://127.0.0.1:99999/'\n".to_owned())
        );
    }

    #[test]
    fn url_errors_escape_terminal_controls_and_bidi_markers() {
        assert!(matches!(
            url_error("http://user@host/\u{1b}[2J\u{202e}"),
            Some(message)
                if !message.as_bytes().contains(&0x1b)
                    && !message.contains('\u{202e}')
                    && message.contains(
                        "http://user@host/\\u{1b}[2J\\u{202e}"
                    )
        ));
    }

    #[test]
    fn reports_unsupported_url_schemes() {
        assert_eq!(
            url_error("ftp://127.0.0.1/"),
            Some("URL scheme 'ftp' not supported.\n".to_owned())
        );
    }
}
