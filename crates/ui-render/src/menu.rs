//! Menu bar rendering.
//!
//! Provides menu item definitions, color utilities, and menu rendering.

use chrono::Local;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
    Frame,
};
use unicode_width::UnicodeWidthStr;

use termide_i18n as i18n;
use termide_system_monitor::{format_net_speed, BatteryInfo, RamUnit};
use termide_theme::Theme;
use termide_ui::str_display_width;

use crate::project_strip::{
    fit_all_projects, fit_some_projects, ProjectButton, ProjectStrip, SEPARATOR,
};

/// Parameters for rendering the menu bar.
pub struct MenuRenderParams<'a> {
    pub theme: &'a Theme,
    pub selected_menu_item: Option<usize>,
    pub menu_open: bool,
    pub cpu_usage: u8,
    pub ram_percent: u8,
    pub ram_value: String,
    pub ram_unit: RamUnit,
    /// Network download rate in bytes per second
    pub net_down_rate: u64,
    /// Network upload rate in bytes per second
    pub net_up_rate: u64,
    /// Battery info, if available on this system
    pub battery: Option<BatteryInfo>,
    /// The open projects, in the order the menus list them. A waiting one
    /// that has no button on screen marks the Projects title instead.
    pub projects: &'a [ProjectButton],
}

/// Menu labels cached per UI language. Recomputed (and leaked) when the
/// language changes so a runtime switch updates the top-level menu. Language
/// changes are rare, so leaking a small `Vec` per switch is acceptable and
/// keeps the `&'static` contract the hot-path callers rely on. The fast path is
/// a single atomic load via [`i18n::language_generation`] — no allocation.
static CACHED_MENU_ITEMS: std::sync::RwLock<Option<(u64, &'static Vec<String>)>> =
    std::sync::RwLock::new(None);

fn compute_menu_items() -> Vec<String> {
    let t = i18n::t();
    vec![
        t.menu_bookmarks().to_string(),
        t.menu_commands().to_string(),
        t.menu_windows().to_string(),
        t.menu_ai().to_string(),
        // Next to Projects, on the right where the eye looks for it.
        t.menu_options().to_string(),
        // Last, so that the open projects' buttons follow it.
        t.menu_projects().to_string(),
    ]
}

/// Get menu items with translations for the current language.
pub fn get_menu_items() -> &'static Vec<String> {
    let generation = i18n::language_generation();
    // `(u64, &'static …)` is `Copy`, so matching on `*guard` copies the static
    // reference out — no borrow of the guard escapes.
    if let Ok(guard) = CACHED_MENU_ITEMS.read() {
        if let Some((cached_gen, items)) = *guard {
            if cached_gen == generation {
                return items;
            }
        }
    }
    let mut guard = CACHED_MENU_ITEMS
        .write()
        .expect("menu items cache poisoned");
    // Re-check: another thread may have rebuilt it between the locks.
    if let Some((cached_gen, items)) = *guard {
        if cached_gen == generation {
            return items;
        }
    }
    let leaked: &'static Vec<String> = Box::leak(Box::new(compute_menu_items()));
    *guard = Some((generation, leaked));
    leaked
}

/// Number of menu items. A menu's index identifies it wherever the bar
/// shows it; [`menu_bar_order`] gives the order it shows them in.
pub const MENU_ITEM_COUNT: usize = 6;

/// The config name of each menu, by index.
const MENU_NAMES: [&str; MENU_ITEM_COUNT] = [
    "bookmarks",
    "commands",
    "windows",
    "ai",
    "options",
    "projects",
];

/// The menus of the bar, by index, in the order it shows them.
static MENU_BAR: std::sync::RwLock<Option<Vec<usize>>> = std::sync::RwLock::new(None);

/// Bumped when [`MENU_BAR`] changes, so the cached layouts are rebuilt.
static MENU_BAR_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The indicators of the bar, by navigation index, in the order it shows
/// them.
static INDICATOR_BAR: std::sync::RwLock<Option<Vec<usize>>> = std::sync::RwLock::new(None);

const DEFAULT_INDICATORS: [usize; 5] = [
    INDICATOR_NET_INDEX,
    INDICATOR_BATTERY_INDEX,
    INDICATOR_RAM_INDEX,
    INDICATOR_CPU_INDEX,
    INDICATOR_CLOCK_INDEX,
];

/// The config name of indicator `index`.
pub fn indicator_name_of(index: usize) -> Option<&'static str> {
    match index {
        INDICATOR_NET_INDEX => Some("net"),
        INDICATOR_BATTERY_INDEX => Some("battery"),
        INDICATOR_RAM_INDEX => Some("ram"),
        INDICATOR_CPU_INDEX => Some("cpu"),
        INDICATOR_CLOCK_INDEX => Some("clock"),
        _ => None,
    }
}

/// Make the bar show the indicators of `order`, by navigation index, in that
/// order.
pub fn set_indicator_order(order: Vec<usize>) {
    *INDICATOR_BAR.write().expect("indicator bar poisoned") = Some(order);
}

/// The indicators the bar shows where they fit, by navigation index, in its
/// order.
pub fn indicator_order() -> Vec<usize> {
    INDICATOR_BAR
        .read()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or_else(|| DEFAULT_INDICATORS.to_vec())
}

/// The index of the menu named `name` in the config.
pub fn menu_index_of(name: &str) -> Option<usize> {
    MENU_NAMES.iter().position(|&known| known == name)
}

/// The config name of menu `index`.
pub fn menu_name_of(index: usize) -> Option<&'static str> {
    MENU_NAMES.get(index).copied()
}

/// Make the bar show the menus and the indicators `menus` gives, in its
/// order.
pub fn set_menu_bar(menus: &termide_config::MenuSettings) {
    set_menu_bar_order(
        menus
            .bar()
            .iter()
            .filter_map(|n| menu_index_of(n))
            .collect(),
    );
    set_indicator_order(
        menus
            .indicator_bar()
            .into_iter()
            .filter_map(|name| {
                DEFAULT_INDICATORS
                    .into_iter()
                    .find(|&index| indicator_name_of(index) == Some(name))
            })
            .collect(),
    );
}

/// Make the bar show the menus of `order`, by index, in that order.
pub fn set_menu_bar_order(order: Vec<usize>) {
    let mut guard = MENU_BAR.write().expect("menu bar poisoned");
    if guard.as_deref().unwrap_or(&DEFAULT_ORDER) != order.as_slice() {
        *guard = Some(order);
        MENU_BAR_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

const DEFAULT_ORDER: [usize; MENU_ITEM_COUNT] = [0, 1, 2, 3, 4, 5];

/// The menus the bar shows, by index, in its order.
pub fn menu_bar_order() -> Vec<usize> {
    MENU_BAR
        .read()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or_else(|| DEFAULT_ORDER.to_vec())
}

/// The first menu of the bar, where opening the menu bar starts.
pub fn first_menu() -> usize {
    menu_bar_order()[0]
}

/// Whether the bar shows menu `index`.
pub fn menu_shown(index: usize) -> bool {
    menu_bar_order().contains(&index)
}

/// Whether menu `index` can be moved along the bar: all but Projects, which
/// stays last, before the open projects' buttons.
pub fn menu_movable(index: usize) -> bool {
    index < MENU_ITEM_COUNT && index != PROJECTS_MENU_INDEX
}

/// Number of indicators (net, cpu, ram, clock, battery + disk in status bar)
pub const MENU_INDICATOR_COUNT: usize = 6;

/// Total navigation positions: menu items + indicators
pub const MENU_TOTAL_COUNT: usize = MENU_ITEM_COUNT + MENU_INDICATOR_COUNT;

/// Virtual navigation index for the network (↓/↑) indicator
pub const INDICATOR_NET_INDEX: usize = MENU_ITEM_COUNT;
/// Virtual navigation index for the CPU indicator
pub const INDICATOR_CPU_INDEX: usize = MENU_ITEM_COUNT + 1;
/// Virtual navigation index for the RAM indicator
pub const INDICATOR_RAM_INDEX: usize = MENU_ITEM_COUNT + 2;
/// Virtual navigation index for the clock indicator
pub const INDICATOR_CLOCK_INDEX: usize = MENU_ITEM_COUNT + 3;
/// Index of the battery indicator, which opens nothing: Left/Right pass it
pub const INDICATOR_BATTERY_INDEX: usize = MENU_ITEM_COUNT + 4;
/// Virtual navigation index for the disk indicator (status bar)
pub const INDICATOR_DISK_INDEX: usize = MENU_ITEM_COUNT + 5;

/// Navigation index of the first project button; project button `i` (in
/// the order of [`MenuRenderParams::projects`]) is `PROJECT_BUTTON_BASE + i`.
/// Placed after the fixed positions so their indices never move; the order
/// they are walked in is [`MenuBarLayout::nav_order`].
pub const PROJECT_BUTTON_BASE: usize = MENU_TOTAL_COUNT;

/// The project button a navigation index stands for.
pub fn project_button_of(menu_index: usize) -> Option<usize> {
    menu_index.checked_sub(PROJECT_BUTTON_BASE)
}

/// Index of Bookmarks menu item
pub const BOOKMARKS_MENU_INDEX: usize = 0;

/// Index of Commands menu item
pub const COMMANDS_MENU_INDEX: usize = 1;

/// Index of Windows menu item
pub const WINDOWS_MENU_INDEX: usize = 2;

/// Index of the AI menu item
pub const AI_MENU_INDEX: usize = 3;

/// Index of Options menu item: by default just before Projects; it moves
/// but is never hidden.
pub const OPTIONS_MENU_INDEX: usize = 4;

/// Index of Projects menu item: the last title, just before the open
/// projects' buttons.
pub const PROJECTS_MENU_INDEX: usize = 5;

/// Pre-computed x positions and widths for all menu items, by index.
/// Avoids repeated `get_menu_items()` allocations in hot paths.
#[derive(Clone)]
pub struct MenuLayout {
    /// X position of each menu item; a hidden one has none of its own and
    /// gets the left edge, should anything open it
    pub x_positions: [u16; MENU_ITEM_COUNT],
    /// Width of each menu item, zero for a hidden one
    pub widths: [u16; MENU_ITEM_COUNT],
    /// The menus shown, by index, in the order of the bar
    pub order: Vec<usize>,
    /// Total width used by all menu items (including separators)
    pub total_width: usize,
}

/// The language and menu bar generations the cached layout was built for.
type LayoutGeneration = (u64, u64);

/// The layout with a plain Projects title, cached. Widths depend on the
/// translated labels, so it is rebuilt (and leaked) alongside
/// [`get_menu_items`] on a language switch; see that function for the
/// leak/`&'static` rationale.
static CACHED_LAYOUT: std::sync::RwLock<Option<(LayoutGeneration, &'static MenuLayout)>> =
    std::sync::RwLock::new(None);

/// What the title of the Projects menu shows beside its name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProjectsTitle {
    /// How many projects are open, when not all of them have a button on
    /// screen.
    pub count: Option<usize>,
    /// The attention mark: a waiting project has no button on screen.
    pub marked: bool,
}

impl ProjectsTitle {
    /// What precedes the name, as icons precede text elsewhere.
    fn mark(self) -> String {
        if self.marked {
            format!("{} ", termide_core::attention_mark())
        } else {
            String::new()
        }
    }

    /// What follows the name.
    fn suffix(self) -> String {
        self.count
            .map_or_else(String::new, |count| format!(" {count}▾"))
    }

    fn extra_width(self) -> usize {
        str_display_width(&self.mark()) + str_display_width(&self.suffix())
    }
}

/// The [`ProjectsTitle`] of the menu bar last drawn. The mark and the count
/// widen the title, so every position lookup (clicks, dropdown anchors)
/// follows what is on screen.
static PROJECTS_TITLE: std::sync::RwLock<ProjectsTitle> = std::sync::RwLock::new(ProjectsTitle {
    count: None,
    marked: false,
});

impl MenuLayout {
    fn build(order: &[usize]) -> MenuLayout {
        let menu_items = get_menu_items();
        let mut x_positions = [1u16; MENU_ITEM_COUNT];
        let mut widths = [0u16; MENU_ITEM_COUNT];
        let mut x = 1u16; // initial " " padding

        for &i in order {
            let Some(item) = menu_items.get(i) else {
                continue;
            };
            x_positions[i] = x;
            widths[i] = str_display_width(item) as u16;
            x += widths[i] + 2; // item + "  " separator
        }

        let total_width = x as usize - 1; // subtract trailing separator overshoot
        MenuLayout {
            x_positions,
            widths,
            order: order.to_vec(),
            total_width,
        }
    }

    /// The shown menu whose title covers column `x`.
    pub fn menu_at(&self, x: u16) -> Option<usize> {
        self.order.iter().copied().find(|&i| {
            let start = self.x_positions[i];
            x >= start && x < start + self.widths[i]
        })
    }

    /// The layout of the menu bar as last drawn.
    pub fn compute() -> Self {
        let drawn = PROJECTS_TITLE.read().map_or_else(|e| **e.get_ref(), |t| *t);
        Self::with_title(drawn)
    }

    /// The layout with the Projects title shown as `title`. Projects is the
    /// last menu of the bar, so no other one moves.
    fn with_title(title: ProjectsTitle) -> Self {
        let mut layout = Self::plain().clone();
        let extra = title.extra_width();
        layout.widths[PROJECTS_MENU_INDEX] += extra as u16;
        layout.total_width += extra;
        layout
    }

    /// The layout with a plain Projects title.
    fn plain() -> &'static Self {
        let generation = (
            i18n::language_generation(),
            MENU_BAR_GENERATION.load(std::sync::atomic::Ordering::Relaxed),
        );
        if let Ok(guard) = CACHED_LAYOUT.read() {
            if let Some((cached_gen, layout)) = *guard {
                if cached_gen == generation {
                    return layout;
                }
            }
        }
        let mut guard = CACHED_LAYOUT.write().expect("menu layout cache poisoned");
        if let Some((cached_gen, layout)) = *guard {
            if cached_gen == generation {
                return layout;
            }
        }
        let layout: &'static MenuLayout = Box::leak(Box::new(Self::build(&menu_bar_order())));
        *guard = Some((generation, layout));
        layout
    }
}

/// Calculate x position of a menu item by index.
/// Used for positioning submenus next to their parent menu item.
pub fn get_menu_item_x_position(menu_index: usize) -> u16 {
    MenuLayout::compute().x_positions[menu_index.min(MENU_ITEM_COUNT - 1)]
}

/// Pick the battery indicator icon based on AC state.
fn battery_icon(info: BatteryInfo) -> &'static str {
    if info.charging {
        "⚡"
    } else {
        "🔋"
    }
}

/// Choose color indicator by load level
/// < 50% - green (success)
/// 50-75% - yellow (warning)
/// > 75% - red (error)
pub fn resource_color(usage: u8, theme: &Theme) -> Color {
    if usage > 75 {
        theme.error
    } else if usage >= 50 {
        theme.warning
    } else {
        theme.success
    }
}

/// The time the menu bar's clock shows now.
pub fn clock_text() -> String {
    Local::now().format("%H:%M").to_string()
}

/// An indicator on the right of the menu bar.
#[derive(Debug, Clone)]
struct Indicator {
    /// Its navigation index.
    index: usize,
    text: String,
    /// The most columns it may come to take as its value changes.
    reserved: usize,
}

/// The indicators the bar has room for, in its order.
#[derive(Debug, Clone, Default)]
struct Indicators {
    shown: Vec<Indicator>,
    /// The most columns they may come to take as their values change.
    reserved: usize,
}

/// The widest a percentage indicator gets, so that a load reaching three
/// digits does not push a neighbour off the bar.
const PERCENT_RESERVE: usize = "CPU 100% ".len();
/// The same for the battery, whose icon takes two columns.
const BATTERY_RESERVE: usize = 2 + "100% ".len();

impl Indicators {
    /// The indicators of `order` that fit in `room` columns: the leftmost go
    /// first, and which ones do follows the width alone, not their values.
    /// RAM shows its percentage where the amounts don't fit, or where they
    /// would push CPU or the clock off.
    fn fitting(params: &MenuRenderParams, order: &[usize], room: usize) -> Self {
        let all = |ram_amounts| -> Vec<Indicator> {
            order
                .iter()
                .filter_map(|&index| indicator(params, index, ram_amounts))
                .collect()
        };
        let whole = Self::rightmost(all(true), room);
        let short = Self::rightmost(all(false), room);
        let matters = |indicators: &Self| {
            indicators
                .shown
                .iter()
                .filter(|i| {
                    matches!(
                        i.index,
                        INDICATOR_RAM_INDEX | INDICATOR_CPU_INDEX | INDICATOR_CLOCK_INDEX
                    )
                })
                .count()
        };
        if matters(&short) > matters(&whole) {
            short
        } else {
            whole
        }
    }

    /// Those of `all` that fit in `room` columns, counted from the right up
    /// to the first that does not.
    fn rightmost(mut all: Vec<Indicator>, room: usize) -> Self {
        let mut reserved = 0;
        let mut first = all.len();
        while first > 0 && reserved + all[first - 1].reserved <= room {
            first -= 1;
            reserved += all[first].reserved;
        }
        Self {
            shown: all.split_off(first),
            reserved,
        }
    }

    fn width(&self) -> usize {
        self.shown.iter().map(|i| i.text.width()).sum()
    }
}

/// The indicator `index` as it reads now; `None` for one this system does
/// not have.
fn indicator(params: &MenuRenderParams, index: usize, ram_amounts: bool) -> Option<Indicator> {
    let (text, reserved) = match index {
        INDICATOR_NET_INDEX => {
            let (down, up) = net_texts(params);
            (down + &up, 0)
        }
        INDICATOR_CPU_INDEX => (format!("CPU {}% ", params.cpu_usage), PERCENT_RESERVE),
        INDICATOR_RAM_INDEX if ram_amounts => {
            let t = i18n::t();
            let unit = match params.ram_unit {
                RamUnit::Gigabytes => t.size_gigabytes(),
                RamUnit::Megabytes => t.size_megabytes(),
            };
            // As wide as with all of the memory in use, so that a digit more
            // does not change what is shown.
            let total = params.ram_value.rsplit('/').next().unwrap_or_default();
            (
                format!("RAM {}{unit} ", params.ram_value),
                format!("RAM {total}/{total}{unit} ").width(),
            )
        }
        INDICATOR_RAM_INDEX => (format!("RAM {}% ", params.ram_percent), PERCENT_RESERVE),
        INDICATOR_BATTERY_INDEX => {
            let battery = params.battery?;
            let icon = battery_icon(battery);
            (format!("{icon}{}% ", battery.percent), BATTERY_RESERVE)
        }
        INDICATOR_CLOCK_INDEX => (format!(" {} ", clock_text()), 0),
        _ => return None,
    };
    Some(Indicator {
        index,
        reserved: reserved.max(text.width()),
        text,
    })
}

/// The two parts of the network indicator, coloured apart.
fn net_texts(params: &MenuRenderParams) -> (String, String) {
    (
        format!("↓{} ", format_net_speed(params.net_down_rate)),
        format!("↑{} ", format_net_speed(params.net_up_rate)),
    )
}

/// Where everything in the menu bar goes. Drawing, clicks and keyboard
/// navigation all read this one layout.
#[derive(Debug, Clone)]
pub struct MenuBarLayout {
    /// The menus shown, by index, in their order.
    pub menus: Vec<usize>,
    pub projects_title: ProjectsTitle,
    /// The project buttons that fit.
    pub projects: ProjectStrip,
    /// Where the indicators start.
    indicators_start: u16,
    indicators: Indicators,
}

impl MenuBarLayout {
    /// The navigation indices in the order Left/Right walk them: the menu
    /// titles, the project buttons on screen, then the indicators shown and
    /// the disk one of the status bar.
    pub fn nav_order(&self) -> Vec<usize> {
        self.menus
            .iter()
            .copied()
            .chain(
                self.projects
                    .buttons
                    .iter()
                    .map(|button| PROJECT_BUTTON_BASE + button.index),
            )
            .chain(
                self.indicators
                    .shown
                    .iter()
                    .map(|indicator| indicator.index)
                    .filter(|&index| index != INDICATOR_BATTERY_INDEX),
            )
            .chain(std::iter::once(INDICATOR_DISK_INDEX))
            .collect()
    }

    /// The columns of each indicator shown, with its navigation index.
    fn indicator_ranges(&self) -> impl Iterator<Item = (usize, std::ops::Range<u16>)> + '_ {
        self.indicators
            .shown
            .iter()
            .scan(self.indicators_start, |x, indicator| {
                let start = *x;
                *x += indicator.text.width() as u16;
                Some((indicator.index, start..*x))
            })
    }

    /// The indicator at column `x`, by navigation index.
    pub fn indicator_at(&self, x: u16) -> Option<usize> {
        self.indicator_ranges()
            .find(|(_, range)| range.contains(&x))
            .map(|(index, _)| index)
    }

    /// The first column of indicator `index`, when it is shown.
    pub fn indicator_x(&self, index: usize) -> Option<u16> {
        self.indicator_ranges()
            .find(|(shown, _)| *shown == index)
            .map(|(_, range)| range.start)
    }

    /// The project button at column `x`, as an index into the projects.
    pub fn project_at(&self, x: u16) -> Option<usize> {
        self.projects
            .buttons
            .iter()
            .find(|button| button.range().contains(&x))
            .map(|button| button.index)
    }

    /// The first column of project button `index`, when it is shown.
    pub fn project_x(&self, index: usize) -> Option<u16> {
        self.projects
            .buttons
            .iter()
            .find(|button| button.index == index)
            .map(|button| button.x)
    }
}

/// Lay the menu bar out in `area_width` columns.
pub fn menu_bar_layout(area_width: u16, params: &MenuRenderParams) -> MenuBarLayout {
    let titles_end = |title| 1 + MenuLayout::with_title(title).total_width;
    // The indicators get what the titles leave.
    let order = indicator_order();
    let fit_indicators = |title| {
        Indicators::fitting(
            params,
            &order,
            (area_width as usize).saturating_sub(titles_end(title)),
        )
    };
    // The project buttons get what is left between the two, one column clear
    // of the indicators. The titles end with a two-column gap: the strip
    // starts there, so two blank columns separate it from the last title.
    let strip_width = |title, indicators_width: usize| {
        (area_width as usize)
            .saturating_sub(indicators_width + 1)
            .saturating_sub(titles_end(title))
    };
    let plain = ProjectsTitle::default();
    let fit_all = |indicators_width| {
        fit_all_projects(
            params.projects,
            titles_end(plain) as u16,
            strip_width(plain, indicators_width),
        )
    };
    // Which buttons show, and with them what the title does, is settled by
    // the widest the indicators may get, or both would come and go with the
    // CPU load.
    let indicators = fit_indicators(plain);
    let (projects_title, projects, indicators) = if fit_all(indicators.reserved).is_some() {
        let projects = fit_all(indicators.width()).unwrap_or_default();
        (plain, projects, indicators)
    } else {
        let fit_some = |title| {
            let indicators = fit_indicators(title);
            let projects = fit_some_projects(
                params.projects,
                titles_end(title) as u16,
                strip_width(title, indicators.reserved),
            );
            (title, projects, indicators)
        };
        // A single project needs no counting.
        let counted = ProjectsTitle {
            count: Some(params.projects.len()).filter(|&count| count > 1),
            marked: false,
        };
        let fitted = fit_some(counted);
        let hidden_waits = params.projects.iter().enumerate().any(|(index, project)| {
            project.attention && !fitted.1.buttons.iter().any(|b| b.index == index)
        });
        if hidden_waits {
            fit_some(ProjectsTitle {
                marked: true,
                ..counted
            })
        } else {
            fitted
        }
    };
    let indicators_start = (area_width as usize).saturating_sub(indicators.width()) as u16;
    MenuBarLayout {
        menus: MenuLayout::plain().order.clone(),
        projects_title,
        projects,
        indicators_start,
        indicators,
    }
}

/// Spans filling the bar from column `from` up to column `to`.
fn pad(spans: &mut Vec<Span<'_>>, from: usize, to: usize) {
    if to > from {
        spans.push(Span::raw(" ".repeat(to - from)));
    }
}

/// Render top menu in Midnight Commander style
pub fn render_menu(frame: &mut Frame, area: Rect, params: &MenuRenderParams) {
    let bar = menu_bar_layout(area.width, params);
    if let Ok(mut drawn) = PROJECTS_TITLE.write() {
        *drawn = bar.projects_title;
    }

    // Keyboard-selected style, shared by titles, buttons and indicators
    let selected_style = Style::default()
        .fg(params.theme.selected_fg)
        .bg(params.theme.selected_bg)
        .add_modifier(Modifier::BOLD);
    let is_selected = |index: usize| params.menu_open && params.selected_menu_item == Some(index);

    let mut spans = vec![Span::raw(" ")];
    let items = get_menu_items();
    for (step, &i) in bar.menus.iter().enumerate() {
        let Some(item) = items.get(i) else {
            continue;
        };
        let style = if is_selected(i) {
            selected_style
        } else {
            Style::default().fg(params.theme.accented_fg)
        };

        if i == PROJECTS_MENU_INDEX {
            // A mark, not a colour: several themes (the default included)
            // give menu titles the warning colour already, and a badge
            // reads as the selected item.
            let title = bar.projects_title;
            let text = format!("{}{item}{}", title.mark(), title.suffix());
            spans.push(Span::styled(text, style));
        } else {
            spans.push(Span::styled(item.as_str(), style));
        }
        // The gap after the last title is left to the padding below: the
        // project buttons start two columns after it, so that the strip of
        // projects reads as a block of its own.
        if step + 1 < bar.menus.len() {
            spans.push(Span::raw("  "));
        }
    }
    let mut column: usize = spans.iter().map(|s| s.width()).sum();

    // Project buttons: the current one in the menu titles' colour, the
    // others dimmed; a dim separator keeps them apart.
    let separator = Style::default().fg(params.theme.disabled);
    for (step, button) in bar.projects.buttons.iter().enumerate() {
        if step > 0 {
            let sep_x = button.x as usize - SEPARATOR.width();
            pad(&mut spans, column, sep_x);
            spans.push(Span::styled(SEPARATOR, separator));
            column = button.x as usize;
        }
        pad(&mut spans, column, button.x as usize);
        let project = &params.projects[button.index];
        let style = if is_selected(PROJECT_BUTTON_BASE + button.index) {
            selected_style
        } else if project.current {
            Style::default().fg(params.theme.accented_fg)
        } else {
            Style::default().fg(params.theme.disabled)
        };
        let style = if project.taken {
            style.add_modifier(Modifier::CROSSED_OUT)
        } else {
            style
        };
        spans.push(Span::styled(button.label.clone(), style));
        column = column.max(button.x as usize) + button.label.width();
    }
    pad(&mut spans, column, bar.indicators_start as usize);

    for indicator in bar.indicators.shown {
        let index = indicator.index;
        let pick = |style: Style| {
            if is_selected(index) {
                selected_style
            } else {
                style
            }
        };
        let colour = |colour| Style::default().fg(colour);
        let style = match index {
            INDICATOR_NET_INDEX => {
                let (down, up) = net_texts(params);
                spans.push(Span::styled(down, pick(colour(params.theme.success))));
                spans.push(Span::styled(up, pick(colour(params.theme.warning))));
                continue;
            }
            INDICATOR_CPU_INDEX => colour(resource_color(params.cpu_usage, params.theme)),
            INDICATOR_RAM_INDEX => colour(resource_color(params.ram_percent, params.theme)),
            INDICATOR_BATTERY_INDEX => colour(match params.battery {
                Some(battery) if !battery.charging => {
                    resource_color(100u8.saturating_sub(battery.percent), params.theme)
                }
                _ => params.theme.success,
            }),
            _ => colour(params.theme.fg).add_modifier(Modifier::BOLD),
        };
        spans.push(Span::styled(indicator.text, pick(style)));
    }

    let menu =
        Paragraph::new(Line::from(spans)).style(Style::default().bg(params.theme.accented_bg));

    frame.render_widget(menu, area);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression: the top-level menu was cached at first access and never
    /// rebuilt, so a runtime language switch left it in the old language.
    #[test]
    fn menu_labels_follow_runtime_language_switch() {
        // Each language on this thread only, so the tests beside it keep
        // the process's; the menu cache is shared by every thread all the same.
        let english = i18n::use_language_on_this_thread("en").unwrap();
        let en = get_menu_items().clone();

        let russian = i18n::use_language_on_this_thread("ru").unwrap();
        let ru = get_menu_items().clone();
        assert_ne!(en, ru, "menu labels must change with the language");

        // Layout rebuilds too: each width matches the *current* label, not the
        // first-seen one.
        let layout = MenuLayout::plain();
        for (i, label) in ru.iter().enumerate() {
            assert_eq!(
                layout.widths[i],
                str_display_width(label) as u16,
                "layout width must track the switched language"
            );
        }

        // Switching back restores the original labels.
        drop(russian);
        assert_eq!(*get_menu_items(), en);
        drop(english);
    }

    #[test]
    fn the_mark_and_the_count_widen_the_projects_title_alone() {
        let plain = MenuLayout::with_title(ProjectsTitle::default());
        let title = ProjectsTitle {
            count: Some(12),
            marked: true,
        };
        let wide = MenuLayout::with_title(title);
        let extra = title.mark().width() + " 12▾".width();
        assert_eq!(wide.x_positions, plain.x_positions);
        for i in 0..MENU_ITEM_COUNT {
            let more = if i == PROJECTS_MENU_INDEX { extra } else { 0 };
            assert_eq!(wide.widths[i], plain.widths[i] + more as u16);
        }
        assert_eq!(wide.total_width, plain.total_width + extra);
    }

    #[test]
    fn a_hidden_menu_takes_no_room_and_the_rest_follow_their_order() {
        let order = [
            WINDOWS_MENU_INDEX,
            BOOKMARKS_MENU_INDEX,
            OPTIONS_MENU_INDEX,
            PROJECTS_MENU_INDEX,
        ];
        let layout = MenuLayout::build(&order);
        let full = MenuLayout::build(&DEFAULT_ORDER);
        assert_eq!(layout.widths[AI_MENU_INDEX], 0);
        assert_eq!(layout.widths[COMMANDS_MENU_INDEX], 0);
        assert_eq!(
            layout.x_positions[WINDOWS_MENU_INDEX], 1,
            "first on the bar"
        );
        let windows = layout.x_positions[WINDOWS_MENU_INDEX];
        assert_eq!(
            layout.x_positions[BOOKMARKS_MENU_INDEX],
            windows + layout.widths[WINDOWS_MENU_INDEX] + 2
        );
        assert!(layout.total_width < full.total_width);
        assert_eq!(layout.menu_at(windows), Some(WINDOWS_MENU_INDEX));
        assert_eq!(
            layout.menu_at(layout.x_positions[PROJECTS_MENU_INDEX]),
            Some(PROJECTS_MENU_INDEX)
        );
        assert_eq!(layout.menu_at(0), None);
    }

    #[test]
    fn menu_settings_map_onto_the_indices() {
        let menus = termide_config::MenuSettings {
            items: vec!["ai".into(), "bookmarks".into()],
            ..Default::default()
        };
        let order: Vec<usize> = menus
            .bar()
            .iter()
            .filter_map(|n| menu_index_of(n))
            .collect();
        assert_eq!(
            order,
            [
                AI_MENU_INDEX,
                BOOKMARKS_MENU_INDEX,
                OPTIONS_MENU_INDEX,
                PROJECTS_MENU_INDEX
            ]
        );
        for index in 0..MENU_ITEM_COUNT {
            assert_eq!(menu_index_of(menu_name_of(index).unwrap()), Some(index));
        }
    }

    fn params<'a>(theme: &'a Theme, projects: &'a [ProjectButton]) -> MenuRenderParams<'a> {
        MenuRenderParams {
            theme,
            selected_menu_item: None,
            menu_open: false,
            cpu_usage: 0,
            ram_percent: 0,
            ram_value: "1".to_string(),
            ram_unit: RamUnit::Gigabytes,
            net_down_rate: 0,
            net_up_rate: 0,
            battery: None,
            projects,
        }
    }

    fn project(name: &str, current: bool, attention: bool) -> ProjectButton {
        ProjectButton {
            name: name.to_string(),
            current,
            attention,
            taken: false,
            selected: false,
        }
    }

    #[test]
    fn project_buttons_sit_between_the_titles_and_the_indicators() {
        let theme = Theme::default();
        let projects = [project("one", true, false), project("two", false, false)];
        let bar = menu_bar_layout(200, &params(&theme, &projects));
        let titles_end = 1 + MenuLayout::plain().total_width;
        let first = &bar.projects.buttons[0];
        assert_eq!(first.x as usize, titles_end, "two columns after the titles");
        let last = bar.projects.buttons.last().unwrap();
        assert!(
            last.range().end < bar.indicators_start,
            "clear of the indicators"
        );
        assert_eq!(bar.project_at(first.x), Some(0));
        assert_eq!(bar.project_at(last.x), Some(1));
        assert_eq!(bar.projects_title, ProjectsTitle::default());

        let order = bar.nav_order();
        let projects_at = MENU_ITEM_COUNT;
        assert_eq!(order[projects_at - 1], PROJECTS_MENU_INDEX);
        assert_eq!(
            order[projects_at..projects_at + 2],
            [PROJECT_BUTTON_BASE, PROJECT_BUTTON_BASE + 1]
        );
        assert_eq!(order[projects_at + 2], INDICATOR_NET_INDEX);
    }

    /// The bar `room` columns wider than its plain titles, drawn.
    fn drawn(params: &MenuRenderParams, room: usize) -> (MenuBarLayout, String) {
        use ratatui::{backend::TestBackend, Terminal};
        let width = (1 + MenuLayout::plain().total_width + room) as u16;
        let mut terminal = Terminal::new(TestBackend::new(width, 1)).unwrap();
        terminal
            .draw(|frame| render_menu(frame, frame.area(), params))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let row = (0..width).map(|x| buffer[(x, 0)].symbol()).collect();
        (menu_bar_layout(width, params), row)
    }

    #[test]
    fn a_waiting_project_without_a_button_marks_the_projects_title() {
        let _en = i18n::use_language_on_this_thread("en").unwrap();
        let theme = Theme::default();
        let projects = [
            project("storefront", true, false),
            project("newsletter", false, true),
        ];
        let params = params(&theme, &projects);
        let (wide, _) = drawn(&params, 120);
        assert_eq!(
            wide.projects_title,
            ProjectsTitle::default(),
            "its button shows the bell"
        );

        // No room for a project: the title counts them and carries the bell.
        let (narrow, row) = drawn(&params, 16);
        assert!(narrow.projects.buttons.is_empty());
        assert!(narrow.projects_title.marked);
        let mark = narrow.projects_title.mark();
        assert!(row.contains(mark.trim_end()), "{row}");
        assert!(row.contains("Projects 2▾"), "{row}");
        assert_eq!(narrow.nav_order()[MENU_ITEM_COUNT - 1], PROJECTS_MENU_INDEX);
    }

    #[test]
    fn the_projects_title_counts_the_open_ones_when_not_all_fit() {
        let _en = i18n::use_language_on_this_thread("en").unwrap();
        let theme = Theme::default();
        let projects = [
            project("storefront", true, false),
            project("newsletter", false, false),
            project("dashboards", false, false),
        ];
        let params = params(&theme, &projects);
        let (wide, row) = drawn(&params, 120);
        assert_eq!(wide.projects_title.count, None);
        assert!(row.contains("Projects  storefront"), "{row}");

        // The same number however many buttons are left.
        let all = Indicators::fitting(&params, &DEFAULT_INDICATORS, 200).reserved;
        let (bar, row) = drawn(&params, all + 16);
        assert_eq!(bar.projects.buttons.len(), 1);
        assert!(row.contains("Projects 3▾  storefront"), "{row}");
        assert!(bar.projects.buttons[0].range().end < bar.indicators_start);
        let (bar, row) = drawn(&params, 16);
        assert!(bar.projects.buttons.is_empty());
        assert!(row.contains("Projects 3▾"), "{row}");
    }

    #[test]
    fn a_single_project_without_room_is_not_counted() {
        let _en = i18n::use_language_on_this_thread("en").unwrap();
        let theme = Theme::default();
        let projects = [project("storefront", true, false)];
        let (bar, row) = drawn(&params(&theme, &projects), 16);
        assert!(bar.projects.buttons.is_empty());
        assert!(!row.contains('▾'), "{row}");
    }

    /// Neither the title nor the buttons shown may change with the values of
    /// the indicators.
    #[test]
    fn the_projects_shown_do_not_follow_the_load() {
        let theme = Theme::default();
        let projects = [
            project("storefront", true, false),
            project("newsletter", false, false),
        ];
        let battery = |percent| {
            Some(BatteryInfo {
                percent,
                charging: false,
            })
        };
        let mut idle = params(&theme, &projects);
        idle.ram_value = "9/128".to_string();
        idle.battery = battery(5);
        let mut busy = params(&theme, &projects);
        busy.cpu_usage = 100;
        busy.ram_percent = 100;
        busy.ram_value = "128/128".to_string();
        busy.net_down_rate = 900 * 1024 * 1024;
        busy.battery = battery(100);
        for width in 20..200 {
            let (idle, busy) = (menu_bar_layout(width, &idle), menu_bar_layout(width, &busy));
            assert_eq!(idle.projects_title, busy.projects_title, "at {width}");
            let shown = |bar: &MenuBarLayout| -> Vec<usize> {
                bar.projects.buttons.iter().map(|b| b.index).collect()
            };
            assert_eq!(shown(&idle), shown(&busy), "at {width}");
        }
    }

    /// Regression: the indicators ran off the right edge of a narrow bar, the
    /// clock first.
    #[test]
    fn a_narrow_bar_drops_the_least_important_indicators_whole() {
        use ratatui::{backend::TestBackend, Terminal};
        let _en = i18n::use_language_on_this_thread("en").unwrap();
        let theme = Theme::default();
        let mut params = params(&theme, &[]);
        params.cpu_usage = 7;
        params.ram_percent = 45;
        params.ram_value = "29/64".to_string();
        params.battery = Some(BatteryInfo {
            percent: 80,
            charging: true,
        });
        let titles = 1 + MenuLayout::plain().total_width;
        let row = |room: usize| {
            let width = (titles + room) as u16;
            let mut terminal = Terminal::new(TestBackend::new(width, 1)).unwrap();
            terminal
                .draw(|frame| render_menu(frame, frame.area(), &params))
                .unwrap();
            let bar = menu_bar_layout(width, &params);
            let end = bar
                .indicator_ranges()
                .last()
                .map_or(0, |(_, range)| range.end);
            assert!(end <= width, "{room}: past the edge");
            let buffer = terminal.backend().buffer();
            let text: String = (titles as u16..width)
                .map(|x| buffer[(x, 0)].symbol().to_string())
                .collect();
            (text, bar)
        };
        let shows = |room: usize| {
            let (text, _) = row(room);
            ["↓", "80%", "RAM 29/64", "RAM 45%", "CPU 7%", ":"].map(|part| text.contains(part))
        };
        assert_eq!(shows(60), [true, true, true, false, true, true]);
        assert_eq!(shows(52), [false, true, true, false, true, true]);
        assert_eq!(shows(30), [false, false, true, false, true, true]);
        // 80 columns with the English titles.
        assert_eq!(shows(27), [false, false, false, true, true, true]);
        assert_eq!(shows(20), [false, false, false, false, true, true]);
        assert_eq!(shows(10), [false, false, false, false, false, true]);
        assert_eq!(shows(3), [false; 6]);

        // One not shown is neither walked to nor clicked.
        let (_, bar) = row(20);
        assert_eq!(bar.indicator_x(INDICATOR_NET_INDEX), None);
        assert_eq!(bar.indicator_x(INDICATOR_RAM_INDEX), None);
        assert_eq!(
            bar.nav_order()[MENU_ITEM_COUNT..],
            [
                INDICATOR_CPU_INDEX,
                INDICATOR_CLOCK_INDEX,
                INDICATOR_DISK_INDEX
            ]
        );
    }

    /// The order says what goes first, and a hidden one takes no room.
    #[test]
    fn the_indicators_follow_their_order_and_the_leftmost_goes_first() {
        let _en = i18n::use_language_on_this_thread("en").unwrap();
        let theme = Theme::default();
        let mut params = params(&theme, &[]);
        params.ram_percent = 45;
        params.ram_value = "29/64".to_string();
        let shown = |order: &[usize], room: usize| -> Vec<usize> {
            let fitted = Indicators::fitting(&params, order, room);
            assert!(fitted.width() <= fitted.reserved && fitted.reserved <= room);
            fitted.shown.iter().map(|i| i.index).collect()
        };
        use {
            INDICATOR_BATTERY_INDEX as BATTERY, INDICATOR_CLOCK_INDEX as CLOCK,
            INDICATOR_CPU_INDEX as CPU, INDICATOR_NET_INDEX as NET, INDICATOR_RAM_INDEX as RAM,
        };
        let order = [CLOCK, BATTERY, CPU, NET];
        assert_eq!(shown(&order, 80), [CLOCK, CPU, NET], "no battery here");
        let all = Indicators::fitting(&params, &order, 80).reserved;
        assert_eq!(shown(&order, all - 1), [CPU, NET]);
        assert!(shown(&[], 80).is_empty());
        // RAM shrinks before it pushes CPU off, whichever is further right.
        for order in [[RAM, CPU, CLOCK], [CPU, RAM, CLOCK]] {
            assert_eq!(shown(&order, 25), order);
            let texts = Indicators::fitting(&params, &order, 25).shown;
            assert!(texts.iter().any(|i| i.text == "RAM 45% "));
        }
        // But not for the network speed.
        let net = Indicators::fitting(&params, &[NET, RAM, CLOCK], 30).shown;
        assert_eq!(net[0].text, "RAM 29/64GB ");
    }

    #[test]
    fn project_buttons_are_drawn_where_the_layout_puts_them() {
        use ratatui::{backend::TestBackend, Terminal};
        let theme = Theme::default();
        let projects = [project("nvn", true, false), project("zarab", false, false)];
        let params = params(&theme, &projects);
        let mut terminal = Terminal::new(TestBackend::new(160, 1)).unwrap();
        terminal
            .draw(|frame| render_menu(frame, frame.area(), &params))
            .unwrap();
        let row: String = (0..160)
            .map(|x| terminal.backend().buffer()[(x, 0)].symbol().to_string())
            .collect();
        let bar = menu_bar_layout(160, &params);
        for button in &bar.projects.buttons {
            let at: String = row
                .chars()
                .skip(button.x as usize)
                .take(button.label.chars().count())
                .collect();
            assert_eq!(at, button.label);
        }
        assert!(row.contains("nvn | zarab"), "{row}");
        assert_eq!(bar.project_x(1), Some(bar.projects.buttons[1].x));
        let strip_start = row.find("nvn").unwrap();
        assert_eq!(
            &row[strip_start - 2..strip_start],
            "  ",
            "two columns after the titles: {row}"
        );
    }

    #[test]
    fn the_separator_is_dim_and_the_current_project_is_not() {
        use ratatui::{backend::TestBackend, Terminal};
        let theme = Theme::default();
        let projects = [project("nvn", true, false), project("zarab", false, false)];
        let params = params(&theme, &projects);
        let mut terminal = Terminal::new(TestBackend::new(160, 1)).unwrap();
        terminal
            .draw(|frame| render_menu(frame, frame.area(), &params))
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        let bar = menu_bar_layout(160, &params);
        let (first, second) = (&bar.projects.buttons[0], &bar.projects.buttons[1]);
        // The columns between two buttons are the separator, not a button.
        let end = first.range().end;
        assert_eq!(buffer[(end, 0)].symbol(), " ");
        assert_eq!(buffer[(end + 1, 0)].symbol(), "|");
        assert_eq!(buffer[(second.x - 1, 0)].symbol(), " ");
        for x in end..second.x {
            assert_eq!(buffer[(x, 0)].style().fg, Some(theme.disabled));
        }
        assert_ne!(buffer[(first.x, 0)].style().fg, Some(theme.disabled));
    }

    #[test]
    fn a_taken_project_is_crossed_out_and_the_others_are_not() {
        use ratatui::{backend::TestBackend, Terminal};
        let theme = Theme::default();
        let mut taken = project("zarab", false, false);
        taken.taken = true;
        let projects = [project("nvn", true, false), taken];
        let params = params(&theme, &projects);
        let mut terminal = Terminal::new(TestBackend::new(160, 1)).unwrap();
        terminal
            .draw(|frame| render_menu(frame, frame.area(), &params))
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        let bar = menu_bar_layout(160, &params);
        let crossed = |x: u16| {
            buffer[(x, 0)]
                .style()
                .add_modifier
                .contains(Modifier::CROSSED_OUT)
        };
        assert!(bar.projects.buttons[1].range().all(crossed));
        assert!(!bar.projects.buttons[0].range().any(crossed));
    }
}
