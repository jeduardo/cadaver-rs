#![expect(clippy::expect_used, reason = "test code")]

use std::{
    io::Write,
    process::{Command, Stdio},
};

#[cfg(not(feature = "readline"))]
use std::io::{BufRead, BufReader, Read};

#[test]
fn help_short_matches_contract_stdout_and_status() {
    let output = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .arg("-h")
        .output()
        .expect("failed to run cadaver");

    assert_eq!(output.status.code(), Some(255));
    assert_eq!(output.stdout, include_bytes!("fixtures/help-short.stdout"));
    assert_eq!(output.stderr, Vec::<u8>::new());
}

#[test]
fn help_long_matches_contract_stdout_and_status() {
    let output = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .arg("--help")
        .output()
        .expect("failed to run cadaver");

    assert_eq!(output.status.code(), Some(255));
    assert_eq!(output.stdout, include_bytes!("fixtures/help-short.stdout"));
    assert_eq!(output.stderr, Vec::<u8>::new());
}

#[test]
fn invalid_options_print_the_help_hint_and_exit_255() {
    for argument in ["-e", "--bogus"] {
        let output = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
            .arg(argument)
            .env("HOME", "/tmp/cadaver-rust-cli-test-home")
            .output()
            .expect("failed to run cadaver");

        assert_eq!(output.status.code(), Some(255));
        assert_eq!(
            output.stdout,
            include_bytes!("fixtures/invalid-option.stdout")
        );
        let expected_stderr: &[u8] = if argument == "--bogus" {
            include_bytes!("fixtures/invalid-option.stderr")
        } else {
            &[]
        };
        assert_eq!(output.stderr, expected_stderr);
    }
}

#[test]
fn multiple_urls_print_usage_and_exit_255() {
    let output = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .args(["http://example.test/", "extra"])
        .env("HOME", "/tmp/cadaver-rust-cli-test-home")
        .output()
        .expect("failed to run cadaver");

    assert_eq!(output.status.code(), Some(255));
    assert_eq!(output.stdout, include_bytes!("fixtures/usage.stdout"));
    assert_eq!(output.stderr, Vec::<u8>::new());
}

#[test]
fn missing_home_is_reported_before_startup_options() {
    let output = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .arg("--help")
        .env_remove("HOME")
        .output()
        .expect("failed to run cadaver");

    assert_eq!(output.status.code(), Some(255));
    assert_eq!(
        output.stdout,
        include_bytes!("fixtures/missing-home.stdout")
    );
    assert_eq!(output.stderr, Vec::<u8>::new());
}

#[test]
fn eof_prints_prompt_and_newline() {
    let output = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .env("HOME", "/tmp/cadaver-rust-cli-test-home")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run cadaver");

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"dav:!> \n");
    assert_eq!(output.stderr, Vec::<u8>::new());
}

#[test]
fn lls_spawn_error_is_reported_on_stdout() {
    let home = std::env::temp_dir().join(format!("cadaver-cli-lls-test-{}", std::process::id()));
    std::fs::create_dir_all(&home).expect("create test home");
    let mut child = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .env("HOME", &home)
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run cadaver");
    child
        .stdin
        .take()
        .expect("stdin should be piped")
        .write_all(b"lls .\nquit\n")
        .expect("write commands");
    let output = child.wait_with_output().expect("wait for cadaver");

    let error_message = b"Error executing ls:";
    assert!(
        output
            .stdout
            .windows(error_message.len())
            .any(|window| window == error_message)
    );
    assert_eq!(output.stderr, Vec::<u8>::new());
    std::fs::remove_dir_all(home).expect("remove test home");
}

#[cfg(unix)]
#[test]
fn lls_exec_error_is_reported_as_an_execution_failure() {
    use std::os::unix::fs::PermissionsExt;

    let home = std::env::temp_dir().join(format!(
        "cadaver-cli-lls-permission-test-{}",
        std::process::id()
    ));
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).expect("create test bin directory");
    let ls = bin.join("ls");
    std::fs::write(&ls, b"not executable").expect("create fake ls");
    let mut permissions = std::fs::metadata(&ls)
        .expect("read fake ls metadata")
        .permissions();
    permissions.set_mode(0o600);
    std::fs::set_permissions(&ls, permissions).expect("make fake ls non-executable");
    let mut child = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .env("HOME", &home)
        .env("PATH", &bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run cadaver");
    child
        .stdin
        .take()
        .expect("stdin should be piped")
        .write_all(b"lls .\nquit\n")
        .expect("write commands");
    let output = child.wait_with_output().expect("wait for cadaver");

    assert!(
        output
            .stdout
            .windows(19)
            .any(|window| window == b"Error executing ls:")
    );
    assert_eq!(output.stderr, Vec::<u8>::new());
    std::fs::remove_dir_all(home).expect("remove test home");
}

#[test]
fn rc_file_runs_commands_before_the_prompt() {
    let rc_file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rc-echo.txt");
    let output = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .arg("--rcfile")
        .arg(rc_file)
        .env("HOME", "/tmp/cadaver-rust-cli-test-home")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run cadaver");

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"from rc \n");
    assert_eq!(output.stderr, Vec::<u8>::new());
}

#[cfg(not(feature = "readline"))]
#[test]
fn plain_input_reads_and_runs_quit() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .env("HOME", "/tmp/cadaver-rust-cli-test-home")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to run cadaver");
    let mut stdin = child.stdin.take().expect("stdin should be piped");
    stdin.write_all(b"quit\n").expect("failed to write command");
    drop(stdin);
    let output = child
        .wait_with_output()
        .expect("failed to wait for cadaver");

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"dav:!> ");
    assert_eq!(output.stderr, Vec::<u8>::new());
}

#[cfg(all(not(feature = "readline"), unix))]
#[test]
fn plain_input_sigint_reports_signal_and_exits_255() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .env("HOME", "/tmp/cadaver-rust-cli-test-home")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to run cadaver");
    let stdin = child.stdin.take().expect("stdin should be piped");
    let stdout = child.stdout.take().expect("stdout should be piped");
    let mut stdout = BufReader::new(stdout);
    let mut prompt = Vec::new();
    stdout
        .read_until(b' ', &mut prompt)
        .expect("failed to read prompt");
    assert_eq!(prompt, b"dav:!> ");

    let process_id = child.id().to_string();
    let signal = Command::new("kill")
        .arg("-INT")
        .arg(process_id)
        .status()
        .expect("failed to send SIGINT");
    assert!(signal.success());

    let status = child.wait().expect("failed to wait for cadaver");
    drop(stdin);
    let mut output = Vec::new();
    stdout
        .read_to_end(&mut output)
        .expect("failed to read signal output");

    assert_eq!(status.code(), Some(255));
    assert_eq!(output, b"Terminated by signal 2.\n");
}

#[cfg(feature = "readline")]
#[test]
fn version_long_matches_contract_stdout_and_status() {
    let output = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .arg("--version")
        .output()
        .expect("failed to run cadaver");

    assert_eq!(output.status.code(), Some(255));
    assert_eq!(
        output.stdout,
        concat!("cadaver-rs ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
    );
    assert_eq!(output.stderr, Vec::<u8>::new());
}

#[cfg(not(feature = "readline"))]
#[test]
fn version_long_matches_contract_stdout_and_status() {
    let output = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .arg("--version")
        .output()
        .expect("failed to run cadaver");

    assert_eq!(output.status.code(), Some(255));
    assert_eq!(
        output.stdout,
        concat!("cadaver-rs ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
    );
    assert_eq!(output.stderr, Vec::<u8>::new());
}

#[test]
fn executable_uses_the_rust_binary_name() {
    let executable = std::path::Path::new(env!("CARGO_BIN_EXE_cadaver-rs"));

    assert_eq!(
        executable.file_stem().and_then(|name| name.to_str()),
        Some("cadaver-rs")
    );
}

#[test]
fn help_identifies_the_rust_client() {
    let output = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .arg("--help")
        .env("HOME", "/tmp/cadaver-rust-cli-test-home")
        .output()
        .expect("failed to run cadaver");
    let help = String::from_utf8_lossy(&output.stdout);

    assert!(
        help.starts_with("Usage: cadaver-rs [OPTIONS] URL\n"),
        "{help}"
    );
    assert!(
        help.contains("<https://github.com/jeduardo/cadaver-rs>"),
        "{help}"
    );
    assert!(!help.contains("github.com/notroj/cadaver"), "{help}");
}

#[test]
fn invalid_option_uses_the_rust_identity_in_diagnostics() {
    let output = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .arg("--bogus")
        .env("HOME", "/tmp/cadaver-rust-cli-test-home")
        .output()
        .expect("failed to run cadaver");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(stdout.contains("Try `cadaver-rs --help'"), "{stdout}");
    assert_eq!(stderr, "cadaver-rs: unrecognized option '--bogus'\n");
}

#[test]
fn about_help_uses_the_rust_identity() {
    let process_id = std::process::id();
    let directory_name = format!("cadaver-rs-about-test-{process_id}");
    let root = std::env::temp_dir().join(directory_name);
    std::fs::create_dir(&root).expect("create test directory");
    let rc_file = root.join("commands");
    std::fs::write(&rc_file, b"help about\nquit\n").expect("write rc file");
    let output = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .arg("--rcfile")
        .arg(&rc_file)
        .env("HOME", &root)
        .stdin(Stdio::null())
        .output()
        .expect("failed to run cadaver");
    std::fs::remove_dir_all(&root).expect("remove test directory");
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert_eq!(output.status.code(), Some(0));
    assert!(
        stdout.contains("Information about this version of cadaver-rs"),
        "{stdout}"
    );
}

#[test]
fn version_uses_rust_identity_without_c_library_versions() {
    let output = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .arg("--version")
        .env("HOME", "/tmp/cadaver-rust-cli-test-home")
        .output()
        .expect("failed to run cadaver");
    let version = String::from_utf8_lossy(&output.stdout);

    assert_eq!(
        version,
        concat!("cadaver-rs ", env!("CARGO_PKG_VERSION"), "\n")
    );
    assert!(!version.contains("neon"), "{version}");
    assert!(!version.contains("readline 8.2"), "{version}");
}
