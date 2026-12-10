//! The configuration files the repository ships for its tools: each parses
//! as a [`Config`], so a change to the TOML reader cannot quietly turn one
//! into the defaults.

use std::path::Path;

use termide_config::Config;

#[test]
fn every_shipped_config_parses() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in [
        "tools/tui-harness/config.toml",
        "tools/screenshots/env/config.toml",
    ] {
        let text = std::fs::read_to_string(root.join(file)).unwrap();
        if let Err(error) = toml::from_str::<Config>(&text) {
            panic!("{file}: {}", error.message());
        }
    }
}
