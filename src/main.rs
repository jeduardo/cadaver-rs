use std::process::ExitCode;

fn main() -> ExitCode {
    cadaver_rs::app::run(std::env::args_os().skip(1))
}
