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

use crate::project_strip::{fit_project_strip, ProjectButton, ProjectStrip, SEPARATOR};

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

/// The index of the menu named `name` in the config.
pub fn menu_index_of(name: &str) -> Option<usize> {
    MENU_NAMES.iter().position(|&known| known == name)
}

/// The config name of menu `index`.
pub fn menu_name_of(index: usize) -> Option<&'static str> {
    MENU_NAMES.get(index).copied()
}

/// Make the bar show the menus `menus` gives, in its order.
pub fn set_menu_bar(menus: &termide_config::MenuSettings) {
    set_menu_bar_order(
        menus
            .bar()
            .iter()
            .filter_map(|n| menu_index_of(n))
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

/// Number of indicators (net, cpu, ram, clock + disk in status bar)
pub const MENU_INDICATOR_COUNT: usize = 5;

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
/// Virtual navigation index for the disk indicator (status bar)
pub const INDICATOR_DISK_INDEX: usize = MENU_ITEM_COUNT + 4;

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

/// Menu layouts cached per UI language, without and with the Projects
/// attention mark. Widths depend on the translated labels, so these are
/// rebuilt (and leaked) alongside [`get_menu_items`] on a language switch;
/// see that function for the leak/`&'static` rationale.
/// The language and menu bar generations the cached layouts were built for.
type LayoutGeneration = (u64, u64);

static CACHED_LAYOUT: std::sync::RwLock<Option<(LayoutGeneration, [&'static MenuLayout; 2])>> =
    std::sync::RwLock::new(None);

/// Whether the menu bar last drawn showed the Projects attention mark. The
/// mark widens the Projects title and shifts the items after it, so every
/// position lookup (clicks, dropdown anchors) follows what is on screen.
static PROJECTS_MARKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What precedes the Projects title while a background project waits, as
/// icons precede text elsewhere.
fn projects_mark() -> String {
    format!("{} ", termide_core::attention_mark())
}

impl MenuLayout {
    fn build(order: &[usize], projects_marked: bool) -> MenuLayout {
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
            if i == PROJECTS_MENU_INDEX && projects_marked {
                widths[i] += str_display_width(&projects_mark()) as u16;
            }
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
    pub fn compute() -> &'static Self {
        Self::with_mark(PROJECTS_MARKED.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// The layout with or without the Projects attention mark.
    fn with_mark(marked: bool) -> &'static Self {
        let marked = usize::from(marked);
        let generation = (
            i18n::language_generation(),
            MENU_BAR_GENERATION.load(std::sync::atomic::Ordering::Relaxed),
        );
        if let Ok(guard) = CACHED_LAYOUT.read() {
            if let Some((cached_gen, layouts)) = *guard {
                if cached_gen == generation {
                    return layouts[marked];
                }
            }
        }
        let mut guard = CACHED_LAYOUT.write().expect("menu layout cache poisoned");
        if let Some((cached_gen, layouts)) = *guard {
            if cached_gen == generation {
                return layouts[marked];
            }
        }
        let order = menu_bar_order();
        let layouts: [&'static MenuLayout; 2] = [
            Box::leak(Box::new(Self::build(&order, false))),
            Box::leak(Box::new(Self::build(&order, true))),
        ];
        *guard = Some((generation, layouts));
        layouts[marked]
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

/// The texts of the indicators on the right of the menu bar.
struct IndicatorTexts {
    net_down: String,
    net_up: String,
    cpu: String,
    ram: String,
    battery: Option<String>,
    clock: String,
}

impl IndicatorTexts {
    fn of(params: &MenuRenderParams) -> Self {
        let t = i18n::t();
        let ram_unit = match params.ram_unit {
            RamUnit::Gigabytes => t.size_gigabytes(),
            RamUnit::Megabytes => t.size_megabytes(),
        };
        Self {
            net_down: format!("↓{} ", format_net_speed(params.net_down_rate)),
            net_up: format!("↑{} ", format_net_speed(params.net_up_rate)),
            cpu: format!("CPU {}% ", params.cpu_usage),
            ram: format!("RAM {}{} ", params.ram_value, ram_unit),
            battery: params
                .battery
                .map(|b| format!("{}{}% ", battery_icon(b), b.percent)),
            clock: format!(" {} ", clock_text()),
        }
    }

    fn width(&self) -> usize {
        self.net_down.width()
            + self.net_up.width()
            + self.cpu.width()
            + self.ram.width()
            + self.battery.as_deref().map_or(0, |s| s.width())
            + self.clock.width()
    }
}

/// Where everything in the menu bar goes. Drawing, clicks and keyboard
/// navigation all read this one layout.
#[derive(Debug, Clone)]
pub struct MenuBarLayout {
    /// The menus shown, by index, in their order.
    pub menus: Vec<usize>,
    /// The Projects title carries the attention mark: a waiting project has
    /// no button on screen.
    pub projects_marked: bool,
    /// The project buttons that fit.
    pub projects: ProjectStrip,
    pub net: std::ops::Range<u16>,
    pub cpu: std::ops::Range<u16>,
    pub ram: std::ops::Range<u16>,
    pub clock: std::ops::Range<u16>,
}

impl MenuBarLayout {
    /// The navigation indices in the order Left/Right walk them: the menu
    /// titles, the project buttons on screen, then the indicators.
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
            .chain(MENU_ITEM_COUNT..MENU_TOTAL_COUNT)
            .collect()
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
    let indicators = IndicatorTexts::of(params);
    // The indicators keep their place; the project buttons get what is left
    // between them and the titles, one column clear of each.
    let fit = |marked: bool| {
        let titles_end = 1 + MenuLayout::with_mark(marked).total_width;
        let indicators_start = (area_width as usize)
            .saturating_sub(indicators.width())
            .max(titles_end);
        // The titles end with a two-column gap: the strip starts there, so
        // two blank columns separate it from the last title.
        let start = titles_end;
        let width = indicators_start.saturating_sub(1).saturating_sub(start);
        (
            fit_project_strip(params.projects, start as u16, width),
            indicators_start as u16,
        )
    };
    let unseen_waiting = |strip: &ProjectStrip| {
        params.projects.iter().enumerate().any(|(index, project)| {
            project.attention && !strip.buttons.iter().any(|button| button.index == index)
        })
    };
    let (mut projects, mut net_start) = fit(false);
    let projects_marked = unseen_waiting(&projects);
    if projects_marked {
        (projects, net_start) = fit(true);
    }

    let net_end = net_start + (indicators.net_down.width() + indicators.net_up.width()) as u16;
    let cpu_end = net_end + indicators.cpu.width() as u16;
    let ram_end = cpu_end + indicators.ram.width() as u16;
    let clock_start = ram_end + indicators.battery.as_deref().map_or(0, |s| s.width()) as u16;
    let clock_end = clock_start + indicators.clock.width() as u16;
    MenuBarLayout {
        menus: MenuLayout::with_mark(projects_marked).order.clone(),
        projects_marked,
        projects,
        net: net_start..net_end,
        cpu: net_end..cpu_end,
        ram: cpu_end..ram_end,
        clock: clock_start..clock_end,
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
    PROJECTS_MARKED.store(bar.projects_marked, std::sync::atomic::Ordering::Relaxed);
    let indicators = IndicatorTexts::of(params);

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

        if i == PROJECTS_MENU_INDEX && bar.projects_marked {
            // A mark, not a colour: several themes (the default included)
            // give menu titles the warning colour already, and a badge
            // reads as the selected item.
            spans.push(Span::styled(projects_mark(), style));
        }
        spans.push(Span::styled(item.as_str(), style));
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
    if let Some((x, text)) = &bar.projects.overflow {
        pad(&mut spans, column, *x as usize);
        spans.push(Span::styled(
            text.clone(),
            Style::default().fg(params.theme.disabled),
        ));
        column = column.max(*x as usize) + text.width();
    }
    pad(&mut spans, column, bar.net.start as usize);

    let net_kbd = is_selected(INDICATOR_NET_INDEX);
    let pick = |selected: bool, style: Style| if selected { selected_style } else { style };
    spans.push(Span::styled(
        indicators.net_down,
        pick(net_kbd, Style::default().fg(params.theme.success)),
    ));
    spans.push(Span::styled(
        indicators.net_up,
        pick(net_kbd, Style::default().fg(params.theme.warning)),
    ));
    spans.push(Span::styled(
        indicators.cpu,
        pick(
            is_selected(INDICATOR_CPU_INDEX),
            Style::default().fg(resource_color(params.cpu_usage, params.theme)),
        ),
    ));
    spans.push(Span::styled(
        indicators.ram,
        pick(
            is_selected(INDICATOR_RAM_INDEX),
            Style::default().fg(resource_color(params.ram_percent, params.theme)),
        ),
    ));

    // Battery indicator (between RAM and clock) when available
    if let (Some(text), Some(b)) = (indicators.battery, params.battery) {
        let color = if b.charging {
            params.theme.success
        } else {
            resource_color(100u8.saturating_sub(b.percent), params.theme)
        };
        spans.push(Span::styled(text, Style::default().fg(color)));
    }

    spans.push(Span::styled(
        indicators.clock,
        pick(
            is_selected(INDICATOR_CLOCK_INDEX),
            Style::default()
                .fg(params.theme.fg)
                .add_modifier(Modifier::BOLD),
        ),
    ));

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
        let layout = MenuLayout::compute();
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
    fn the_projects_mark_widens_projects_and_shifts_the_items_after_it() {
        let plain = MenuLayout::build(&DEFAULT_ORDER, false);
        let marked = MenuLayout::build(&DEFAULT_ORDER, true);
        let extra = str_display_width(&projects_mark()) as u16;
        for i in 0..MENU_ITEM_COUNT {
            let width = plain.widths[i] + if i == PROJECTS_MENU_INDEX { extra } else { 0 };
            assert_eq!(marked.widths[i], width);
            let shift = if i > PROJECTS_MENU_INDEX { extra } else { 0 };
            assert_eq!(marked.x_positions[i], plain.x_positions[i] + shift);
        }
        assert_eq!(marked.total_width, plain.total_width + extra as usize);
    }

    #[test]
    fn a_hidden_menu_takes_no_room_and_the_rest_follow_their_order() {
        let order = [
            WINDOWS_MENU_INDEX,
            BOOKMARKS_MENU_INDEX,
            OPTIONS_MENU_INDEX,
            PROJECTS_MENU_INDEX,
        ];
        let layout = MenuLayout::build(&order, false);
        let full = MenuLayout::build(&DEFAULT_ORDER, false);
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
        let titles_end = 1 + MenuLayout::with_mark(false).total_width;
        let first = &bar.projects.buttons[0];
        assert_eq!(first.x as usize, titles_end, "two columns after the titles");
        let last = bar.projects.buttons.last().unwrap();
        assert!(last.range().end < bar.net.start, "clear of the indicators");
        assert_eq!(bar.project_at(first.x), Some(0));
        assert_eq!(bar.project_at(last.x), Some(1));
        assert!(!bar.projects_marked);

        let order = bar.nav_order();
        let projects_at = MENU_ITEM_COUNT;
        assert_eq!(order[projects_at - 1], PROJECTS_MENU_INDEX);
        assert_eq!(
            order[projects_at..projects_at + 2],
            [PROJECT_BUTTON_BASE, PROJECT_BUTTON_BASE + 1]
        );
        assert_eq!(order[projects_at + 2], INDICATOR_NET_INDEX);
    }

    #[test]
    fn a_waiting_project_without_a_button_marks_the_projects_title() {
        let theme = Theme::default();
        let projects = [project("one", true, false), project("two", false, true)];
        let wide = menu_bar_layout(200, &params(&theme, &projects));
        assert!(!wide.projects_marked, "its button shows the bell");

        // No room for buttons: the title carries the bell.
        let narrow_width = (1 + MenuLayout::with_mark(true).total_width) as u16 + 30;
        let narrow = menu_bar_layout(narrow_width, &params(&theme, &projects));
        assert!(narrow.projects.buttons.is_empty());
        assert!(narrow.projects_marked);
        assert_eq!(narrow.nav_order().len(), MENU_TOTAL_COUNT);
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
