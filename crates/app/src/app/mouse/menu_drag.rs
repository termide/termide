//! Dragging a menu title or an indicator along the menu bar into another
//! order.
//!
//! The press opens the menu or the indicator's window, as a click does;
//! dragging moves the item as the cursor crosses the others of its kind, and
//! letting go saves the order in the global settings (`[menu] items` and
//! `indicators`). Projects stays last and neither moves nor is passed. `Esc`
//! puts the order back.

use anyhow::Result;
use termide_ui_render::{
    indicator_name_of, indicator_order, menu_bar_order, menu_movable, menu_name_of,
    set_indicator_order, set_menu_bar_order, MenuLayout,
};

use super::project_drag::drop_place;
use crate::app::App;

/// A menu title or an indicator held by the mouse.
pub(in crate::app) struct MenuDrag {
    /// The menu or indicator, by navigation index.
    item: usize,
    /// The order of the bar when the press began, for `Esc` to restore.
    original: Vec<usize>,
    /// The cursor on the last event: an item moves only towards where the
    /// cursor heads (see [`drop_place`]).
    last_x: u16,
    moved: bool,
}

/// The order `item` is in: that of the menus or of the indicators.
fn order_of(item: usize) -> Vec<usize> {
    if is_indicator(item) {
        indicator_order()
    } else {
        menu_bar_order()
    }
}

fn set_order_of(item: usize, order: Vec<usize>) {
    if is_indicator(item) {
        set_indicator_order(order);
    } else {
        set_menu_bar_order(order);
    }
}

fn is_indicator(item: usize) -> bool {
    indicator_name_of(item).is_some()
}

impl App {
    /// Hold the menu or indicator `item` on a press over it at column `x`,
    /// when it can move.
    pub(in crate::app) fn begin_menu_drag(&mut self, item: usize, x: u16) {
        if !menu_movable(item) && !is_indicator(item) {
            return;
        }
        self.menu_drag = Some(MenuDrag {
            item,
            original: order_of(item),
            last_x: x,
            moved: false,
        });
    }

    pub(in crate::app) fn is_dragging_menu(&self) -> bool {
        self.menu_drag.is_some()
    }

    /// Follow the cursor on `Drag(Left)`: crossing another movable item
    /// of its kind moves the held one to its place.
    pub(in crate::app) fn handle_menu_drag_move(&mut self, x: u16, y: u16) {
        let Some(drag) = self.menu_drag.as_mut() else {
            return;
        };
        let heading = i32::from(x) - i32::from(drag.last_x);
        drag.last_x = x;
        let item = drag.item;
        let hovered = if y != 0 {
            None
        } else if is_indicator(item) {
            self.menu_bar().indicator_at(x)
        } else {
            MenuLayout::compute()
                .menu_at(x)
                .filter(|&hovered| menu_movable(hovered))
        };
        let order = order_of(item);
        let place = |index: usize| order.iter().position(|&m| m == index);
        let (Some(current), Some(target)) = (place(item), hovered.and_then(place)) else {
            return;
        };
        if let Some(target) = drop_place(current, target, heading) {
            self.reorder_bar(item, moved(&order, current, target));
            if let Some(drag) = self.menu_drag.as_mut() {
                drag.moved = true;
            }
        }
    }

    /// Put the menus or indicators `item` is one of in `order`; the window of
    /// an open indicator follows it, as a dropdown follows its title.
    fn reorder_bar(&mut self, item: usize, order: Vec<usize>) {
        set_order_of(item, order);
        if is_indicator(item)
            && self.state.is_menu_open()
            && self.state.ui.selected_menu_item == Some(item)
        {
            self.open_indicator_as_submenu(item);
        }
        self.state.needs_redraw = true;
    }

    /// Let go on `Up(Left)`, or when the release was lost: a moved item
    /// stays, and the order is saved.
    pub(in crate::app) fn handle_menu_drag_end(&mut self) -> Result<()> {
        let Some(drag) = self.menu_drag.take() else {
            return Ok(());
        };
        if !drag.moved {
            return Ok(());
        }
        let indicators = is_indicator(drag.item);
        let names: Vec<String> = order_of(drag.item)
            .into_iter()
            .filter_map(|item| {
                if indicators {
                    indicator_name_of(item)
                } else {
                    menu_name_of(item).filter(|_| menu_movable(item))
                }
            })
            .map(str::to_string)
            .collect();
        let saved = self.save_global_preference(|config| {
            if indicators {
                config.menu.indicators = names.clone();
            } else {
                config.menu.items = names.clone();
            }
        });
        if let Err(e) = saved {
            log::warn!("Failed to save the menu bar's order: {e}");
            self.state
                .set_error(termide_i18n::t().settings_save_failed_fmt(&e.to_string()));
        }
        Ok(())
    }

    /// `Esc` while holding an item: put the order back.
    pub(in crate::app) fn cancel_menu_drag(&mut self) {
        if let Some(drag) = self.menu_drag.take() {
            if drag.moved {
                self.reorder_bar(drag.item, drag.original);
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
