use std::process::ExitCode;

fn main() -> ExitCode {
    cadaver::app::run(std::env::args_os().skip(1))
}
