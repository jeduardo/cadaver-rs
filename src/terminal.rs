use std::{
    error::Error,
    ffi::c_int,
    fmt::{self, Display, Formatter},
    io::{self, BufRead, Write},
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
use rustyline::{DefaultEditor, error::ReadlineError};
use std::io::IsTerminal;

#[cfg(all(not(feature = "readline"), unix))]
use signal_hook::consts::signal::{SIGABRT, SIGINT, SIGQUIT, SIGTERM};
#[cfg(all(not(feature = "readline"), unix))]
const TERMINAL_SIGNALS: &[c_int] = &[SIGINT, SIGTERM, SIGABRT, SIGQUIT];

#[cfg(feature = "readline")]
pub struct Terminal {
    editor: DefaultEditor,
}

#[cfg(all(not(feature = "readline"), unix))]
pub struct Terminal {
    input_events: Receiver<InputEvent>,
    pending_input_lines: VecDeque<String>,
}

#[cfg(all(not(feature = "readline"), not(unix)))]
pub struct Terminal {
    pending_input_lines: VecDeque<String>,
}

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
            let editor = DefaultEditor::new().map_err(readline_error)?;
            Ok(Self { editor })
        }

        #[cfg(all(not(feature = "readline"), unix))]
        {
            Ok(Self {
                input_events: spawn_plain_input()?,
                pending_input_lines: VecDeque::new(),
            })
        }

        #[cfg(all(not(feature = "readline"), not(unix)))]
        {
            Ok(Self {
                pending_input_lines: VecDeque::new(),
            })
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
            write_prompt(prompt)?;
            if let Some(line) = self.pending_input_lines.pop_front() {
                return Ok(Some(line));
            }
            match self
                .input_events
                .recv()
                .map_err(|_| TerminalError::InputClosed)?
            {
                InputEvent::Line(line) => Ok(Some(line)),
                InputEvent::Eof => Ok(None),
                InputEvent::Signal(signal) => Err(TerminalError::Signal(signal)),
                InputEvent::Error(error) => Err(TerminalError::Io(error)),
            }
        }

        #[cfg(all(not(feature = "readline"), not(unix)))]
        {
            if let Some(line) = self.pending_input_lines.pop_front() {
                write_prompt(prompt)?;
                return Ok(Some(line));
            }
            read_plain_line(prompt)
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
                self.pending_input_lines
                    .push_back(String::from_utf8_lossy(remainder).into_owned());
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
            let password = password.and_then(|password| {
                password.map_or(Ok(None), |password| {
                    let mut input = io::Cursor::new(format!("{password}\n"));
                    rpassword::read_password_from_bufread(&mut input)
                        .map(Some)
                        .map_err(TerminalError::Io)
                })
            });
            let restore = echo_guard.restore();
            match (password, restore) {
                (Ok(password), Ok(())) => Ok(password),
                (Err(error), Ok(())) | (_, Err(error)) => Err(error),
            }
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

#[cfg(any(feature = "readline", not(unix)))]
fn read_plain_line(prompt: &str) -> Result<Option<String>, TerminalError> {
    write_prompt(prompt)?;
    read_plain_input()
}

#[cfg(any(feature = "readline", not(unix)))]
fn read_plain_input() -> Result<Option<String>, TerminalError> {
    let stdin = io::stdin();
    let mut input = String::new();
    match stdin.lock().read_line(&mut input) {
        Ok(0) => Ok(None),
        Ok(_) => Ok(Some(trim_line_ending(&input))),
        Err(error) if error.kind() == io::ErrorKind::Interrupted => {
            Err(TerminalError::Signal(signal_hook::consts::signal::SIGINT))
        }
        Err(error) => Err(TerminalError::Io(error)),
    }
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
    Line(String),
    Eof,
    Signal(c_int),
    Error(io::Error),
}

#[cfg(all(not(feature = "readline"), unix))]
fn spawn_plain_input() -> Result<Receiver<InputEvent>, TerminalError> {
    let (sender, receiver) = mpsc::channel();
    let signals = Signals::new(TERMINAL_SIGNALS).map_err(TerminalError::Io)?;
    let signal_sender = sender.clone();
    spawn_detached("cadaver-signals", move || {
        let mut signals = signals;
        for signal in signals.forever() {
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
            let mut line = String::new();
            match input.read_line(&mut line) {
                Ok(0) => {
                    if input_sender.send(InputEvent::Eof).is_err() {
                        return;
                    }
                    if !input_is_terminal {
                        break;
                    }
                }
                Ok(_) => {
                    let line = trim_line_ending(&line);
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
