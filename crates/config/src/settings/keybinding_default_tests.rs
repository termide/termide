use super::*;
use crate::KeyBinding;

/// A config saved by an older version materialises the whole
/// `[general.keybindings]` table, so every binding that existed then is
/// present and any binding added later is absent. `normalize()` has to
/// fill the new one in, or the feature it belongs to is unreachable for
/// every existing user while working fine on a fresh install.
/// An older config carries the whole binding table verbatim, including
/// defaults this version has replaced. Those frozen copies must give way,
/// or the new bindings are unreachable for exactly the users who have been
/// running termide the longest — `Alt+D` would still switch panel groups
/// rather than detach.
#[test]
fn superseded_defaults_give_way_to_the_new_ones() {
    let toml = r#"
[general.keybindings]
next_group = ["Alt+Right", "Alt+D"]
prev_group = ["Alt+Left", "Alt+A"]
prev_panel = ["Alt+Up", "Alt+W"]
next_panel = ["Alt+Down", "Alt+S"]
close_panel = ["Alt+X", "F10"]
"#;
    let mut config: Config = toml::from_str(toml).expect("config parses");
    config.normalize();

    let kb = &config.general.keybindings;
    assert_eq!(
        kb.next_group,
        Some(KeyBinding::Single("Alt+Right".to_string()))
    );
    assert_eq!(
        kb.prev_panel,
        Some(KeyBinding::Single("Alt+Up".to_string()))
    );
    assert_eq!(
        kb.detach_instance,
        Some(KeyBinding::Single("Alt+D".to_string())),
        "the freed letter must now reach detach"
    );
    assert_eq!(
        kb.close_panel,
        Some(KeyBinding::Multiple(vec![
            "Alt+W".to_string(),
            "Alt+X".to_string(),
            "F10".to_string()
        ]))
    );
}

/// A binding the user chose themselves is never rewritten, even when it
/// mentions the same keys.
#[test]
fn a_deliberate_binding_survives_the_migration() {
    let toml = r#"
[general.keybindings]
next_group = ["Alt+D"]
prev_panel = "Alt+W"
"#;
    let mut config: Config = toml::from_str(toml).expect("config parses");
    config.normalize();

    let kb = &config.general.keybindings;
    assert_eq!(
        kb.next_group,
        Some(KeyBinding::Multiple(vec!["Alt+D".to_string()])),
        "only a verbatim copy of the old default is dropped"
    );
    assert_eq!(kb.prev_panel, Some(KeyBinding::Single("Alt+W".to_string())));
}

fn single(key: &str) -> Option<KeyBinding> {
    Some(KeyBinding::Single(key.to_string()))
}

#[test]
fn alt_digits_switch_projects_and_panels_ship_unbound() {
    let mut config = Config::default();
    config.normalize();

    let kb = &config.general.keybindings;
    for (n, (panel, project)) in kb
        .goto_panel()
        .into_iter()
        .zip(kb.goto_project())
        .enumerate()
    {
        assert_eq!(*project, single(&format!("Alt+{}", n + 1)));
        assert_eq!(*panel, None);
    }
}

/// An older full table holds `goto_panel_N = "Alt+N"` and no
/// `goto_project_N`; the digits go to projects as on a fresh install.
#[test]
fn frozen_alt_digits_for_panels_give_way_to_projects() {
    let toml = r#"
[general.keybindings]
goto_panel_1 = "Alt+1"
goto_panel_2 = "Alt+2"
goto_panel_3 = "Ctrl+3"
"#;
    let mut config: Config = toml::from_str(toml).expect("config parses");
    config.normalize();

    let kb = &config.general.keybindings;
    assert_eq!(kb.goto_panel_1, None);
    assert_eq!(kb.goto_project_1, single("Alt+1"));
    assert_eq!(kb.goto_panel_2, None);
    assert_eq!(kb.goto_project_2, single("Alt+2"));
    assert_eq!(kb.goto_panel_3, single("Ctrl+3"), "not the old default");
    assert_eq!(kb.goto_project_3, single("Alt+3"));
}

/// Taking the digits back for panels means moving projects elsewhere;
/// with `goto_project_N` in the file, both choices stand.
#[test]
fn alt_digits_taken_back_for_panels_stay_there() {
    let toml = r#"
[general.keybindings]
goto_panel_1 = "Alt+1"
goto_project_1 = "Ctrl+Alt+1"
"#;
    let mut config: Config = toml::from_str(toml).expect("config parses");
    config.normalize();

    let kb = &config.general.keybindings;
    assert_eq!(kb.goto_panel_1, single("Alt+1"));
    assert_eq!(kb.goto_project_1, single("Ctrl+Alt+1"));
}

#[test]
fn a_binding_added_later_is_filled_into_an_older_saved_config() {
    let toml = r#"
[general]
language = "ru"

[general.keybindings]
quit = "Alt+Q"
new_terminal = "Alt+T"
next_group = ["Alt+Right", "Alt+D"]
"#;
    let mut config: Config = toml::from_str(toml).expect("config parses");
    assert!(
        config.general.keybindings.detach_instance.is_none(),
        "precondition: the saved file has no detach_instance"
    );

    config.normalize();

    let binding = config
        .general
        .keybindings
        .detach_instance
        .expect("normalize fills in the new binding");
    assert_eq!(binding, KeyBinding::Single("Alt+D".to_string()));

    // Bindings the file did set must survive untouched.
    assert_eq!(
        config.general.keybindings.quit,
        Some(KeyBinding::Single("Alt+Q".to_string()))
    );
}
