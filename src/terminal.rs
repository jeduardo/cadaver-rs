use std::{
    error::Error,
    ffi::c_int,
    fmt::{self, Display, Formatter},
    io::{self, BufRead, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[cfg(not(feature = "readline"))]
use std::collections::VecDeque;

#[cfg(all(not(feature = "readline"), unix))]
use std::{
    sync::mpsc::{self, Receiver},
    thread,
};

#[cfg(all(not(feature = "readline"), unix))]
use signal_hook::iterator::Signals;

#[cfg(feature = "readline")]
use std::sync::Mutex;

#[cfg(feature = "readline")]
use rustyline::{
    Context, Editor, Helper,
    completion::{Completer, FilenameCompleter},
    config::{CompletionType, Config},
    error::ReadlineError,
    highlight::Highlighter,
    hint::Hinter,
    history::DefaultHistory,
    validate::Validator,
};
use std::io::IsTerminal;
use zeroize::Zeroizing;

#[cfg(all(not(feature = "readline"), unix))]
use signal_hook::consts::signal::{SIGABRT, SIGINT, SIGQUIT, SIGTERM};
#[cfg(all(not(feature = "readline"), unix))]
const TERMINAL_SIGNALS: &[c_int] = &[SIGINT, SIGTERM, SIGABRT, SIGQUIT];

#[cfg(feature = "readline")]
pub struct Terminal {
    editor: Editor<CompletionHelper, DefaultHistory>,
    suppress_sigint: Arc<AtomicBool>,
    remote_candidates: Arc<Mutex<Vec<String>>>,
}

#[cfg(all(not(feature = "readline"), unix))]
pub struct Terminal {
    input_events: Option<Receiver<InputEvent>>,
    pending_input_lines: VecDeque<Zeroizing<String>>,
    suppress_sigint: Arc<AtomicBool>,
}

#[cfg(all(not(feature = "readline"), not(unix)))]
pub struct Terminal {
    pending_input_lines: VecDeque<Zeroizing<String>>,
    suppress_sigint: Arc<AtomicBool>,
}

#[cfg(feature = "readline")]
struct CompletionHelper {
    filename_completer: FilenameCompleter,
    remote_candidates: Arc<Mutex<Vec<String>>>,
}

#[cfg(feature = "readline")]
impl CompletionHelper {
    fn new(remote_candidates: Arc<Mutex<Vec<String>>>) -> Self {
        Self {
            filename_completer: FilenameCompleter::new(),
            remote_candidates,
        }
    }
}

#[cfg(feature = "readline")]
impl Completer for CompletionHelper {
    type Candidate = String;

    fn complete(
        &self,
        line: &str,
        position: usize,
        context: &Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Self::Candidate>)> {
        let Some(line_before_cursor) = line.get(..position) else {
            return Ok((0, Vec::new()));
        };
        let token_start = if let Some(index) = line_before_cursor.rfind([' ', '\t']) {
            index.saturating_add(1)
        } else {
            0
        };
        let Some(partial) = line_before_cursor.get(token_start..) else {
            return Ok((0, Vec::new()));
        };
        let command_name = line_before_cursor.split_whitespace().next();

        if token_start == 0 {
            return Ok((
                token_start,
                crate::command::completion_names()
                    .iter()
                    .filter(|name| name.starts_with(partial))
                    .map(|name| (*name).to_owned())
                    .collect(),
            ));
        }
        if matches!(command_name, Some("help" | "lls" | "lcd")) {
            let (start, candidates) = self.filename_completer.complete(line, position, context)?;
            return Ok((
                start,
                candidates
                    .into_iter()
                    .map(|candidate| candidate.replacement)
                    .collect(),
            ));
        }
        if !matches!(
            command_name,
            Some(
                "cd" | "ls"
                    | "get"
                    | "resumeget"
                    | "mget"
                    | "delete"
                    | "rmcol"
                    | "copy"
                    | "move"
                    | "rename"
                    | "cat"
                    | "less"
            )
        ) {
            return Ok((token_start, Vec::new()));
        }

        let remote_candidates = self
            .remote_candidates
            .lock()
            .map_err(|error| ReadlineError::Io(io::Error::other(error.to_string())))?;
        Ok((
            token_start,
            remote_candidates
                .iter()
                .filter(|candidate| {
                    candidate.starts_with(partial)
                        && candidate.as_str() != partial
                        && (candidate.as_str() != "../" || partial.starts_with("../"))
                })
                .cloned()
                .collect(),
        ))
    }
}

#[cfg(feature = "readline")]
impl Hinter for CompletionHelper {
    type Hint = String;

    fn hint(&self, _line: &str, _position: usize, _context: &Context<'_>) -> Option<Self::Hint> {
        None
    }
}

#[cfg(feature = "readline")]
impl Highlighter for CompletionHelper {}

#[cfg(feature = "readline")]
impl Validator for CompletionHelper {}

#[cfg(feature = "readline")]
impl Helper for CompletionHelper {}

#[derive(Debug)]
#[non_exhaustive]
#[must_use]
pub enum TerminalError {
    Io(io::Error),
    Signal(c_int),
    Readline(String),
    InputClosed,
}

impl Display for TerminalError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => Display::fmt(error, formatter),
            Self::Signal(signal) => write!(formatter, "signal {signal}"),
            Self::Readline(error) => formatter.write_str(error),
            Self::InputClosed => formatter.write_str("terminal input stopped"),
        }
    }
}

impl From<io::Error> for TerminalError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl Error for TerminalError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Signal(_) | Self::Readline(_) | Self::InputClosed => None,
        }
    }
}

#[doc = concat!(
    "Reads username, password, and certificate prompts.\n\n# Errors\n",
    "Returns `TerminalError` when terminal input fails."
)]
pub trait CredentialPrompter {
    #[doc = concat!(
        "Prompts for a username.\n\n# Errors\n",
        "Returns `TerminalError` if input fails."
    )]
    fn prompt_username(&mut self, prompt: &str) -> Result<Option<String>, TerminalError>;
    #[doc = concat!(
        "Prompts for a password.\n\n# Errors\n",
        "Returns `TerminalError` if input fails."
    )]
    fn prompt_password(&mut self, prompt: &str) -> Result<Option<String>, TerminalError>;
    #[doc = concat!(
        "Asks whether to accept a certificate.\n\n# Errors\n",
        "Returns `TerminalError` if input fails."
    )]
    fn confirm_certificate(&mut self, prompt: &str) -> Result<bool, TerminalError>;
    #[doc = concat!("Displays a message.\n\n# Errors\n", "Returns `TerminalError` if terminal output fails.")]
    fn display_message(&mut self, message: &str) -> Result<(), TerminalError>;
}

impl Terminal {
    #[doc = concat!(
        "Creates a terminal input handler.\n\n# Errors\n",
        "Returns `TerminalError` if signal or line-editor setup fails."
    )]
    pub fn new() -> Result<Self, TerminalError> {
        #[cfg(feature = "readline")]
        {
            let remote_candidates = Arc::new(Mutex::new(Vec::new()));
            let config = Config::builder()
                .completion_type(CompletionType::List)
                .build();
            let mut editor = Editor::<CompletionHelper, DefaultHistory>::with_config(config)
                .map_err(readline_error)?;
            editor.set_helper(Some(CompletionHelper::new(remote_candidates.clone())));
            Ok(Self {
                editor,
                suppress_sigint: Arc::new(AtomicBool::new(false)),
                remote_candidates,
            })
        }

        #[cfg(all(not(feature = "readline"), unix))]
        {
            let suppress_sigint = Arc::new(AtomicBool::new(false));
            let input_events = match spawn_plain_input(suppress_sigint.clone()) {
                Ok(input_events) => Some(input_events),
                Err(TerminalError::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => None,
                Err(error) => return Err(error),
            };
            Ok(Self {
                input_events,
                pending_input_lines: VecDeque::new(),
                suppress_sigint,
            })
        }

        #[cfg(all(not(feature = "readline"), not(unix)))]
        {
            Ok(Self {
                pending_input_lines: VecDeque::new(),
                suppress_sigint: Arc::new(AtomicBool::new(false)),
            })
        }
    }

    #[doc = "Suppresses or restores terminal Ctrl-C events."]
    pub fn suppress_sigint(&self, suppress: bool) {
        self.suppress_sigint.store(suppress, Ordering::Relaxed);
    }

    #[cfg(feature = "readline")]
    pub fn set_remote_completions(&self, candidates: Vec<String>) {
        if let Ok(mut remote_candidates) = self.remote_candidates.lock() {
            *remote_candidates = candidates;
        }
    }

    #[doc = concat!(
        "Reads one line, returning `None` at end of input.\n\n# Errors\n",
        "Returns `TerminalError` for input, signal, or line-editor failures."
    )]
    pub fn read_line(&mut self, prompt: &str) -> Result<Option<String>, TerminalError> {
        #[cfg(feature = "readline")]
        {
            if !io::stdin().is_terminal() {
                let Some(line) = read_plain_line(prompt)? else {
                    return Ok(None);
                };
                write_prompt(&format!("{line}\n"))?;
                return Ok(Some(line));
            }
            match self.editor.readline(prompt) {
                Ok(line) => {
                    if !line.is_empty() {
                        self.editor
                            .add_history_entry(line.as_str())
                            .map_err(readline_error)?;
                    }
                    Ok(Some(line))
                }
                Err(ReadlineError::Eof) => Ok(None),
                Err(ReadlineError::Interrupted) => {
                    Err(TerminalError::Signal(signal_hook::consts::signal::SIGINT))
                }
                Err(ReadlineError::Signal(signal)) => Err(readline_signal(signal)),
                Err(error) => Err(readline_error(error)),
            }
        }

        #[cfg(all(not(feature = "readline"), unix))]
        {
            if self.input_events.is_none() {
                return read_plain_line(prompt);
            }
            write_prompt(prompt)?;
            if let Some(line) = self.pending_input_lines.pop_front() {
                return Ok(Some(take_input_line(line)));
            }
            match self
                .input_events
                .as_ref()
                .ok_or(TerminalError::InputClosed)?
                .recv()
                .map_err(|_| TerminalError::InputClosed)?
            {
                InputEvent::Line(line) => Ok(Some(take_input_line(line))),
                InputEvent::Eof => Ok(None),
                InputEvent::Signal(signal) => Err(TerminalError::Signal(signal)),
                InputEvent::Error(error) => Err(TerminalError::Io(error)),
            }
        }

        #[cfg(all(not(feature = "readline"), not(unix)))]
        {
            if let Some(line) = self.pending_input_lines.pop_front() {
                write_prompt(prompt)?;
                return Ok(Some(take_input_line(line)));
            }
            read_plain_line(prompt)
        }
    }

    /// Reads a prompted line without starting the line editor.
    #[doc = "# Errors\nReturns `TerminalError` when input or output fails."]
    pub fn read_line_without_editor(
        &mut self,
        prompt: &str,
    ) -> Result<Option<String>, TerminalError> {
        #[cfg(feature = "readline")]
        {
            write_prompt("\u{1b}[?2004h")?;
            let result = read_plain_line(prompt);
            write_prompt("\u{1b}[?2004l")?;
            if !prompt.is_empty() {
                write_prompt("\r")?;
            }
            result
        }

        #[cfg(not(feature = "readline"))]
        {
            self.read_line(prompt)
        }
    }

    #[cfg(feature = "readline")]
    pub(crate) fn read_line_without_prompt() -> Result<Option<String>, TerminalError> {
        read_plain_input()
    }

    #[cfg(not(feature = "readline"))]
    pub(crate) fn read_line_without_prompt(&mut self) -> Result<Option<String>, TerminalError> {
        #[cfg(unix)]
        {
            if let Some(line) = self.pending_input_lines.pop_front() {
                return Ok(Some(take_input_line(line)));
            }
            let Some(input_events) = &self.input_events else {
                return read_plain_input();
            };
            match input_events
                .recv()
                .map_err(|_| TerminalError::InputClosed)?
            {
                InputEvent::Line(line) => Ok(Some(take_input_line(line))),
                InputEvent::Eof => Ok(None),
                InputEvent::Signal(signal) => Err(TerminalError::Signal(signal)),
                InputEvent::Error(error) => Err(TerminalError::Io(error)),
            }
        }

        #[cfg(all(not(feature = "readline"), not(unix)))]
        {
            read_plain_input()
        }
    }
}

impl CredentialPrompter for Terminal {
    fn prompt_username(&mut self, prompt: &str) -> Result<Option<String>, TerminalError> {
        #[cfg(feature = "readline")]
        {
            read_plain_line(prompt)
        }

        #[cfg(not(feature = "readline"))]
        {
            let username = self.read_line(prompt)?;
            if let Some(username) = &username
                && username.len() >= 256
            {
                let remainder = username.as_bytes().get(256..).ok_or_else(|| {
                    TerminalError::Io(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "username input exceeds the authentication buffer",
                    ))
                })?;
                self.pending_input_lines.push_back(Zeroizing::new(
                    String::from_utf8_lossy(remainder).into_owned(),
                ));
            }
            Ok(username)
        }
    }

    fn prompt_password(&mut self, prompt: &str) -> Result<Option<String>, TerminalError> {
        #[cfg(unix)]
        {
            let mut echo_guard = TerminalEchoGuard::new()?;
            #[cfg(feature = "readline")]
            let password = read_plain_line(prompt);
            #[cfg(not(feature = "readline"))]
            let password = self.read_line(prompt);
            let password = password.map(|password| password.map(Zeroizing::new));
            let restore = echo_guard.restore();
            complete_password_prompt(password, restore)
        }

        #[cfg(not(unix))]
        {
            let password = rpassword::prompt_password(prompt).map_err(TerminalError::Io)?;
            Ok(Some(password))
        }
    }

    fn confirm_certificate(&mut self, prompt: &str) -> Result<bool, TerminalError> {
        if !io::stdin().is_terminal() {
            let warning = prompt
                .strip_suffix("Do you wish to accept the certificate? (y/n) ")
                .unwrap_or(prompt);
            self.display_message(warning)?;
            return Ok(false);
        }
        let Some(answer) = self.read_line(prompt)? else {
            return Ok(false);
        };
        Ok(answer.trim().eq_ignore_ascii_case("y") || answer.trim().eq_ignore_ascii_case("yes"))
    }

    fn display_message(&mut self, message: &str) -> Result<(), TerminalError> {
        write_prompt(message)
    }
}

#[cfg(unix)]
fn complete_password_prompt(
    password: Result<Option<Zeroizing<String>>, TerminalError>,
    restore: Result<(), TerminalError>,
) -> Result<Option<String>, TerminalError> {
    match (password, restore) {
        (Ok(password), Ok(())) => Ok(password.map(|mut password| std::mem::take(&mut *password))),
        (Err(error), Ok(())) | (_, Err(error)) => Err(error),
    }
}

#[cfg(unix)]
struct TerminalEchoGuard {
    original: Option<rustix::termios::Termios>,
}

#[cfg(unix)]
impl TerminalEchoGuard {
    fn new() -> Result<Self, TerminalError> {
        let stdin = io::stdin();
        let original =
            rustix::termios::tcgetattr(&stdin).map_err(|error| TerminalError::Io(error.into()))?;
        let mut hidden = original.clone();
        hidden.local_modes.remove(rustix::termios::LocalModes::ECHO);
        hidden
            .local_modes
            .remove(rustix::termios::LocalModes::ECHONL);
        rustix::termios::tcsetattr(&stdin, rustix::termios::OptionalActions::Now, &hidden)
            .map_err(|error| TerminalError::Io(error.into()))?;
        Ok(Self {
            original: Some(original),
        })
    }

    fn restore(&mut self) -> Result<(), TerminalError> {
        let Some(original) = self.original.as_ref() else {
            return Ok(());
        };
        let stdin = io::stdin();
        rustix::termios::tcsetattr(&stdin, rustix::termios::OptionalActions::Now, original)
            .map_err(|error| TerminalError::Io(error.into()))?;
        self.original = None;
        Ok(())
    }
}

#[cfg(unix)]
impl Drop for TerminalEchoGuard {
    fn drop(&mut self) {
        let result = self.restore();
        drop(result);
    }
}

#[cfg(feature = "readline")]
fn readline_error(error: ReadlineError) -> TerminalError {
    match error {
        ReadlineError::Io(error) => TerminalError::Io(error),
        other => TerminalError::Readline(other.to_string()),
    }
}

#[cfg(feature = "readline")]
fn readline_signal(signal: rustyline::error::Signal) -> TerminalError {
    #[cfg(unix)]
    if signal == rustyline::error::Signal::Interrupt {
        return TerminalError::Signal(signal_hook::consts::signal::SIGINT);
    }

    TerminalError::Readline(format!("readline signal: {signal:?}"))
}

fn read_plain_line(prompt: &str) -> Result<Option<String>, TerminalError> {
    write_prompt(prompt)?;
    read_plain_input()
}

fn read_plain_input() -> Result<Option<String>, TerminalError> {
    let stdin = io::stdin();
    let mut input = Zeroizing::new(Vec::new());
    match stdin.lock().read_until(b'\n', &mut input) {
        Ok(0) => Ok(None),
        Ok(_) => Ok(Some(decode_input_line(input.as_slice()))),
        Err(error) if error.kind() == io::ErrorKind::Interrupted => {
            Err(TerminalError::Signal(signal_hook::consts::signal::SIGINT))
        }
        Err(error) => Err(TerminalError::Io(error)),
    }
}

fn decode_input_line(input: &[u8]) -> String {
    let decoded = Zeroizing::new(String::from_utf8_lossy(input).into_owned());
    trim_line_ending(&decoded)
}

#[cfg(not(feature = "readline"))]
fn take_input_line(mut line: Zeroizing<String>) -> String {
    std::mem::take(&mut *line)
}

fn trim_line_ending(input: &str) -> String {
    input.trim_end_matches(['\r', '\n']).to_owned()
}

fn write_prompt(prompt: &str) -> Result<(), TerminalError> {
    let stdout = io::stdout();
    let mut output = stdout.lock();
    output.write_all(prompt.as_bytes())?;
    output.flush()?;
    Ok(())
}

#[cfg(all(not(feature = "readline"), unix))]
enum InputEvent {
    Line(Zeroizing<String>),
    Eof,
    Signal(c_int),
    Error(io::Error),
}

#[cfg(all(not(feature = "readline"), unix))]
fn spawn_plain_input(
    suppress_sigint: Arc<AtomicBool>,
) -> Result<Receiver<InputEvent>, TerminalError> {
    let (sender, receiver) = mpsc::channel();
    let signals = Signals::new(TERMINAL_SIGNALS).map_err(TerminalError::Io)?;
    let signal_sender = sender.clone();
    spawn_detached("cadaver-signals", move || {
        let mut signals = signals;
        for signal in signals.forever() {
            if signal == SIGINT && suppress_sigint.load(Ordering::Relaxed) {
                continue;
            }
            if signal_sender.send(InputEvent::Signal(signal)).is_err() {
                break;
            }
        }
    })?;

    let input_is_terminal = io::stdin().is_terminal();
    let input_sender = sender.clone();
    spawn_detached("cadaver-input", move || {
        let stdin = io::stdin();
        let mut input = stdin.lock();
        loop {
            let mut line = Zeroizing::new(Vec::new());
            match input.read_until(b'\n', &mut line) {
                Ok(0) => {
                    if input_sender.send(InputEvent::Eof).is_err() {
                        return;
                    }
                    if !input_is_terminal {
                        break;
                    }
                }
                Ok(_) => {
                    let line = Zeroizing::new(decode_input_line(line.as_slice()));
                    if input_sender.send(InputEvent::Line(line)).is_err() {
                        break;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => match input_sender.send(InputEvent::Error(error)) {
                    Ok(()) => break,
                    Err(_) => return,
                },
            }
        }
    })?;

    Ok(receiver)
}

#[cfg(all(not(feature = "readline"), unix))]
fn spawn_detached(
    name: &'static str,
    task: impl FnOnce() + Send + 'static,
) -> Result<(), TerminalError> {
    let handle = thread::Builder::new()
        .name(name.to_owned())
        .spawn(task)
        .map_err(TerminalError::Io)?;
    drop(handle);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{TerminalError, complete_password_prompt};
    use std::io;
    use zeroize::Zeroizing;

    #[test]
    fn password_restore_error_is_returned_after_input() {
        let result = complete_password_prompt(
            Ok(Some(Zeroizing::new("password-sentinel".to_owned()))),
            Err(TerminalError::Io(io::Error::other("restore failed"))),
        );

        assert!(matches!(
            result,
            Err(TerminalError::Io(error)) if error.to_string() == "restore failed"
        ));
    }

    #[test]
    fn plain_input_replaces_invalid_utf8_sequences_and_trims_crlf() {
        let line = super::decode_input_line(b"propget invalid-\xff\r\n");

        assert_eq!(line, "propget invalid-\u{fffd}");
    }
}
