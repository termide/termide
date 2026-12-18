use super::*;

fn menu(text: &str) -> MenuSettings {
    toml::from_str::<Config>(text).unwrap().menu
}

#[test]
fn without_the_key_every_menu_is_shown_in_the_usual_order() {
    assert_eq!(
        menu("").bar(),
        [
            "bookmarks",
            "commands",
            "windows",
            "ai",
            "options",
            "projects"
        ]
    );
}

#[test]
fn the_list_hides_and_orders_options_and_projects_stay_last() {
    let bar =
        menu("[menu]\nitems = [\"projects\", \"Windows\", \"x\", \"bookmarks\", \"windows\"]\n")
            .bar();
    assert_eq!(bar, ["windows", "bookmarks", "options", "projects"]);
}

#[test]
fn options_moves_but_is_never_hidden_and_projects_stays_last() {
    let bar = menu("[menu]\nitems = [\"options\", \"ai\", \"projects\"]\n").bar();
    assert_eq!(bar, ["options", "ai", "projects"]);
    assert_eq!(menu("[menu]\nitems = []\n").bar(), ["options", "projects"]);
    let mut menus = MenuSettings::default();
    menus.set_shown("options", false);
    menus.set_shown("projects", false);
    assert_eq!(menus, MenuSettings::default());
}

#[test]
fn a_menu_shown_again_takes_its_default_place() {
    let mut menu = MenuSettings::default();
    menu.set_shown("ai", false);
    menu.set_shown("commands", false);
    assert_eq!(menu.items, ["bookmarks", "windows", "options"]);
    assert!(!menu.shows("ai"));
    menu.set_shown("commands", true);
    assert_eq!(menu.items, ["bookmarks", "commands", "windows", "options"]);
    // Options moved first stays there; AI comes back before it.
    menu.items = vec!["options".into(), "bookmarks".into()];
    menu.set_shown("ai", true);
    assert_eq!(menu.items, ["ai", "options", "bookmarks"]);
}
