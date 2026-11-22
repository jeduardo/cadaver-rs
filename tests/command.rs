#![expect(clippy::expect_used, reason = "test code")]

use cadaver_rs::command::{self, CommandInvocation};

fn parse_line(input: &str) -> CommandInvocation {
    command::parse(input).expect("command line should parse")
}

#[test]
fn returns_blank_for_empty_lines_and_comments() {
    assert_eq!(parse_line(""), CommandInvocation::Blank);
    assert_eq!(parse_line(" \t "), CommandInvocation::Blank);
    assert_eq!(parse_line("# comment"), CommandInvocation::Blank);
}

#[test]
fn parses_command_and_plain_arguments() {
    assert_eq!(
        parse_line("echo hello world"),
        CommandInvocation::Command {
            name: "echo".to_owned(),
            arguments: vec!["hello".to_owned(), "world".to_owned()],
        }
    );
}

#[test]
fn parses_escaped_and_quoted_spaces() {
    assert_eq!(
        parse_line("echo escaped\\ space \"quoted\\ space\""),
        CommandInvocation::Command {
            name: "echo".to_owned(),
            arguments: vec!["escaped space".to_owned(), "quoted space".to_owned()],
        }
    );
}

#[test]
fn stops_at_comments_inside_and_after_arguments() {
    assert_eq!(
        parse_line("echo value#ignored words"),
        CommandInvocation::Command {
            name: "echo".to_owned(),
            arguments: vec!["value".to_owned()],
        }
    );
    assert_eq!(
        parse_line("echo before # ignored words"),
        CommandInvocation::Command {
            name: "echo".to_owned(),
            arguments: vec!["before".to_owned()],
        }
    );
}

#[test]
fn does_not_join_a_quoted_token_to_the_following_text() {
    assert_eq!(
        parse_line("echo \"first\"second"),
        CommandInvocation::Command {
            name: "echo".to_owned(),
            arguments: vec!["first".to_owned(), "second".to_owned()],
        }
    );
}

#[test]
fn accepts_an_unclosed_quote_and_strips_line_ending() {
    assert_eq!(
        parse_line("echo \"open quote\n"),
        CommandInvocation::Command {
            name: "echo".to_owned(),
            arguments: vec!["open quote".to_owned()],
        }
    );
}

#[test]
fn resolves_command_aliases_without_changing_unknown_names() {
    assert_eq!(command::canonical_name("exit"), Some("quit"));
    assert_eq!(command::canonical_name("BYE"), Some("quit"));
    assert_eq!(command::canonical_name("h"), Some("help"));
    assert_eq!(command::canonical_name("?"), Some("help"));
    assert_eq!(command::canonical_name("not-a-command"), None);
}
