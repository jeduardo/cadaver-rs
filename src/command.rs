use std::{
    collections::TryReserveError,
    error::Error,
    fmt::{self, Display, Formatter},
};

const COMMAND_NAMES: &[&str] = &[
    "ls",
    "cd",
    "quit",
    "open",
    "logout",
    "close",
    "set",
    "unset",
    "pwd",
    "help",
    "put",
    "get",
    "mkcol",
    "delete",
    "move",
    "copy",
    "less",
    "cat",
    "lpwd",
    "lcd",
    "lls",
    "echo",
    "about",
    "rename",
    "head",
    "resumeget",
    "mget",
    "mput",
    "rmcol",
    "lock",
    "unlock",
    "discover",
    "steal",
    "chexec",
    "showlocks",
    "version",
    "checkin",
    "checkout",
    "uncheckout",
    "history",
    "label",
    "propnames",
    "edit",
    "propget",
    "propset",
    "propdel",
    "describe",
    "search",
];

/// Holds a parsed command or marks an empty input line.
#[derive(Debug, Eq, PartialEq)]
pub enum CommandInvocation {
    /// The input line contains no command.
    Blank,
    /// A command name and its parsed arguments.
    Command {
        /// Name typed by the user.
        name: String,
        /// Arguments typed after the command name.
        arguments: Vec<String>,
    },
}

/// Reports a command parsing failure.
#[derive(Debug)]
pub struct CommandError(TryReserveError);

impl Display for CommandError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str("could not allocate memory while parsing command")
    }
}

impl Error for CommandError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.0)
    }
}

#[derive(Clone, Copy)]
enum LexState {
    Leading,
    Normal,
    Quoted(char),
    EscapedNormal,
    EscapedQuoted(char),
}

#[doc = concat!(
    "Parses one command line.\n\n# Errors\n",
    "Returns `CommandError` if memory cannot be reserved."
)]
pub fn parse(input: &str) -> Result<CommandInvocation, CommandError> {
    let input = input.trim_end_matches(['\r', '\n']);
    let mut command_name = None;
    let mut arguments = Vec::new();
    let mut token = String::new();
    let mut state = LexState::Leading;

    for character in input.chars() {
        match state {
            LexState::Leading => match character {
                ' ' | '\t' => {}
                '#' => break,
                '\'' | '"' => state = LexState::Quoted(character),
                '\\' => state = LexState::EscapedNormal,
                _ => {
                    push_character(&mut token, character)?;
                    state = LexState::Normal;
                }
            },
            LexState::Normal => match character {
                ' ' | '\t' => {
                    push_token(&mut command_name, &mut arguments, &mut token)?;
                    state = LexState::Leading;
                }
                '#' => {
                    push_token(&mut command_name, &mut arguments, &mut token)?;
                    break;
                }
                '\\' => state = LexState::EscapedNormal,
                _ => push_character(&mut token, character)?,
            },
            LexState::Quoted(quote) => {
                if character == quote {
                    if token.is_empty() {
                        break;
                    }
                    push_token(&mut command_name, &mut arguments, &mut token)?;
                    state = LexState::Leading;
                } else if character == '\\' {
                    state = LexState::EscapedQuoted(quote);
                } else {
                    push_character(&mut token, character)?;
                }
            }
            LexState::EscapedNormal => {
                push_character(&mut token, character)?;
                state = LexState::Normal;
            }
            LexState::EscapedQuoted(quote) => {
                push_character(&mut token, character)?;
                state = LexState::Quoted(quote);
            }
        }
    }

    push_token(&mut command_name, &mut arguments, &mut token)?;

    match command_name {
        Some(name) => Ok(CommandInvocation::Command { name, arguments }),
        None => Ok(CommandInvocation::Blank),
    }
}

/// Returns the canonical command name for a known name or alias.
#[cfg(feature = "readline")]
#[must_use]
pub(crate) const fn completion_names() -> &'static [&'static str] {
    COMMAND_NAMES
}

#[must_use]
pub fn canonical_name(name: &str) -> Option<&'static str> {
    if name.eq_ignore_ascii_case("more") {
        return Some("less");
    }
    if name.eq_ignore_ascii_case("mkdir") {
        return Some("mkcol");
    }
    if name.eq_ignore_ascii_case("rm") {
        return Some("delete");
    }
    if name.eq_ignore_ascii_case("cp") {
        return Some("copy");
    }
    if name.eq_ignore_ascii_case("mv") {
        return Some("move");
    }
    if name.eq_ignore_ascii_case("h") || name == "?" {
        return Some("help");
    }
    if name.eq_ignore_ascii_case("exit") || name.eq_ignore_ascii_case("bye") {
        return Some("quit");
    }

    COMMAND_NAMES
        .iter()
        .copied()
        .find(|command| name.eq_ignore_ascii_case(command))
}

fn push_character(token: &mut String, character: char) -> Result<(), CommandError> {
    token
        .try_reserve(character.len_utf8())
        .map_err(CommandError)?;
    token.push(character);
    Ok(())
}

fn push_token(
    command_name: &mut Option<String>,
    arguments: &mut Vec<String>,
    token: &mut String,
) -> Result<(), CommandError> {
    if token.is_empty() {
        return Ok(());
    }

    if command_name.is_none() {
        *command_name = Some(std::mem::take(token));
    } else {
        arguments.try_reserve(1).map_err(CommandError)?;
        arguments.push(std::mem::take(token));
    }
    Ok(())
}
