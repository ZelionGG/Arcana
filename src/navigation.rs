// Slint 1.19 exposes focus traversal and control geometry through i-slint-core.
// Inspect the chain without focusing intermediate fields (blur can start a search).
use i_slint_core::{
    input::FocusReason,
    item_tree::{ItemRc, ParentItemTraversalMode::StopAtPopups},
    items::{Clip, Flickable, FocusScope, TextInput},
    lengths::LogicalRect,
    window::WindowInner,
};
use slint::{platform::Key, ComponentHandle};
use std::ops::ControlFlow;

use crate::MainWindow;

struct Control {
    rect: LogicalRect,
    scroll: Option<ItemRc>,
    visible: bool,
}

fn bounds(item: &ItemRc) -> Option<Control> {
    let control = if let Some(scope) = item.downcast::<FocusScope>() {
        // Arcana keeps the keyboard scope at zero width to preserve first clicks.
        // Its parent paints the actual focus ring. Skip the window shortcut scope.
        let scope = scope.as_pin_ref();
        if item.geometry().width() != 0. || !scope.enabled() || !scope.focus_on_tab_navigation() {
            return None;
        }
        item.parent_item(StopAtPopups)?
    } else {
        if !item.downcast::<TextInput>()?.as_pin_ref().enabled() {
            return None;
        }
        item.clone()
    };
    // A scroll view may reveal another row. A hidden panel must stay unreachable.
    let mut scroll = None;
    let mut parent = control.parent_item(StopAtPopups);
    while let Some(ancestor) = parent {
        if let Some(clip) = ancestor.downcast::<Clip>() {
            let clip = clip.as_pin_ref();
            if clip.is_visibility_clip() && clip.clip() {
                return None;
            }
        }
        if ancestor.downcast::<Flickable>().is_some() {
            scroll = Some(ancestor.clone());
        }
        parent = ancestor.parent_item(StopAtPopups);
    }
    let visible = control.is_visible();
    if !visible && scroll.is_none() {
        return None;
    }
    let mut rect = control.geometry();
    rect.origin = control.map_to_window(rect.origin);
    Some(Control {
        rect,
        scroll,
        visible,
    })
}

fn distance(origin: &Control, target: Control, dx: i32, dy: i32) -> Option<(bool, f32)> {
    let same_area = origin.scroll == target.scroll;
    if !target.visible && !same_area {
        return None;
    }
    let from = origin.rect;
    let to = target.rect;
    let delta = to.center() - from.center();
    if dx != 0 {
        // Horizontal moves stay on a row, including controls of different heights.
        let forward = delta.x * dx as f32;
        return (same_area
            && forward > 0.
            && from.min_y() < to.max_y()
            && to.min_y() < from.max_y())
        .then_some((false, forward + delta.y.abs()));
    }
    let forward = delta.y * dy as f32;
    if forward <= 0. || (from.min_y() < to.max_y() && to.min_y() < from.max_y()) {
        return None;
    }
    // Prefer the same column, then the closest center on the next row.
    let gap = (from.min_x() - to.max_x())
        .max(to.min_x() - from.max_x())
        .max(0.);
    // Finish the column inside a scrolling form before moving to its fixed footer.
    if origin.scroll.is_some() && same_area && gap > 0. {
        return None;
    }
    let leave_column = origin.scroll.is_some() && !same_area;
    Some((leave_column, forward + gap * 2. + delta.x.abs() * 0.1))
}

pub(crate) fn keyboard_step(ui: &MainWindow, dx: i32, dy: i32) -> bool {
    let window = WindowInner::from_pub(ui.window());
    if !window.active_popups().is_empty() {
        return false;
    }
    let input = window
        .focus_item
        .borrow()
        .upgrade()
        .and_then(|item| item.downcast::<TextInput>());
    if input.is_some_and(|input| dx != 0 || !input.as_pin_ref().single_line()) {
        return false;
    }
    step(ui, dx, dy);
    true
}

pub(crate) fn step(ui: &MainWindow, dx: i32, dy: i32) {
    let window = WindowInner::from_pub(ui.window());
    if !window.active_popups().is_empty() {
        if dy != 0 {
            crate::gamepad::send_key(ui, if dy < 0 { Key::UpArrow } else { Key::DownArrow });
        }
        return;
    }
    // Closing an archive dialog hands focus back to the shortcut scope.
    if ui.get_window_focused() {
        crate::gamepad::send_key(ui, Key::Tab);
        return;
    }
    let Some(current) = window.focus_item.borrow().upgrade() else {
        return;
    };
    let Some(from) = bounds(&current) else { return };
    let mut best = None;
    let mut closest = (true, f32::INFINITY);
    ItemRc::new(window.component(), 0).visit_descendants::<()>(|candidate| {
        if let Some(score) = bounds(candidate).and_then(|to| distance(&from, to, dx, dy)) {
            if score < closest {
                closest = score;
                best = Some(candidate.clone());
            }
        }
        ControlFlow::Continue(())
    });
    if let Some(target) = best {
        window.set_focus_item(&target, true, FocusReason::TabNavigation);
    }
}
