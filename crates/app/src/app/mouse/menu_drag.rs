//! Dragging a menu title along the menu bar into another order.
//!
//! The press opens the menu, as a click on a title does; dragging moves the
//! title as the cursor crosses the other movable ones, and letting go saves
//! the order in the global settings (`[menu] items`). Options and Projects
//! stay last and neither move nor are passed. `Esc` puts the order back.

use anyhow::Result;
use termide_ui_render::{
    menu_bar_order, menu_movable, menu_name_of, set_menu_bar_order, MenuLayout,
};

use super::project_drag::drop_place;
use crate::app::App;

/// A menu title held by the mouse.
pub(in crate::app) struct MenuDrag {
    /// The menu, by index.
    menu: usize,
    /// The order of the bar when the press began, for `Esc` to restore.
    original: Vec<usize>,
    /// The cursor on the last event: a title moves only towards where the
    /// cursor heads (see [`drop_place`]).
    last_x: u16,
    moved: bool,
}

impl App {
    /// Hold menu `menu` on a press over its title at column `x`, when it
    /// can move.
    pub(in crate::app) fn begin_menu_drag(&mut self, menu: usize, x: u16) {
        if !menu_movable(menu) {
            return;
        }
        self.menu_drag = Some(MenuDrag {
            menu,
            original: menu_bar_order(),
            last_x: x,
            moved: false,
        });
    }

    pub(in crate::app) fn is_dragging_menu(&self) -> bool {
        self.menu_drag.is_some()
    }

    /// Follow the cursor on `Drag(Left)`: crossing another movable title
    /// moves the held one to its place.
    pub(in crate::app) fn handle_menu_drag_move(&mut self, x: u16, y: u16) {
        let Some(drag) = self.menu_drag.as_mut() else {
            return;
        };
        let heading = i32::from(x) - i32::from(drag.last_x);
        drag.last_x = x;
        let menu = drag.menu;
        let hovered = (y == 0)
            .then(|| MenuLayout::compute().menu_at(x))
            .flatten()
            .filter(|&hovered| menu_movable(hovered));
        let order = menu_bar_order();
        let place = |index: usize| order.iter().position(|&m| m == index);
        let (Some(current), Some(target)) = (place(menu), hovered.and_then(place)) else {
            return;
        };
        if let Some(target) = drop_place(current, target, heading) {
            set_menu_bar_order(moved(&order, current, target));
            drag.moved = true;
            self.state.needs_redraw = true;
        }
    }

    /// Let go on `Up(Left)`, or when the release was lost: a moved title
    /// stays, and the order is saved.
    pub(in crate::app) fn handle_menu_drag_end(&mut self) -> Result<()> {
        let Some(drag) = self.menu_drag.take() else {
            return Ok(());
        };
        if !drag.moved {
            return Ok(());
        }
        let items: Vec<String> = menu_bar_order()
            .into_iter()
            .filter(|&m| menu_movable(m))
            .filter_map(menu_name_of)
            .map(str::to_string)
            .collect();
        if let Err(e) = self.save_global_preference(|config| config.menu.items = items.clone()) {
            log::warn!("Failed to save the menu order: {e}");
            self.state
                .set_error(termide_i18n::t().settings_save_failed_fmt(&e.to_string()));
        }
        Ok(())
    }

    /// `Esc` while holding a title: put the order back.
    pub(in crate::app) fn cancel_menu_drag(&mut self) {
        if let Some(drag) = self.menu_drag.take() {
            if drag.moved {
                set_menu_bar_order(drag.original);
                self.state.needs_redraw = true;
            }
        }
    }
}

/// `order` with the menu at `from` moved to `to`.
fn moved(order: &[usize], from: usize, to: usize) -> Vec<usize> {
    let mut order = order.to_vec();
    let menu = order.remove(from);
    order.insert(to, menu);
    order
}

#[cfg(test)]
mod tests {
    use super::moved;

    #[test]
    fn a_menu_moves_to_the_place_it_crosses() {
        assert_eq!(moved(&[0, 1, 2, 3, 4, 5], 0, 2), [1, 2, 0, 3, 4, 5]);
        assert_eq!(moved(&[0, 1, 2, 3, 4, 5], 3, 0), [3, 0, 1, 2, 4, 5]);
    }
}
