use std::path::PathBuf;

use cadaver_rs::config::{Config, ConfigEnvironment, OptionResponse};

fn new_config() -> Config {
    Config::new(ConfigEnvironment {
        home: PathBuf::from("/tmp/cadaver-contract/home"),
        user: None,
        hostname: None,
        utf8_default: true,
    })
}

#[test]
fn sets_and_unsets_boolean_options() {
    let mut config = new_config();

    assert_eq!(config.set_option("tolerant", None), OptionResponse::Quiet);
    assert!(config.options_text().contains("tolerant: on"));
    assert_eq!(config.unset_option("tolerant", None), OptionResponse::Quiet);
    assert!(config.options_text().contains("tolerant: off"));
}

#[test]
fn rejects_invalid_lockscope_without_changing_its_value() {
    let mut config = new_config();

    assert_eq!(
        config.set_option("lockscope", Some("bad")),
        OptionResponse::Print(
            "Invalid value for lockscope. Try `set lockscope' for more info.\n".to_owned()
        )
    );
    assert!(config.options_text().contains("lockscope: exclusive"));
}

#[test]
fn invalid_searchdepth_uses_the_c_default_depth() {
    let mut config = new_config();

    assert_eq!(
        config.set_option("searchdepth", Some("2")),
        OptionResponse::Quiet
    );
    assert!(config.options_text().contains("searchdepth: infinity"));
}

#[test]
fn sets_and_unsets_debug_options_case_insensitively() {
    let mut config = new_config();

    assert_eq!(
        config.set_option("debug", Some("HTTP,socket")),
        OptionResponse::Quiet
    );
    assert!(config.options_text().contains("debug: {http,socket}"));
    assert_eq!(
        config.unset_option("debug", Some("HTTP")),
        OptionResponse::Quiet
    );
    assert!(config.options_text().contains("debug: {socket}"));
}

#[test]
fn describes_known_options_and_reports_unknown_names() {
    let config = new_config();

    assert_eq!(
        config.describe_option("TOLERANT"),
        OptionResponse::Print("Option `tolerant': Tolerate non-WebDAV collections\n".to_owned())
    );
    assert_eq!(
        config.describe_option("unknown"),
        OptionResponse::Print("Option `unknown' not known.\n".to_owned())
    );
}

#[test]
fn initializes_home_dependent_options_from_environment() {
    let config = Config::new(ConfigEnvironment {
        home: PathBuf::from("/tmp/cadaver-contract/home"),
        user: Some("contract".to_owned()),
        hostname: Some("fixture".to_owned()),
        utf8_default: true,
    });
    let options = config.options_text();

    assert!(options.contains("lockowner: mailto:contract@fixture"));
    assert!(options.contains("lockstore: /tmp/cadaver-contract/home/.cadaver-locks"));
    assert!(options.contains("utf8: on"));
}
