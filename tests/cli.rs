#![expect(clippy::expect_used, reason = "test code")]

use std::{ffi::OsString, path::Path};

use cadaver_rs::cli::{self, CliAction, CliError};

fn parse_args(arguments: &[&str]) -> Result<cadaver_rs::cli::CliOptions, CliError> {
    cli::parse(arguments.iter().map(OsString::from))
}

#[test]
fn parses_startup_flags_and_one_url() {
    let options = parse_args(&[
        "--tolerant",
        "--proxy=proxy.example:3128",
        "--rcfile",
        "/tmp/cadaverrc",
        "http://example.test/",
    ])
    .expect("valid arguments should parse");

    assert_eq!(options.action, CliAction::Run);
    assert_eq!(options.url.as_deref(), Some("http://example.test/"));
    assert!(options.tolerant);
    assert_eq!(
        options.rc_file.as_deref(),
        Some(Path::new("/tmp/cadaverrc"))
    );
    assert_eq!(
        options
            .proxy
            .as_ref()
            .map(|proxy| (proxy.host.as_str(), proxy.port.as_deref())),
        Some(("proxy.example", Some("3128")))
    );
}

#[test]
fn parses_short_flags_and_separate_option_values() {
    let options = parse_args(&[
        "-t",
        "-p",
        "proxy.example:8080",
        "-r",
        "/tmp/cadaverrc",
        "http://example.test/",
    ])
    .expect("valid short options should parse");

    assert!(options.tolerant);
    assert_eq!(options.url.as_deref(), Some("http://example.test/"));
    assert_eq!(
        options
            .proxy
            .as_ref()
            .map(|proxy| (proxy.host.as_str(), proxy.port.as_deref())),
        Some(("proxy.example", Some("8080")))
    );
}

#[test]
fn parses_a_bracketed_ipv6_proxy_with_a_port() {
    let options =
        parse_args(&["--proxy=[2001:db8::1]:8443"]).expect("bracketed IPv6 proxy should parse");

    assert_eq!(
        options
            .proxy
            .as_ref()
            .map(|proxy| (proxy.host.as_str(), proxy.port.as_deref())),
        Some(("2001:db8::1", Some("8443")))
    );
}

#[test]
fn rejects_a_proxy_port_outside_the_valid_range() {
    assert_eq!(
        parse_args(&["--proxy=proxy.example:65536"]),
        Err(CliError::InvalidOption)
    );
}

#[test]
fn help_short_circuits_following_invalid_options() {
    let options = parse_args(&["-h", "--bogus"]).expect("help should exit early");

    assert_eq!(options.action, CliAction::Help);
}

#[test]
fn version_short_circuits_following_invalid_options() {
    let options = parse_args(&["-V", "--bogus"]).expect("version should exit early");

    assert_eq!(options.action, CliAction::Version);
}

#[test]
fn rejects_invalid_short_and_long_options() {
    assert_eq!(parse_args(&["-e"]), Err(CliError::InvalidOption));
    assert_eq!(
        parse_args(&["--bogus"]),
        Err(CliError::UnknownLongOption("--bogus".to_owned()))
    );
    assert_eq!(parse_args(&["-x"]), Err(CliError::UnknownShortOption('x')));
}

#[test]
fn rejects_multiple_urls() {
    assert_eq!(
        parse_args(&["http://example.test/", "extra"]),
        Err(CliError::TooManyUrls)
    );
}

#[test]
fn rejects_missing_proxy_value() {
    assert_eq!(parse_args(&["--proxy"]), Err(CliError::MissingValue));
}

#[test]
fn accepts_no_url_for_interactive_startup() {
    let options = parse_args(&[]).expect("no URL starts the command loop");

    assert_eq!(options.action, CliAction::Run);
    assert_eq!(options.url, None);
}
