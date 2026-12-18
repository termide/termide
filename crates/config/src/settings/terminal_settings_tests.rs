use super::*;

#[test]
fn a_resource_monitor_interval_too_short_is_raised_on_load() {
    let loaded = |text: &str| {
        let mut config = toml::from_str::<Config>(text).unwrap();
        config.normalize();
        config.general.resource_monitor_interval
    };
    assert_eq!(loaded("[general]\nresource_monitor_interval = 0\n"), 100);
    assert_eq!(loaded("[general]\nresource_monitor_interval = 99\n"), 100);
    assert_eq!(
        loaded("[general]\nresource_monitor_interval = 60000\n"),
        60_000
    );
}

#[test]
fn scrollback_lines_past_the_bound_are_lowered_on_load() {
    let loaded = |text: &str| {
        let mut config = toml::from_str::<Config>(text).unwrap();
        config.normalize();
        config.terminal.scrollback_lines
    };
    assert_eq!(
        loaded("[terminal]\nscrollback_lines = 900000000\n"),
        1_000_000
    );
    assert_eq!(
        loaded("[terminal]\nscrollback_lines = 1000000\n"),
        1_000_000
    );
    assert_eq!(loaded("[terminal]\nscrollback_lines = 0\n"), 0);
}

#[test]
fn scrollback_lines_default_to_ten_thousand_and_are_read() {
    let config = |text: &str| toml::from_str::<Config>(text).unwrap().terminal;
    assert_eq!(config("").scrollback_lines, 10_000);
    assert_eq!(
        config("[terminal]\ndefault_shell = \"/bin/zsh\"\n").scrollback_lines,
        10_000
    );
    assert_eq!(
        config("[terminal]\nscrollback_lines = 500\n").scrollback_lines,
        500
    );
}
