//! A Rust implementation of the cadaver-rs command-line client.

/// Startup argument handling and process output.
pub mod app;
/// Startup option parsing.
pub mod cli;
/// Command parsing and command-name lookup.
pub mod command;
/// Runtime and connection options.
pub mod config;
/// `WebDAV` path and resource operations.
pub mod dav;
mod local;
mod output;
/// `WebDAV` session setup and requests.
pub mod session;
/// Terminal input and credential prompt interfaces.
pub mod terminal;
