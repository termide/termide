//! The open projects as buttons in the menu bar, between the menu titles and
//! the indicators.
//!
//! Every button is a bare `name`, kept apart by a dim `" | "` that belongs
//! to no button of its own. Each opens the menu of what can be done with its
//! project, as a menu title opens its dropdown. The strip starts two columns
//! after the menu titles, so it reads as a block of its own. When the
//! names do not fit, they lose their start, and the room is shared fairly:
//! a short name keeps what it needs and the long ones split what is left.
//! No name is cut to a scrap that names nothing: buttons drop out first — the
//! one the user acts on, the current project and the ones that wait stay
//! longest. The current project's name is the last to be cut.
//!
//! Once not every project fits beside the Projects title, the title leaves
//! its room to them, and the strip ends with a button that opens the Projects
//! menu in its stead: `+N▾`, counting the hidden projects, 🔔 in front when
//! one of them waits, or a bare `▾` when none is hidden after all.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// An open project as the menu bar shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectButton {
    /// What the button reads: the project's directory name, with its parent
    /// when another open project has the same name.
    pub name: String,
    /// The project on screen.
    pub current: bool,
    /// A panel of this project, open in the background, waits for the user.
    pub attention: bool,
    /// Not loaded yet and opened by another instance since: drawn crossed
    /// out.
    pub taken: bool,
    /// Selected in the open menu or held by the mouse: the user acts on it,
    /// so it never drops out while another can.
    pub selected: bool,
}

impl ProjectButton {
    /// Nothing about the button asks for it to stay when room runs out.
    fn can_drop_first(&self) -> bool {
        !(self.selected || self.current || self.attention)
    }
}

/// A button placed in the bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedButton {
    /// Which of the buttons given this is.
    pub index: usize,
    /// First column of the button's label.
    pub x: u16,
    /// The text drawn: the name, after its attention mark when it waits.
    pub label: String,
}

impl PlacedButton {
    /// Columns the button covers.
    pub fn range(&self) -> std::ops::Range<u16> {
        self.x..self.x + self.label.width() as u16
    }
}

/// The buttons as they fit in the bar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectStrip {
    /// The buttons shown, in list order.
    pub buttons: Vec<PlacedButton>,
    /// The button that opens the Projects menu in place of its title, and
    /// its first column.
    pub menu_button: Option<(u16, String)>,
}

/// A cut name keeps at least this many columns, or its button is not shown:
/// a scrap such as `…ry` names no project and only crowds the bar.
const MIN_NAME_WIDTH: usize = 6;

/// What precedes the name of a project that waits, as icons precede text
/// elsewhere.
fn mark(attention: bool) -> String {
    if attention {
        format!("{} ", termide_core::attention_mark())
    } else {
        String::new()
    }
}

/// `name` cut from its start to at most `width` columns, `…` in front.
fn cut_start(name: &str, width: usize) -> String {
    if name.width() <= width {
        return name.to_string();
    }
    let mut tail: Vec<char> = Vec::new();
    let mut used = 1; // the ellipsis
    for ch in name.chars().rev() {
        let w = ch.width().unwrap_or(0);
        if used + w > width {
            break;
        }
        used += w;
        tail.push(ch);
    }
    std::iter::once('…').chain(tail.into_iter().rev()).collect()
}

/// What keeps two buttons apart: a dim separator, not part of either.
pub const SEPARATOR: &str = " | ";

/// Name widths for `buttons` (indices into `all`) to fit `avail` columns,
/// or `None` when they do not fit even cut to the minimum. The current
/// project's name gives way after the others, and not at all while a button
/// that could drop out instead is among them.
fn share(all: &[ProjectButton], buttons: &[usize], avail: usize) -> Option<Vec<usize>> {
    let needs: Vec<usize> = buttons.iter().map(|&i| all[i].name.width()).collect();
    let fixed: usize = buttons
        .iter()
        .map(|&i| mark(all[i].attention).width())
        .sum::<usize>()
        + buttons.len().saturating_sub(1) * SEPARATOR.width();
    let budget = avail.checked_sub(fixed)?;
    if needs.iter().sum::<usize>() <= budget {
        return Some(needs);
    }
    let mut floors: Vec<usize> = needs.iter().map(|&n| n.min(MIN_NAME_WIDTH)).collect();
    let mut spare = budget.checked_sub(floors.iter().sum())?;
    if let Some(at) = buttons.iter().position(|&i| all[i].current) {
        let grow = (needs[at] - floors[at]).min(spare);
        floors[at] += grow;
        spare -= grow;
        if floors[at] < needs[at] && buttons.iter().any(|&i| all[i].can_drop_first()) {
            return None;
        }
    }
    // The widest cap every name can share: names shorter than it keep their
    // width, the rest are cut to it.
    let budget = spare + floors.iter().sum::<usize>();
    let width = |at: usize, cap: usize| needs[at].min(cap).max(floors[at]);
    let used = |cap: usize| (0..needs.len()).map(|at| width(at, cap)).sum::<usize>();
    let mut cap = MIN_NAME_WIDTH;
    while used(cap + 1) <= budget {
        cap += 1;
    }
    let mut spare = budget - used(cap);
    Some(
        (0..needs.len())
            .map(|at| {
                let shown = width(at, cap);
                if width(at, cap + 1) > shown && spare > 0 {
                    spare -= 1;
                    shown + 1
                } else {
                    shown
                }
            })
            .collect(),
    )
}

/// Place the buttons `kept` (indices into `all`), their names cut to
/// `names` columns, from column `start`; the column after the last.
fn place(
    all: &[ProjectButton],
    kept: &[usize],
    names: Vec<usize>,
    start: u16,
) -> (Vec<PlacedButton>, u16) {
    let mut x = start;
    let mut placed = Vec::with_capacity(kept.len());
    for (step, (&index, name_width)) in kept.iter().zip(names).enumerate() {
        let button = &all[index];
        // The separator stands between two buttons: it belongs to
        // neither, so neither its columns nor its colour are theirs.
        if step > 0 {
            x += SEPARATOR.width() as u16;
        }
        let label = format!(
            "{}{}",
            mark(button.attention),
            cut_start(&button.name, name_width)
        );
        let label_width = label.width() as u16;
        placed.push(PlacedButton { index, x, label });
        x += label_width;
    }
    (placed, x)
}

/// Lay all of `buttons` out in `width` columns from column `start`, beside
/// the Projects title; `None` when one would have to drop out. A single
/// project gets its button too: its menu opens there.
pub fn fit_all_projects(
    buttons: &[ProjectButton],
    start: u16,
    width: usize,
) -> Option<ProjectStrip> {
    let all: Vec<usize> = (0..buttons.len()).collect();
    let names = share(buttons, &all, width)?;
    Some(ProjectStrip {
        buttons: place(buttons, &all, names, start).0,
        menu_button: None,
    })
}

/// Lay `buttons` out in `width` columns from column `start` with no Projects
/// title before them: those that fit, then the button that opens the
/// Projects menu. Empty when there is no room for even one project.
pub fn fit_projects_without_title(
    buttons: &[ProjectButton],
    start: u16,
    width: usize,
) -> ProjectStrip {
    let rank = |i: usize| {
        let button = &buttons[i];
        if button.selected {
            0
        } else if button.current {
            1
        } else if button.attention {
            2
        } else {
            3
        }
    };
    let mut kept: Vec<usize> = (0..buttons.len()).collect();
    while !kept.is_empty() {
        let hidden = buttons.len() - kept.len();
        let waiting = (0..buttons.len()).any(|i| buttons[i].attention && !kept.contains(&i));
        let menu_button = if hidden > 0 {
            format!("{}+{hidden}▾", mark(waiting))
        } else {
            "▾".to_string()
        };
        let fitted = width
            .checked_sub(1 + menu_button.width())
            .and_then(|avail| share(buttons, &kept, avail));
        if let Some(names) = fitted {
            let (placed, end) = place(buttons, &kept, names, start);
            return ProjectStrip {
                buttons: placed,
                menu_button: Some((end + 1, menu_button)),
            };
        }
        // Drop the least needed: others before the ones that wait, then the
        // current project, the selected one last; the later in the list
        // first.
        let drop = (0..kept.len())
            .max_by_key(|&k| (rank(kept[k]), kept[k]))
            .expect("kept is not empty");
        kept.remove(drop);
    }
    ProjectStrip::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(name: &str) -> ProjectButton {
        ProjectButton {
            name: name.to_string(),
            current: false,
            attention: false,
            taken: false,
            selected: false,
        }
    }

    fn labels(strip: &ProjectStrip) -> Vec<&str> {
        strip.buttons.iter().map(|b| b.label.as_str()).collect()
    }

    /// The strip beside the title, as every button fits.
    fn fit(buttons: &[ProjectButton], start: u16, width: usize) -> ProjectStrip {
        fit_all_projects(buttons, start, width).expect("every button fits")
    }

    fn menu_button(strip: &ProjectStrip) -> Option<&str> {
        strip.menu_button.as_ref().map(|(_, text)| text.as_str())
    }

    #[test]
    fn no_project_shows_no_buttons() {
        assert_eq!(fit(&[], 0, 80), ProjectStrip::default());
        let strip = fit_projects_without_title(&[], 0, 80);
        assert_eq!(strip, ProjectStrip::default());
    }

    /// The current project's button is a bare name like the others, a
    /// single project's too.
    #[test]
    fn the_current_project_is_a_bare_name() {
        let mut current = button("termide");
        current.current = true;
        let strip = fit(std::slice::from_ref(&current), 4, 80);
        assert_eq!(labels(&strip), ["termide"]);
        assert_eq!(strip.buttons[0].x, 4);

        let strip = fit(&[current, button("web")], 0, 13);
        assert_eq!(labels(&strip), ["termide", "web"]);
        assert_eq!(strip.buttons[1].x, 10);
    }

    #[test]
    fn buttons_that_fit_stand_separator_apart_from_the_start() {
        let strip = fit(&[button("one"), button("two")], 10, 80);
        assert_eq!(labels(&strip), ["one", "two"]);
        assert_eq!(strip.buttons[0].x, 10);
        assert_eq!(strip.buttons[1].x, 16);
        assert_eq!(strip.menu_button, None);
    }

    #[test]
    fn long_names_lose_their_start_and_short_ones_stay_whole() {
        // 3 buttons: 2 separators of 3, 19 left for names: "web" keeps 3,
        // the long ones share 16.
        let strip = fit(
            &[
                button("termide-agent"),
                button("web"),
                button("termide-links"),
            ],
            0,
            25,
        );
        assert_eq!(labels(&strip), ["…e-agent", "web", "…e-links"]);
        let used: usize =
            strip.buttons.iter().map(|b| b.label.width()).sum::<usize>() + 2 * SEPARATOR.width();
        assert_eq!(used, 25);
    }

    #[test]
    fn spare_columns_go_to_the_first_cut_names() {
        let strip = fit(&[button("abcdefghi"), button("jklmnopqr")], 0, 18);
        // 3 for the separator, 15 for names: 8 + 7.
        assert_eq!(labels(&strip), ["…cdefghi", "…mnopqr"]);
    }

    #[test]
    fn the_bell_stays_whole_when_the_name_is_cut() {
        let mut waiting = button("termide-agent");
        waiting.attention = true;
        let strip = fit(&[waiting, button("other")], 0, 20);
        let mark = mark(true);
        assert!(strip.buttons[0].label.starts_with(&mark));
        assert!(strip.buttons[0].label[mark.len()..].starts_with('…'));
    }

    #[test]
    fn without_room_the_others_drop_out_before_the_current_and_waiting_ones() {
        let mut current = button("cur");
        current.current = true;
        let mut waiting = button("wait");
        waiting.attention = true;
        let buttons = [button("aaaa"), current, button("bbbb"), waiting];
        // Room for two short buttons and "+2▾", not for three and "+1▾".
        let strip = fit_projects_without_title(&buttons, 0, 16);
        let shown: Vec<usize> = strip.buttons.iter().map(|b| b.index).collect();
        assert_eq!(shown, [1, 3]);
        assert_eq!(menu_button(&strip), Some("+2▾"));
    }

    #[test]
    fn a_button_drops_out_rather_than_be_cut_to_a_scrap() {
        let buttons = ["storefront", "newsletter", "dashboards"].map(button);
        // Three names of six columns and two separators.
        let strip = fit(&buttons, 0, 24);
        assert_eq!(labels(&strip), ["…front", "…etter", "…oards"]);
        assert_eq!(fit_all_projects(&buttons, 0, 23), None);
        let strip = fit_projects_without_title(&buttons, 0, 23);
        assert_eq!(labels(&strip), ["…refront", "…sletter"]);
        assert_eq!(strip.menu_button, Some((20, "+1▾".to_string())));
    }

    /// The Projects menu keeps a button even when every project fits: its
    /// title is not on the bar.
    #[test]
    fn without_the_title_the_menu_button_is_always_there() {
        let strip = fit_projects_without_title(&[button("one"), button("two")], 4, 80);
        assert_eq!(labels(&strip), ["one", "two"]);
        assert_eq!(strip.menu_button, Some((14, "▾".to_string())));
    }

    #[test]
    fn the_menu_button_rings_for_a_hidden_project_that_waits() {
        let mut current = button("storefront");
        current.current = true;
        let mut waiting = button("newsletter");
        waiting.attention = true;
        let strip = fit_projects_without_title(&[current, waiting], 0, 17);
        assert_eq!(labels(&strip), ["storefront"]);
        assert_eq!(
            menu_button(&strip),
            Some(format!("{}+1▾", mark(true)).as_str())
        );
    }

    #[test]
    fn the_current_name_is_cut_after_the_others() {
        let mut current = button("storefront");
        current.current = true;
        let mut other = button("newsletter");
        let shown = |other: &ProjectButton, width| {
            let buttons = [current.clone(), other.clone()];
            let strip = fit_projects_without_title(&buttons, 0, width);
            labels(&strip)
                .iter()
                .map(|l| l.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(&other, 22), ["storefront", "…letter"]);
        assert_eq!(shown(&other, 21), ["storefront", "…etter"]);
        // The other drops out before the current name is touched …
        assert_eq!(shown(&other, 20), ["storefront"]);
        // … unless it waits: then the current name gives way to it.
        other.attention = true;
        let mark = mark(true);
        let waiting = format!("{mark}…etter");
        assert_eq!(shown(&other, 20 + mark.width()), ["…orefront", &waiting]);
    }

    #[test]
    fn the_selected_button_outlasts_the_current_one() {
        let mut current = button("cur");
        current.current = true;
        let mut selected = button("sel");
        selected.selected = true;
        let buttons = [current, button("aaaa"), selected];
        // Room for one short button and "+2▾" only.
        let strip = fit_projects_without_title(&buttons, 0, 8);
        let shown: Vec<usize> = strip.buttons.iter().map(|b| b.index).collect();
        assert_eq!(shown, [2]);
    }

    #[test]
    fn no_room_even_for_the_current_project_shows_nothing() {
        let mut current = button("cur");
        current.current = true;
        // "+1▾" leaves no column for a name cut to the minimum.
        let strip = fit_projects_without_title(&[current, button("other")], 0, 3);
        assert_eq!(strip, ProjectStrip::default());
    }

    #[test]
    fn a_lone_project_is_not_cut_to_a_scrap() {
        let long = [button("inventory")];
        assert_eq!(labels(&fit(&long, 0, 6)), ["…ntory"]);
        assert_eq!(fit_all_projects(&long, 0, 5), None);
        // "▾" and the column before it take two.
        let strip = fit_projects_without_title(&long, 0, 8);
        assert_eq!(labels(&strip), ["…ntory"]);
        let strip = fit_projects_without_title(&long, 0, 7);
        assert_eq!(strip, ProjectStrip::default());
        assert_eq!(labels(&fit(&[button("web")], 0, 3)), ["web"]);
    }

    #[test]
    fn the_separator_belongs_to_no_button() {
        let strip = fit(&[button("one"), button("two"), button("three")], 0, 80);
        assert_eq!(strip.buttons[0].x, 0);
        assert_eq!(strip.buttons[1].x, SEPARATOR.width() as u16 + 3);
        assert_eq!(strip.buttons[2].x, (SEPARATOR.width() * 2 + 6) as u16);
        // Nothing of a button covers the separator between it and the next.
        for pair in strip.buttons.windows(2) {
            assert_eq!(pair[0].range().end + SEPARATOR.width() as u16, pair[1].x);
        }
    }
}
