//! Layout manager for panel arrangement.

use anyhow::{anyhow, Result};

use termide_config::Config;
use termide_core::{Panel, WidthPreference};

use crate::PanelGroup;

/// Minimum width, in columns, that a panel group may be shrunk to.
pub const MIN_GROUP_WIDTH: u16 = 20;

/// Panel layout manager with accordion support.
pub struct LayoutManager {
    /// Panel groups (horizontal columns with vertical accordion inside).
    pub panel_groups: Vec<PanelGroup>,
    /// Current focus (active group index).
    pub focus: usize,
    /// A panel shown over the layout rather than in it: it takes the keys
    /// and the mouse while it is up, moves no column, and is not saved with
    /// the layout.
    pub overlay: Option<Box<dyn Panel>>,
}

/// Where a panel shown over the layout goes in `main`, the area the layout
/// fills: most of it, centered, with the layout showing around it.
#[must_use]
pub fn overlay_area(main: ratatui::layout::Rect) -> ratatui::layout::Rect {
    let width = (main.width.saturating_mul(9) / 10).max(main.width.min(40));
    let height = (main.height.saturating_mul(9) / 10).max(main.height.min(10));
    ratatui::layout::Rect {
        x: main.x + (main.width - width) / 2,
        y: main.y + (main.height - height) / 2,
        width,
        height,
    }
}

impl LayoutManager {
    /// Create new empty manager.
    pub fn new() -> Self {
        Self {
            panel_groups: Vec::new(),
            focus: 0,
            overlay: None,
        }
    }

    /// Add panel with automatic stacking based on available width.
    pub fn add_panel(&mut self, panel: Box<dyn Panel>, config: &Config, terminal_width: u16) {
        let available_width = terminal_width;

        if self.panel_groups.is_empty() {
            let group = PanelGroup::new(panel);
            self.panel_groups.push(group);
            self.focus = 0;
            return;
        }

        let num_groups_after_split = self.panel_groups.len() + 1;
        let new_width_if_split = available_width / num_groups_after_split as u16;

        if new_width_if_split < config.general.auto_stack_threshold {
            // Auto-stacking: pick group by width preference
            let target_group_idx = self.find_preferred_group(&*panel);
            let group = &mut self.panel_groups[target_group_idx];
            let insert_pos = group.expanded_index() + 1;
            group.insert_panel(insert_pos, panel);
            group.set_expanded(insert_pos);
            self.focus = target_group_idx;
        } else {
            // Create new group horizontally
            let new_group = PanelGroup::new(panel);
            self.panel_groups.push(new_group);
            self.focus = self.panel_groups.len() - 1;
            self.redistribute_widths_proportionally(available_width);
        }
    }

    /// Add panel without changing focus.
    /// Used for preview panels where focus should stay on the source panel.
    pub fn add_panel_without_focus(
        &mut self,
        panel: Box<dyn Panel>,
        config: &Config,
        terminal_width: u16,
    ) {
        let saved_focus = self.focus;
        self.add_panel(panel, config, terminal_width);
        self.focus = saved_focus;
    }

    /// Replace the active (focused, expanded) panel in place, returning the old
    /// one. Layout and focus are preserved — used to swap one view of a file
    /// for another (e.g. hex ⇄ text).
    pub fn replace_active_panel(&mut self, panel: Box<dyn Panel>) -> Option<Box<dyn Panel>> {
        let group = self.panel_groups.get_mut(self.focus)?;
        let idx = group.expanded_index();
        group.replace_panel(idx, panel)
    }

    /// Put `panel` in place of the one at `position` in the order of
    /// [`iter_all_panels_mut`](Self::iter_all_panels_mut), keeping the
    /// layout and the focus; the panel it replaces comes back. `None` when
    /// there is no panel there.
    pub fn replace_panel_at(
        &mut self,
        position: usize,
        panel: Box<dyn Panel>,
    ) -> Option<Box<dyn Panel>> {
        let mut before = 0;
        for group in &mut self.panel_groups {
            if position < before + group.len() {
                return group.replace_panel(position - before, panel);
            }
            before += group.len();
        }
        None
    }

    /// Remove the panel at `position` — counted across all groups, as
    /// [`Self::iter_all_panels_mut`] does — dropping its group when it was
    /// the last one there; the focus stays on the group it was on.
    pub fn remove_panel_at(
        &mut self,
        position: usize,
        available_width: u16,
    ) -> Option<Box<dyn Panel>> {
        let mut before = 0;
        let group_idx = self.panel_groups.iter().position(|group| {
            let here = position < before + group.len();
            if !here {
                before += group.len();
            }
            here
        })?;
        let panel = self.panel_groups[group_idx].remove_panel(position - before)?;
        if self.panel_groups[group_idx].is_empty() {
            self.panel_groups.remove(group_idx);
            if self.focus > group_idx {
                self.focus -= 1;
            }
            self.focus = self.focus.min(self.panel_groups.len().saturating_sub(1));
            self.redistribute_widths_proportionally(available_width);
        }
        Some(panel)
    }

    /// Remove every panel for which `ended` holds, and return them in the
    /// order they stood, for a caller to hand back or drop. They are taken
    /// from the last to the first, so removing one never moves a match still
    /// to come; a group left empty goes with its last panel.
    pub fn remove_panels_where(
        &mut self,
        ended: impl Fn(&dyn Panel) -> bool,
        available_width: u16,
    ) -> Vec<Box<dyn Panel>> {
        let mut positions: Vec<usize> = Vec::new();
        let mut before = 0;
        for group in self.panel_groups.iter() {
            for panel in group.panels() {
                if ended(panel.as_ref()) {
                    positions.push(before);
                }
                before += 1;
            }
        }
        positions
            .into_iter()
            .rev()
            .filter_map(|position| self.remove_panel_at(position, available_width))
            .collect()
    }

    /// Find panel by name, expand it in its group, return mutable reference.
    /// Does NOT change focus. Used for reusing existing panels.
    pub fn find_and_expand_panel_by_name(&mut self, name: &str) -> Option<&mut Box<dyn Panel>> {
        // First pass: find the group and panel index
        let mut found: Option<(usize, usize)> = None;
        for (group_idx, group) in self.panel_groups.iter().enumerate() {
            for (panel_idx, panel) in group.panels().iter().enumerate() {
                if panel.name() == name {
                    found = Some((group_idx, panel_idx));
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }

        // Second pass: expand and return mutable reference
        if let Some((group_idx, panel_idx)) = found {
            let group = &mut self.panel_groups[group_idx];
            group.set_expanded(panel_idx);
            return group.panels_mut().get_mut(panel_idx);
        }
        None
    }

    /// Like [`Self::find_and_expand_panel_by_name`], but also moves keyboard
    /// focus to the group containing the panel. Used when reusing an existing
    /// viewer should focus it (the plain variant leaves focus untouched, e.g.
    /// for background image previews).
    pub fn focus_and_expand_panel_by_name(&mut self, name: &str) -> Option<&mut Box<dyn Panel>> {
        let mut found: Option<(usize, usize)> = None;
        for (group_idx, group) in self.panel_groups.iter().enumerate() {
            for (panel_idx, panel) in group.panels().iter().enumerate() {
                if panel.name() == name {
                    found = Some((group_idx, panel_idx));
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }

        if let Some((group_idx, panel_idx)) = found {
            self.focus = group_idx;
            let group = &mut self.panel_groups[group_idx];
            group.set_expanded(panel_idx);
            return group.panels_mut().get_mut(panel_idx);
        }
        None
    }

    /// Focus (and expand) the first panel that satisfies `predicate`, moving
    /// keyboard focus to its group. Returns whether one was found. Lets a
    /// caller reuse an already-open panel (matched by its own typed state)
    /// without the layout crate knowing any concrete panel type.
    pub fn focus_panel_where(&mut self, predicate: impl Fn(&dyn Panel) -> bool) -> bool {
        let mut found: Option<(usize, usize)> = None;
        for (group_idx, group) in self.panel_groups.iter().enumerate() {
            for (panel_idx, panel) in group.panels().iter().enumerate() {
                if predicate(panel.as_ref()) {
                    found = Some((group_idx, panel_idx));
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        if let Some((group_idx, panel_idx)) = found {
            self.focus = group_idx;
            self.panel_groups[group_idx].set_expanded(panel_idx);
            true
        } else {
            false
        }
    }

    /// Focus (and expand) the first panel that waits for the user, unless the
    /// focused one does already. Returns whether the focus moved.
    pub fn focus_waiting_panel(&mut self) -> bool {
        if self
            .active_panel()
            .is_some_and(|panel| panel.needs_attention())
        {
            return false;
        }
        self.focus_panel_where(|panel| panel.needs_attention())
    }

    /// Find the best group for a panel based on its width preference.
    fn find_preferred_group(&self, panel: &dyn Panel) -> usize {
        match panel.width_preference() {
            WidthPreference::NoPreference => self.focus,
            WidthPreference::PreferNarrow => self
                .panel_groups
                .iter()
                .enumerate()
                .min_by_key(|(_, g)| g.width.unwrap_or(u16::MAX))
                .map(|(idx, _)| idx)
                .unwrap_or(self.focus),
            WidthPreference::PreferWide => self
                .panel_groups
                .iter()
                .enumerate()
                .max_by_key(|(_, g)| g.width.unwrap_or(0))
                .map(|(idx, _)| idx)
                .unwrap_or(self.focus),
        }
    }

    /// Switch to next group (horizontal).
    pub fn next_group(&mut self) {
        if !self.panel_groups.is_empty() {
            self.focus = (self.focus + 1) % self.panel_groups.len();
        }
    }

    /// Switch to previous group (horizontal).
    pub fn prev_group(&mut self) {
        if !self.panel_groups.is_empty() {
            self.focus = if self.focus == 0 {
                self.panel_groups.len() - 1
            } else {
                self.focus - 1
            };
        }
    }

    /// Switch to next panel in current group (vertical).
    pub fn next_panel_in_group(&mut self) {
        if let Some(group) = self.panel_groups.get_mut(self.focus) {
            group.next_panel();
        }
    }

    /// Switch to previous panel in current group (vertical).
    pub fn prev_panel_in_group(&mut self) {
        if let Some(group) = self.panel_groups.get_mut(self.focus) {
            group.prev_panel();
        }
    }

    /// Move active panel up in current group.
    pub fn move_panel_up_in_group(&mut self) -> Result<()> {
        let group = self
            .panel_groups
            .get_mut(self.focus)
            .ok_or_else(|| anyhow!("No active group"))?;
        let expanded_idx = group.expanded_index();
        group.move_panel_up(expanded_idx)
    }

    /// Move active panel down in current group.
    pub fn move_panel_down_in_group(&mut self) -> Result<()> {
        let group = self
            .panel_groups
            .get_mut(self.focus)
            .ok_or_else(|| anyhow!("No active group"))?;
        let expanded_idx = group.expanded_index();
        group.move_panel_down(expanded_idx)
    }

    /// Get mutable reference to active panel.
    pub fn active_panel_mut(&mut self) -> Option<&mut Box<dyn Panel>> {
        self.panel_groups
            .get_mut(self.focus)
            .and_then(|group| group.expanded_panel_mut())
    }

    /// Get reference to active panel.
    #[expect(
        clippy::borrowed_box,
        reason = "panels are stored boxed and callers need the Box itself"
    )]
    pub fn active_panel(&self) -> Option<&Box<dyn Panel>> {
        self.panel_groups
            .get(self.focus)
            .and_then(|group| group.expanded_panel())
    }

    /// Where the active panel falls in the order of
    /// [`iter_all_panels_mut`](Self::iter_all_panels_mut).
    pub fn active_panel_position(&self) -> Option<usize> {
        let group = self.panel_groups.get(self.focus)?;
        group.expanded_panel()?;
        let before: usize = self.panel_groups[..self.focus]
            .iter()
            .map(PanelGroup::len)
            .sum();
        Some(before + group.expanded_index())
    }

    /// Get active group index.
    pub fn active_group_index(&self) -> Option<usize> {
        Some(self.focus)
    }

    /// Iterator over all panels.
    pub fn iter_all_panels(&self) -> impl Iterator<Item = &Box<dyn Panel>> {
        self.panel_groups.iter().flat_map(|g| g.panels().iter())
    }

    /// Iterator over all panels (mutable).
    pub fn iter_all_panels_mut(&mut self) -> impl Iterator<Item = &mut Box<dyn Panel>> {
        self.panel_groups
            .iter_mut()
            .flat_map(|g| g.panels_mut().iter_mut())
    }

    /// Iterator over all panels with whether each one shows content
    /// (mutable), for columns `area_height` rows tall. Returns
    /// `(panel, is_visible)`.
    ///
    /// Visibility, not focus, is what decides whether a panel should take
    /// an update now or be marked stale: with free heights every panel in a
    /// column is on screen, and only one collapsed to its title bar — by the
    /// fullscreen preset or a manual shrink — can afford to catch up later.
    pub fn iter_all_panels_with_visibility_mut(
        &mut self,
        area_height: u16,
    ) -> impl Iterator<Item = (&mut Box<dyn Panel>, bool)> {
        self.panel_groups.iter_mut().flat_map(move |g| {
            let visible = g.content_visibility(area_height);
            g.panels_mut().iter_mut().zip(visible)
        })
    }

    /// Iterator over only the panels that show content (mutable).
    pub fn iter_visible_panels_mut(
        &mut self,
        area_height: u16,
    ) -> impl Iterator<Item = &mut Box<dyn Panel>> {
        self.iter_all_panels_with_visibility_mut(area_height)
            .filter_map(|(panel, is_visible)| is_visible.then_some(panel))
    }

    /// Close active panel.
    pub fn close_active_panel(&mut self, available_width: u16) -> Result<()> {
        let active_group_idx = self.focus;

        let group = self
            .panel_groups
            .get_mut(active_group_idx)
            .ok_or_else(|| anyhow!("No active group"))?;

        if group.len() <= 1 {
            self.panel_groups.remove(active_group_idx);

            if !self.panel_groups.is_empty() {
                self.focus = active_group_idx.min(self.panel_groups.len() - 1);
            } else {
                self.focus = 0;
            }
            self.redistribute_widths_proportionally(available_width);
        } else {
            let expanded_idx = group.expanded_index();
            group.remove_panel(expanded_idx);
        }
        Ok(())
    }

    /// Check if active panel can be closed.
    pub fn can_close_active(&self) -> bool {
        !self.panel_groups.is_empty()
    }

    /// Check if there are any panels.
    pub fn has_panels(&self) -> bool {
        !self.panel_groups.is_empty()
    }

    /// Get total panel count.
    pub fn panel_count(&self) -> usize {
        self.panel_groups.iter().map(|g| g.len()).sum()
    }

    /// Set focus to specific group index.
    pub fn set_focus(&mut self, index: usize) {
        if index < self.panel_groups.len() {
            self.focus = index;
        }
    }

    /// Get mutable reference to group by index.
    pub fn get_group_mut(&mut self, index: usize) -> Option<&mut PanelGroup> {
        self.panel_groups.get_mut(index)
    }

    /// Get number of groups.
    pub fn group_count(&self) -> usize {
        self.panel_groups.len()
    }
}

impl Default for LayoutManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{buffer::Buffer, layout::Rect};
    use termide_core::{PanelEvent, RenderContext, WidthPreference};

    /// Minimal mock panel for layout tests.
    struct MockPanel {
        name: &'static str,
        width_pref: WidthPreference,
        waiting: bool,
    }

    impl MockPanel {
        fn new(name: &'static str) -> Self {
            Self {
                name,
                width_pref: WidthPreference::NoPreference,
                waiting: false,
            }
        }
    }

    impl Panel for MockPanel {
        fn name(&self) -> &'static str {
            self.name
        }
        fn title(&self) -> String {
            self.name.to_string()
        }
        fn render(&mut self, _area: Rect, _buf: &mut Buffer, _ctx: &RenderContext) {}
        fn handle_key(&mut self, _chord: termide_core::KeyChord) -> Vec<PanelEvent> {
            vec![]
        }
        fn width_preference(&self) -> WidthPreference {
            self.width_pref
        }
        fn needs_attention(&self) -> bool {
            self.waiting
        }
    }

    fn make_config(threshold: u16) -> Config {
        let mut config = Config::default();
        config.general.auto_stack_threshold = threshold;
        config
    }

    fn panel(name: &'static str) -> Box<dyn Panel> {
        Box::new(MockPanel::new(name))
    }

    fn groups_with_widths(widths: &[Option<u16>]) -> LayoutManager {
        let mut lm = LayoutManager::new();
        for &width in widths {
            let mut group = PanelGroup::new(panel("p"));
            group.width = width;
            lm.panel_groups.push(group);
        }
        lm
    }

    /// Widths read from a hand-edited layout file sum past `u16::MAX`:
    /// computing and redistributing them must not overflow.
    #[test]
    fn huge_saved_widths_do_not_overflow() {
        let mut lm = groups_with_widths(&[Some(60_000), Some(60_000), None]);
        let widths = lm.calculate_actual_widths(120);
        assert_eq!(widths, vec![60_000, 60_000, 0]);
        lm.redistribute_widths_proportionally(120);
        let total: u32 = lm
            .panel_groups
            .iter()
            .map(|g| u32::from(g.width.unwrap()))
            .sum();
        assert!(total <= 120, "{total}");
    }

    /// Regression: dividers were placed at the sum of the stored widths,
    /// while the groups are drawn where the layout solver puts them. Three
    /// groups wanting 20 columns each in 50 columns are squeezed, and an
    /// auto-width group counted as 0, so clicks and the drag ghost missed
    /// the divider drawn on screen.
    #[test]
    fn dividers_sit_where_the_groups_are_drawn() {
        let area = Rect::new(0, 1, 50, 20);
        for widths in [
            vec![Some(20), Some(20), Some(20)],
            vec![None, None],
            vec![Some(30), None, Some(10)],
        ] {
            let lm = groups_with_widths(&widths);
            let rects = crate::calculate_group_rects(&lm.panel_groups, area);
            let dividers = lm.get_divider_positions(area);
            assert_eq!(dividers.len(), widths.len() - 1, "{widths:?}");
            for &(idx, x) in &dividers {
                assert_eq!(x, rects[idx + 1].x, "{widths:?}: divider {idx}");
                assert!(x <= area.right(), "{widths:?}: divider {idx} off screen");
                // Both columns of the grab zone hit the divider.
                assert_eq!(lm.find_divider_at_position(x, 5, area), Some(idx));
                assert_eq!(lm.find_divider_at_position(x - 1, 5, area), Some(idx));
            }
        }

        let lm = groups_with_widths(&[Some(20), Some(20), Some(20)]);
        assert_ne!(
            lm.get_divider_positions(area),
            vec![(0, 20), (1, 40)],
            "the stored widths do not fit in 50 columns"
        );
    }

    #[test]
    fn dividers_are_hit_only_in_the_panel_rows() {
        let area = Rect::new(0, 1, 100, 20);
        let lm = groups_with_widths(&[Some(50), Some(50)]);
        assert_eq!(lm.find_divider_at_position(50, 1, area), Some(0));
        assert_eq!(lm.find_divider_at_position(50, 20, area), Some(0));
        assert_eq!(lm.find_divider_at_position(50, 0, area), None, "menu row");
        assert_eq!(
            lm.find_divider_at_position(50, 21, area),
            None,
            "status bar"
        );
        assert_eq!(lm.find_divider_at_position(30, 5, area), None);
        assert!(groups_with_widths(&[Some(100)])
            .get_divider_positions(area)
            .is_empty());
    }

    #[test]
    fn a_panel_is_replaced_where_it_stands_across_groups() {
        let mut lm = LayoutManager::new();
        let config = make_config(80);
        for name in ["a", "b", "c"] {
            lm.add_panel(panel(name), &config, 200);
        }
        let focus = lm.active_panel_position();
        let names = |lm: &mut LayoutManager| {
            lm.iter_all_panels_mut()
                .map(|p| p.name())
                .collect::<Vec<_>>()
        };
        let before = names(&mut lm);
        let old = lm.replace_panel_at(1, panel("x")).unwrap();
        assert_eq!(old.name(), before[1]);
        let mut after = before.clone();
        after[1] = "x";
        assert_eq!(names(&mut lm), after);
        assert_eq!(lm.active_panel_position(), focus);
        assert!(lm.replace_panel_at(3, panel("y")).is_none());
    }

    #[test]
    fn focus_moves_to_a_waiting_panel_unless_the_focused_one_waits() {
        let mut lm = LayoutManager::new();
        let config = make_config(80);
        lm.add_panel(panel("a"), &config, 200);
        lm.add_panel(
            Box::new(MockPanel {
                waiting: true,
                ..MockPanel::new("b")
            }),
            &config,
            200,
        );
        lm.add_panel(panel("c"), &config, 200);
        let focused = |lm: &LayoutManager| lm.active_panel().map(|p| p.name());

        assert_ne!(focused(&lm), Some("b"));
        assert!(lm.focus_waiting_panel());
        assert_eq!(focused(&lm), Some("b"));
        assert!(!lm.focus_waiting_panel());
        assert_eq!(focused(&lm), Some("b"));
    }

    #[test]
    fn focus_stays_when_no_panel_waits() {
        let mut lm = LayoutManager::new();
        let config = make_config(80);
        lm.add_panel(panel("a"), &config, 200);
        lm.add_panel(panel("b"), &config, 200);
        let focus = lm.focus;
        assert!(!lm.focus_waiting_panel());
        assert_eq!(lm.focus, focus);
    }

    // =========================================================================
    // Panel stacking / unstacking
    // =========================================================================

    #[test]
    fn test_add_panel_to_empty_layout() {
        let mut lm = LayoutManager::new();
        let config = make_config(80);
        lm.add_panel(panel("a"), &config, 200);
        assert_eq!(lm.group_count(), 1);
        assert_eq!(lm.panel_count(), 1);
        assert_eq!(lm.focus, 0);
    }

    #[test]
    fn test_add_panel_creates_new_group_when_wide() {
        let mut lm = LayoutManager::new();
        let config = make_config(40); // threshold 40
        lm.add_panel(panel("a"), &config, 200);
        lm.add_panel(panel("b"), &config, 200);
        // 200 / 2 = 100 >= 40, so new group
        assert_eq!(lm.group_count(), 2);
        assert_eq!(lm.panel_count(), 2);
        assert_eq!(lm.focus, 1); // focus moves to new panel
    }

    #[test]
    fn test_add_panel_stacks_when_narrow() {
        let mut lm = LayoutManager::new();
        let config = make_config(80); // threshold 80
        lm.add_panel(panel("a"), &config, 100);
        lm.add_panel(panel("b"), &config, 100);
        // 100 / 2 = 50 < 80, so auto-stack
        assert_eq!(lm.group_count(), 1);
        assert_eq!(lm.panel_count(), 2);
    }

    #[test]
    fn test_unstack_panel_from_group() {
        let mut lm = LayoutManager::new();
        let config = make_config(80);
        // Create a single group with 2 panels (force stack)
        lm.add_panel(panel("a"), &config, 100);
        lm.add_panel(panel("b"), &config, 100);
        assert_eq!(lm.group_count(), 1);
        assert_eq!(lm.panel_count(), 2);

        // Unstack should create a new group
        lm.toggle_panel_stacking(200).unwrap();
        assert_eq!(lm.group_count(), 2);
        assert_eq!(lm.panel_count(), 2);
    }

    #[test]
    fn test_repeated_toggle_keeps_even_split() {
        let mut lm = LayoutManager::new();
        let config = make_config(80);
        // Two panels stacked in a single group.
        lm.add_panel(panel("a"), &config, 100);
        lm.add_panel(panel("b"), &config, 100);
        assert_eq!(lm.group_count(), 1);

        // Repeatedly toggle between stacked and side-by-side. Every time the
        // panels land side-by-side they should keep an even split, not collapse
        // the group to the minimum width.
        for cycle in 0..5 {
            lm.toggle_panel_stacking(200).unwrap();
            assert_eq!(lm.group_count(), 2, "cycle {cycle}: should be side-by-side");
            let widths = lm.calculate_actual_widths(200);
            assert_eq!(
                widths,
                vec![100, 100],
                "cycle {cycle}: unstack should be even"
            );

            lm.toggle_panel_stacking(200).unwrap();
            assert_eq!(
                lm.group_count(),
                1,
                "cycle {cycle}: should be stacked again"
            );
        }
    }

    #[test]
    fn test_unstack_preserves_other_group_widths() {
        let mut lm = LayoutManager::new();
        let config = make_config(20);
        // Three side-by-side groups at 100 each (300 wide), then stack a second
        // panel into the middle group.
        lm.add_panel(panel("a"), &config, 300);
        lm.add_panel(panel("b"), &config, 300);
        lm.add_panel(panel("c"), &config, 300);
        assert_eq!(lm.group_count(), 3);
        // Normalise to an even 100/100/100 baseline.
        lm.panel_groups[0].width = Some(100);
        lm.panel_groups[1].width = Some(100);
        lm.panel_groups[2].width = Some(100);
        lm.focus = 1;
        lm.panel_groups[1].add_panel(panel("b2"));
        assert_eq!(lm.panel_groups[1].len(), 2);

        // Unstacking the middle group splits *its* column in two and leaves the
        // outer groups untouched.
        lm.toggle_panel_stacking(300).unwrap();
        assert_eq!(lm.group_count(), 4);
        let widths = lm.calculate_actual_widths(300);
        assert_eq!(widths, vec![100, 50, 50, 100]);
    }

    #[test]
    fn test_three_panel_toggle_is_stable() {
        let mut lm = LayoutManager::new();
        let config = make_config(40);
        // Two panels side by side, normalised to an even baseline.
        lm.add_panel(panel("a"), &config, 200);
        lm.add_panel(panel("b"), &config, 200);
        assert_eq!(lm.group_count(), 2);
        lm.panel_groups[0].width = Some(100);
        lm.panel_groups[1].width = Some(100);
        // Stack a third panel under the right group.
        lm.focus = 1;
        lm.panel_groups[1].add_panel(panel("c"));
        assert_eq!(lm.panel_groups[1].len(), 2);

        // Toggling back and forth must be a round-trip: the right stack
        // splits to [100, 50, 50] when unstacked and recombines to [100, 100]
        // when re-stacked.
        for cycle in 0..5 {
            lm.toggle_panel_stacking(200).unwrap();
            assert_eq!(lm.group_count(), 3, "cycle {cycle}: should be unstacked");
            assert_eq!(
                lm.calculate_actual_widths(200),
                vec![100, 50, 50],
                "cycle {cycle}: unstacked widths"
            );

            lm.toggle_panel_stacking(200).unwrap();
            assert_eq!(lm.group_count(), 2, "cycle {cycle}: should be re-stacked");
            assert_eq!(
                lm.calculate_actual_widths(200),
                vec![100, 100],
                "cycle {cycle}: re-stacked widths"
            );
        }
    }

    #[test]
    fn test_stack_panel_merges_into_left() {
        let mut lm = LayoutManager::new();
        let config = make_config(40);
        lm.add_panel(panel("a"), &config, 200);
        lm.add_panel(panel("b"), &config, 200);
        assert_eq!(lm.group_count(), 2);

        // Focus on group 1 (single panel), stacking merges into left
        lm.focus = 1;
        lm.toggle_panel_stacking(200).unwrap();
        assert_eq!(lm.group_count(), 1);
        assert_eq!(lm.panel_count(), 2);
        assert_eq!(lm.focus, 0);
    }

    // =========================================================================
    // Focus tracking after layout changes
    // =========================================================================

    #[test]
    fn test_focus_updates_on_add_panel() {
        let mut lm = LayoutManager::new();
        let config = make_config(40);
        lm.add_panel(panel("a"), &config, 400);
        assert_eq!(lm.focus, 0);
        lm.add_panel(panel("b"), &config, 400);
        assert_eq!(lm.focus, 1);
        lm.add_panel(panel("c"), &config, 400);
        assert_eq!(lm.focus, 2);
    }

    #[test]
    fn test_add_panel_without_focus_preserves_focus() {
        let mut lm = LayoutManager::new();
        let config = make_config(40);
        lm.add_panel(panel("a"), &config, 400);
        lm.add_panel_without_focus(panel("b"), &config, 400);
        assert_eq!(lm.focus, 0); // focus stays on first panel
        assert_eq!(lm.group_count(), 2);
    }

    #[test]
    fn test_focus_after_close_last_group() {
        let mut lm = LayoutManager::new();
        let config = make_config(40);
        lm.add_panel(panel("a"), &config, 400);
        lm.add_panel(panel("b"), &config, 400);
        lm.focus = 1;
        lm.close_active_panel(400).unwrap();
        assert_eq!(lm.group_count(), 1);
        assert_eq!(lm.focus, 0);
    }

    #[test]
    fn removing_a_panel_by_position_keeps_the_focus_on_its_group() {
        let mut lm = LayoutManager::new();
        let config = make_config(40);
        lm.add_panel(panel("a"), &config, 400);
        lm.add_panel(panel("b"), &config, 400);
        lm.add_panel(panel("c"), &config, 400);
        lm.focus = 2;
        // The only panel of the first group: its group goes, the focus
        // follows "c" to its new index.
        assert_eq!(lm.remove_panel_at(0, 400).unwrap().name(), "a");
        assert_eq!(lm.group_count(), 2);
        assert_eq!(lm.focus, 1);
        assert!(lm.remove_panel_at(5, 400).is_none());
        assert_eq!(lm.remove_panel_at(1, 400).unwrap().name(), "c");
        assert_eq!(lm.focus, 0);
    }

    // =========================================================================
    // Width redistribution
    // =========================================================================

    #[test]
    fn test_single_group_gets_full_width() {
        let mut lm = LayoutManager::new();
        let config = make_config(40);
        lm.add_panel(panel("a"), &config, 200);
        lm.redistribute_widths_proportionally(200);
        assert_eq!(lm.panel_groups[0].width, Some(200));
    }

    #[test]
    fn test_widths_assigned_after_multiple_groups() {
        let mut lm = LayoutManager::new();
        let config = make_config(20);
        lm.add_panel(panel("a"), &config, 200);
        lm.add_panel(panel("b"), &config, 200);
        lm.add_panel(panel("c"), &config, 200);

        let widths = lm.calculate_actual_widths(200);
        let total: u16 = widths.iter().sum();
        // Total widths should equal available width
        assert_eq!(total, 200);
    }

    #[test]
    fn test_redistribute_widths_empty() {
        let mut lm = LayoutManager::new();
        // Should not panic
        lm.redistribute_widths_proportionally(200);
        assert!(lm.calculate_actual_widths(200).is_empty());
    }

    // =========================================================================
    // Panel navigation
    // =========================================================================

    #[test]
    fn test_next_prev_group_wrapping() {
        let mut lm = LayoutManager::new();
        let config = make_config(20);
        lm.add_panel(panel("a"), &config, 400);
        lm.add_panel(panel("b"), &config, 400);
        lm.add_panel(panel("c"), &config, 400);

        lm.focus = 0;
        lm.next_group();
        assert_eq!(lm.focus, 1);
        lm.next_group();
        assert_eq!(lm.focus, 2);
        // Wrap around
        lm.next_group();
        assert_eq!(lm.focus, 0);

        // prev wraps back
        lm.prev_group();
        assert_eq!(lm.focus, 2);
    }

    #[test]
    fn test_next_prev_panel_in_group() {
        let mut lm = LayoutManager::new();
        let config = make_config(80);
        // Force stacking
        lm.add_panel(panel("a"), &config, 100);
        lm.add_panel(panel("b"), &config, 100);
        lm.add_panel(panel("c"), &config, 100);
        assert_eq!(lm.group_count(), 1);

        let group = &lm.panel_groups[0];
        let initial_expanded = group.expanded_index();

        lm.next_panel_in_group();
        let after = lm.panel_groups[0].expanded_index();
        assert_eq!(after, (initial_expanded + 1) % 3);
    }

    // =========================================================================
    // Panel move operations
    // =========================================================================

    #[test]
    fn test_move_panel_to_next_group_swaps_single() {
        let mut lm = LayoutManager::new();
        let config = make_config(20);
        lm.add_panel(panel("a"), &config, 400);
        lm.add_panel(panel("b"), &config, 400);
        assert_eq!(lm.group_count(), 2);

        // Move group 0 (single panel) to next — this swaps the groups
        lm.focus = 0;
        lm.move_panel_to_next_group(400).unwrap();
        assert_eq!(lm.group_count(), 2); // swap, not merge
        assert_eq!(lm.focus, 1);
    }

    #[test]
    fn test_move_panel_to_prev_group_swaps_single() {
        let mut lm = LayoutManager::new();
        let config = make_config(20);
        lm.add_panel(panel("a"), &config, 400);
        lm.add_panel(panel("b"), &config, 400);
        assert_eq!(lm.group_count(), 2);

        lm.focus = 1;
        lm.move_panel_to_prev_group(400).unwrap();
        assert_eq!(lm.group_count(), 2); // swap, not merge
        assert_eq!(lm.focus, 0);
    }

    #[test]
    fn test_move_panel_from_stacked_group_merges() {
        let mut lm = LayoutManager::new();
        let config = make_config(80);
        // Create group with 2 stacked panels
        lm.add_panel(panel("a"), &config, 100);
        lm.add_panel(panel("b"), &config, 100);
        assert_eq!(lm.group_count(), 1);
        assert_eq!(lm.panel_count(), 2);

        // Now add a separate group (wide enough)
        let config2 = make_config(20);
        lm.add_panel(panel("c"), &config2, 400);
        assert_eq!(lm.group_count(), 2);

        // Focus on first group (has 2 panels), move expanded panel to next group
        lm.focus = 0;
        lm.panel_groups[0].set_expanded(1); // expand "b"
        lm.move_panel_to_next_group(400).unwrap();
        // "b" moved to group 1, group 0 still has "a"
        assert_eq!(lm.group_count(), 2);
        assert_eq!(lm.panel_groups[1].len(), 2); // c + b
    }

    #[test]
    fn test_move_panel_up_down_in_group() {
        let mut lm = LayoutManager::new();
        let config = make_config(80);
        lm.add_panel(panel("a"), &config, 100);
        lm.add_panel(panel("b"), &config, 100);
        lm.add_panel(panel("c"), &config, 100);
        assert_eq!(lm.group_count(), 1);

        // expanded is the last added panel ("c" at index 2)
        let group = &lm.panel_groups[0];
        assert_eq!(group.expanded_index(), 2);

        // Move down should be no-op (already at bottom)
        lm.move_panel_down_in_group().unwrap();
        assert_eq!(lm.panel_groups[0].expanded_index(), 2);

        // Move up should swap with index 1
        lm.move_panel_up_in_group().unwrap();
        assert_eq!(lm.panel_groups[0].expanded_index(), 1);
    }

    // =========================================================================
    // Edge cases
    // =========================================================================

    #[test]
    fn test_close_last_panel_removes_group() {
        let mut lm = LayoutManager::new();
        let config = make_config(40);
        lm.add_panel(panel("a"), &config, 200);
        lm.add_panel(panel("b"), &config, 200);
        assert_eq!(lm.group_count(), 2);

        // Close panel in second group
        lm.focus = 1;
        lm.close_active_panel(200).unwrap();
        assert_eq!(lm.group_count(), 1);
    }

    #[test]
    fn test_close_all_panels() {
        let mut lm = LayoutManager::new();
        let config = make_config(40);
        lm.add_panel(panel("a"), &config, 200);
        lm.close_active_panel(200).unwrap();
        assert_eq!(lm.group_count(), 0);
        assert!(!lm.has_panels());
        assert_eq!(lm.panel_count(), 0);
    }

    #[test]
    fn test_active_panel_with_no_panels() {
        let lm = LayoutManager::new();
        assert!(lm.active_panel().is_none());
    }

    /// Every panel a predicate names comes down, in every group, and taking
    /// them from the last to the first never skips one standing next to it.
    #[test]
    fn remove_panels_where_takes_every_match_wherever_it_stands() {
        let mut lm = LayoutManager::new();
        let config = make_config(200);
        // Two stacked in one group, then two of their own.
        lm.add_panel(panel("gone"), &config, 100);
        lm.add_panel(panel("kept"), &config, 100);
        lm.add_panel(panel("gone too"), &config, 400);
        lm.add_panel(panel("kept too"), &config, 400);
        assert_eq!((lm.group_count(), lm.panel_count()), (2, 4));
        let taken: Vec<String> = lm
            .remove_panels_where(|p| p.name().starts_with("gone"), 100)
            .into_iter()
            .map(|panel| panel.name().to_string())
            .collect();
        assert_eq!(taken, ["gone too", "gone"]);
        assert_eq!(lm.panel_count(), 2);
        let names: Vec<String> = lm
            .iter_all_panels_mut()
            .map(|p| p.name().to_string())
            .collect();
        assert_eq!(names, ["kept", "kept too"]);
        // Nothing left to take: the layout is untouched.
        assert!(lm
            .remove_panels_where(|p| p.name().starts_with("gone"), 100)
            .is_empty());
    }

    #[test]
    fn active_panel_position_counts_the_panels_of_earlier_groups() {
        let mut lm = LayoutManager::new();
        assert_eq!(lm.active_panel_position(), None);
        let config = make_config(80);
        // Two panels stacked in one group, then a third in a group of its own.
        lm.add_panel(panel("a"), &config, 100);
        lm.add_panel(panel("b"), &config, 100);
        lm.add_panel(panel("c"), &config, 400);
        assert_eq!((lm.group_count(), lm.panel_count()), (2, 3));
        let names = |lm: &mut LayoutManager| {
            lm.iter_all_panels_mut()
                .map(|p| p.name())
                .collect::<Vec<_>>()
        };
        let position = lm.active_panel_position().unwrap();
        assert_eq!(position, 2);
        assert_eq!(names(&mut lm)[position], lm.active_panel().unwrap().name());
        lm.set_focus(0);
        let position = lm.active_panel_position().unwrap();
        assert_eq!(names(&mut lm)[position], lm.active_panel().unwrap().name());
    }

    #[test]
    fn test_next_group_with_no_panels() {
        let mut lm = LayoutManager::new();
        // Should not panic
        lm.next_group();
        lm.prev_group();
        assert_eq!(lm.focus, 0);
    }

    #[test]
    fn test_set_focus_out_of_bounds() {
        let mut lm = LayoutManager::new();
        let config = make_config(40);
        lm.add_panel(panel("a"), &config, 200);
        lm.set_focus(100); // out of bounds
        assert_eq!(lm.focus, 0); // unchanged
    }

    /// The update/stale split follows what is on screen, not focus: with free
    /// heights every panel of a column shows content; the fullscreen preset
    /// or a manual shrink to the title bar is what hides one.
    #[test]
    fn visibility_follows_content_height_not_focus() {
        let config = make_config(200);
        let mut lm = LayoutManager::new();
        lm.add_panel(Box::new(MockPanel::new("a")), &config, 80);
        lm.add_panel(Box::new(MockPanel::new("b")), &config, 80);
        lm.add_panel(Box::new(MockPanel::new("c")), &config, 80);
        assert_eq!(
            lm.panel_groups.len(),
            1,
            "threshold forces one stacked column"
        );
        assert_eq!(lm.panel_groups[0].expanded_index(), 2);

        let visible = |lm: &mut LayoutManager| -> Vec<bool> {
            lm.iter_all_panels_with_visibility_mut(30)
                .map(|(_, v)| v)
                .collect()
        };
        assert_eq!(visible(&mut lm), vec![true, true, true]);

        lm.panel_groups[0].toggle_fullscreen(30);
        assert_eq!(visible(&mut lm), vec![false, false, true]);
        lm.panel_groups[0].toggle_fullscreen(30);

        lm.panel_groups[0].set_split_heights(vec![1, 14, 15]);
        assert_eq!(visible(&mut lm), vec![false, true, true]);
        assert_eq!(lm.iter_visible_panels_mut(30).count(), 2);
    }
}
