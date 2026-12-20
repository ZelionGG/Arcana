use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, SharedString};

use crate::app_state::{set_notice, with_app_state, AppState, SharedState};
use crate::play::toggle_fullscreen;
use crate::shelf::{shift_filter, toggle_favorite};
use crate::{
    AppMode, HiddenPinBridge, MainWindow, NoticeKind, OnboardingBridge, SettingsBridge, SheetBridge,
};

static GAMEPAD_ON: AtomicBool = AtomicBool::new(true);
static WINDOW_ACTIVE: AtomicBool = AtomicBool::new(false);
static GAME_IN_FRONT: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_gamepad(ui: &MainWindow, on: bool) {
    if !on {
        ui.set_pad_hints(false);
    }
    GAMEPAD_ON.store(on, Ordering::Relaxed);
}

pub(crate) fn set_window_active(on: bool) {
    WINDOW_ACTIVE.store(on, Ordering::Release);
}

pub(crate) fn window_active() -> bool {
    WINDOW_ACTIVE.load(Ordering::Acquire)
}

pub(crate) fn set_game_running(on: bool) {
    GAME_IN_FRONT.store(on, Ordering::Release);
}

/// The pad is a seat-wide evdev device. Act only while navigation is on, this
/// window has keyboard focus, and the running game is not the one in front.
pub(crate) fn accepts_pad(nav: bool, os_active: bool, game_in_front: bool) -> bool {
    nav && os_active && !game_in_front
}

fn watch_window_active(ui: &MainWindow) {
    use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};

    let weak = ui.as_weak();
    ui.window().on_winit_window_event(move |_, event| {
        match event {
            WindowEvent::Focused(active) => set_window_active(*active),
            WindowEvent::CursorMoved { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::Touch(_) => {
                if let Some(ui) = weak.upgrade() {
                    ui.set_show_focus(false);
                }
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

pub(crate) fn sync_window_active(ui: &MainWindow) {
    use slint::winit_030::WinitWindowAccessor;

    let Some(active) = ui.window().with_winit_window(|window| window.has_focus()) else {
        return;
    };
    set_window_active(active);
}

pub(crate) enum PadAction {
    Left,
    Right,
    ReleaseRow,
    ScrollNotes(bool),
    Up,
    Down,
    Confirm,
    Back,
    Options,
    Favorite,
    Settings,
    Fullscreen,
    Sort,
    FilterPrev,
    FilterNext,
    CursorLeft,
    CursorRight,
}

pub(crate) fn pad_active() -> bool {
    accepts_pad(
        GAMEPAD_ON.load(Ordering::Relaxed),
        WINDOW_ACTIVE.load(Ordering::Acquire),
        GAME_IN_FRONT.load(Ordering::Acquire),
    )
}

pub(crate) fn spawn_gamepad(ui: &MainWindow, shared: Arc<Mutex<SharedState>>) {
    watch_window_active(ui);
    let ui = ui.as_weak();
    std::thread::spawn(move || {
        let Ok(mut gilrs) = gilrs::Gilrs::new() else {
            return;
        };
        let mut horizontal = None;
        let mut last_stick = Instant::now() - Duration::from_secs(1);
        let mut last_scroll = last_stick;
        loop {
            while let Some(gilrs::Event { id, event, .. }) = gilrs.next_event() {
                if matches!(event, gilrs::EventType::Disconnected)
                    && gilrs.gamepads().next().is_none()
                {
                    let _ = ui.upgrade_in_event_loop(|ui| ui.set_pad_hints(false));
                }
                let action = match event {
                    gilrs::EventType::ButtonPressed(button, code) => match button {
                        gilrs::Button::DPadLeft | gilrs::Button::DPadRight => {
                            let right = button == gilrs::Button::DPadRight;
                            horizontal = Some((id, code, right));
                            Some(if right {
                                PadAction::Right
                            } else {
                                PadAction::Left
                            })
                        }
                        gilrs::Button::DPadUp => Some(PadAction::Up),
                        gilrs::Button::DPadDown => Some(PadAction::Down),
                        gilrs::Button::South => Some(PadAction::Confirm),
                        gilrs::Button::East => Some(PadAction::Back),
                        gilrs::Button::West => Some(PadAction::Options),
                        gilrs::Button::North => Some(PadAction::Favorite),
                        gilrs::Button::Select => Some(PadAction::Settings),
                        gilrs::Button::LeftThumb => Some(PadAction::Sort),
                        gilrs::Button::Start => Some(PadAction::Fullscreen),
                        gilrs::Button::LeftTrigger2 => Some(PadAction::CursorLeft),
                        gilrs::Button::RightTrigger2 => Some(PadAction::CursorRight),
                        gilrs::Button::LeftTrigger => Some(PadAction::FilterPrev),
                        gilrs::Button::RightTrigger => Some(PadAction::FilterNext),
                        _ => None,
                    },
                    gilrs::EventType::ButtonReleased(_, code)
                        if horizontal
                            .is_some_and(|(device, source, _)| (device, source) == (id, code)) =>
                    {
                        horizontal = None;
                        Some(PadAction::ReleaseRow)
                    }
                    gilrs::EventType::Disconnected
                        if horizontal.is_some_and(|(device, ..)| device == id) =>
                    {
                        horizontal = None;
                        Some(PadAction::ReleaseRow)
                    }
                    gilrs::EventType::AxisChanged(gilrs::Axis::LeftStickX, value, code) => {
                        let right = value > 0.;
                        if value.abs() < 0.4
                            && horizontal
                                .is_some_and(|(device, source, _)| (device, source) == (id, code))
                        {
                            horizontal = None;
                            Some(PadAction::ReleaseRow)
                        } else if value.abs() >= 0.55 && horizontal != Some((id, code, right)) {
                            horizontal = Some((id, code, right));
                            Some(if right {
                                PadAction::Right
                            } else {
                                PadAction::Left
                            })
                        } else {
                            None
                        }
                    }
                    gilrs::EventType::AxisChanged(gilrs::Axis::RightStickY, value, _)
                        if value.abs() >= 0.55
                            && last_scroll.elapsed() >= Duration::from_millis(220) =>
                    {
                        last_scroll = Instant::now();
                        Some(PadAction::ScrollNotes(value > 0.))
                    }
                    gilrs::EventType::AxisChanged(gilrs::Axis::LeftStickY, value, _) => {
                        if value.abs() < 0.55 || last_stick.elapsed() < Duration::from_millis(220) {
                            None
                        } else {
                            last_stick = Instant::now();
                            Some(if value > 0. {
                                PadAction::Up
                            } else {
                                PadAction::Down
                            })
                        }
                    }
                    _ => None,
                };
                if let Some(action) = action {
                    if !pad_active() && !matches!(action, PadAction::ReleaseRow) {
                        continue;
                    }
                    let ui = ui.clone();
                    let shared = shared.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        dispatch_queued_pad(&ui, &shared, action);
                    });
                }
            }
            gilrs.inc();
            std::thread::sleep(Duration::from_millis(16));
        }
    });
}

// Focus can change after the polling thread has queued the button.
pub(crate) fn dispatch_queued_pad(
    ui: &slint::Weak<MainWindow>,
    shared: &Arc<Mutex<SharedState>>,
    action: PadAction,
) {
    if pad_active() || matches!(action, PadAction::ReleaseRow) {
        with_app_state(shared, |state| apply_pad(ui, state, action));
    }
}

fn apply_onboarding_pad(
    ui: &MainWindow,
    ob: &OnboardingBridge<'_>,
    state: &AppState,
    action: PadAction,
) {
    if ob.get_finishing() {
        return;
    }
    match action {
        PadAction::Fullscreen => toggle_fullscreen(ui, state),
        PadAction::Back => {
            if ob.get_skip_confirm() {
                ob.invoke_cancel_skip();
            } else if ob.get_can_go_back() && !ob.get_proton_busy() {
                ob.invoke_prev_step();
            } else if ob.get_step() == 0 {
                ob.invoke_request_skip();
            }
        }
        PadAction::Confirm => {
            if ob.get_skip_confirm() {
                ob.invoke_confirm_skip();
            } else if ob.get_step() == 3 {
                if !ob.get_proton_busy() {
                    ob.invoke_finish();
                }
            } else {
                ob.invoke_next_step();
            }
        }
        PadAction::Left if !ob.get_skip_confirm() && ob.get_step() == 1 => {
            ob.invoke_pick_faugus_mode((ob.get_faugus_mode() - 1).max(0));
        }
        PadAction::Right if !ob.get_skip_confirm() && ob.get_step() == 1 => {
            ob.invoke_pick_faugus_mode((ob.get_faugus_mode() + 1).min(2));
        }
        _ => {}
    }
}

fn apply_pin_pad(pin: &HiddenPinBridge<'_>, action: PadAction) {
    match action {
        PadAction::Back => pin.invoke_cancel(),
        _ if pin.get_busy() || pin.get_wait_min() > 0 => {}
        PadAction::Left => pin.invoke_move(-1, 0),
        PadAction::Right => pin.invoke_move(1, 0),
        PadAction::Up => pin.invoke_move(0, -1),
        PadAction::Down => pin.invoke_move(0, 1),
        PadAction::Confirm => pin.invoke_press(),
        _ => {}
    }
}

pub(crate) fn send_key(ui: &MainWindow, key: Key) {
    send_text(ui, key.into());
}

pub(crate) fn send_text(ui: &MainWindow, text: SharedString) {
    // Navigation reuses Slint key events. These are not physical keyboard input.
    ui.set_synthetic_key(true);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    ui.set_synthetic_key(false);
}

fn apply_mode_pad(ui: &MainWindow, state: &AppState, action: PadAction) {
    let shelf = ui.get_mode() == AppMode::Shelf;
    if ui.get_mode() == AppMode::About && ui.get_history_open() {
        let key = match action {
            PadAction::FilterPrev => Key::LeftArrow,
            PadAction::FilterNext => Key::RightArrow,
            PadAction::Left => Key::Backtab,
            PadAction::Right => Key::Tab,
            PadAction::Up => Key::UpArrow,
            PadAction::Down => Key::DownArrow,
            PadAction::Confirm => Key::Return,
            PadAction::Back => Key::Escape,
            _ => return,
        };
        return send_key(ui, key);
    }
    if ui.get_mode() == AppMode::GameMenu {
        let key = match action {
            PadAction::Back => Key::Escape,
            PadAction::Up => Key::UpArrow,
            PadAction::Down => Key::DownArrow,
            PadAction::Left => Key::LeftArrow,
            PadAction::Right => Key::RightArrow,
            PadAction::Confirm => Key::Return,
            _ => return,
        };
        return send_key(ui, key);
    }
    let row = shelf && ui.get_window_focused();
    match action {
        PadAction::Back => send_key(ui, Key::Escape),
        PadAction::Left if row => ui.invoke_step_game(-1, true),
        PadAction::Right if row => ui.invoke_step_game(1, true),
        PadAction::ScrollNotes(_)
        | PadAction::ReleaseRow
        | PadAction::CursorLeft
        | PadAction::CursorRight => {}
        PadAction::Up if row => send_key(ui, Key::Backtab),
        PadAction::Down if row => send_key(ui, Key::Tab),
        PadAction::Left => crate::navigation::step(ui, -1, 0),
        PadAction::Right => crate::navigation::step(ui, 1, 0),
        PadAction::Up => crate::navigation::step(ui, 0, -1),
        PadAction::Down => crate::navigation::step(ui, 0, 1),
        PadAction::Confirm if ui.get_search_focused() => {}
        PadAction::Confirm if row => ui.invoke_activate_shelf(),
        PadAction::Confirm => {
            send_key(ui, Key::Return);
            if shelf && ui.get_search_focused() {
                ui.invoke_keyboard_start();
            }
        }
        _ if !shelf || ui.get_search_focused() => {}
        PadAction::Fullscreen => toggle_fullscreen(ui, state),
        PadAction::Sort => ui.invoke_open_sort(),
        PadAction::Settings => ui.invoke_request_settings(),
        PadAction::Options => ui.invoke_request_options(),
        PadAction::Favorite => toggle_favorite(ui, state),
        PadAction::FilterPrev => shift_filter(ui, -1),
        PadAction::FilterNext => shift_filter(ui, 1),
    }
}

pub(crate) fn apply_pad(ui: &slint::Weak<MainWindow>, state: &AppState, action: PadAction) {
    let Some(ui) = ui.upgrade() else {
        return;
    };
    if matches!(action, PadAction::ReleaseRow) {
        ui.invoke_release_pad();
        return;
    }
    let action = match action {
        PadAction::ScrollNotes(_) if ui.get_mode() != AppMode::About || !ui.get_history_open() => {
            return
        }
        PadAction::ScrollNotes(true) => PadAction::Up,
        PadAction::ScrollNotes(false) => PadAction::Down,
        other => other,
    };
    ui.set_show_focus(true);
    ui.set_pad_hints(true);
    if ui.get_keyboard_open() {
        return crate::keyboard::handle(&ui, state, action);
    }
    let ob = ui.global::<OnboardingBridge>();
    let settings = ui.global::<SettingsBridge>();
    if settings.get_disable_count() >= 0 {
        match action {
            PadAction::Back => settings.invoke_finish_disable(false),
            PadAction::Left => crate::navigation::step(&ui, -1, 0),
            PadAction::Right => crate::navigation::step(&ui, 1, 0),
            PadAction::Confirm => send_key(&ui, Key::Return),
            _ => {}
        }
        return;
    }
    if settings.get_archive_phase() == crate::ArchivePhase::Confirm {
        match action {
            PadAction::Back => settings.invoke_cancel_restore(),
            PadAction::Confirm if settings.get_replace_selected() => {
                settings.invoke_confirm_restore()
            }
            PadAction::Confirm => settings.invoke_cancel_restore(),
            PadAction::Left => settings.set_replace_selected(false),
            PadAction::Right => settings.set_replace_selected(true),
            _ => {}
        }
        return;
    }
    if crate::archive_panel::busy(&ui) {
        return;
    }
    if ob.get_open() {
        if ob.get_search_focused() {
            if matches!(action, PadAction::Confirm) && ui.invoke_keyboard_start() {
                return;
            }
            ui.set_onboarding_restore_keys(true);
            return;
        }
        apply_onboarding_pad(&ui, &ob, state, action);
        return;
    }
    let pin = ui.global::<HiddenPinBridge>();
    if pin.get_open() {
        apply_pin_pad(&pin, action);
        return;
    }
    if ui.get_mode() == AppMode::Settings && !settings.get_proton_open() {
        let tab = settings.get_tab();
        match action {
            PadAction::FilterPrev => {
                settings.set_tab((tab + 2) % 3);
                return;
            }
            PadAction::FilterNext => {
                settings.set_tab((tab + 1) % 3);
                return;
            }
            _ => {}
        }
    }
    let notice = ui.get_notice();
    if !matches!(
        notice,
        NoticeKind::None | NoticeKind::Shortcut | NoticeKind::BackupDone | NoticeKind::RestoreDone
    ) {
        if matches!(action, PadAction::Back) {
            set_notice(&ui, NoticeKind::None, None);
        }
        return;
    }
    if ui.get_mode() == AppMode::Add && matches!(action, PadAction::Options) {
        let sheet = ui.global::<SheetBridge>();
        if !sheet.get_add_editing() {
            sheet.set_add_art_open(!sheet.get_add_art_open());
        }
        return;
    }
    if matches!(action, PadAction::Confirm) && ui.invoke_keyboard_start() {
        return;
    }
    apply_mode_pad(&ui, state, action);
}

#[cfg(test)]
mod tests {
    use super::accepts_pad;

    #[test]
    fn accepts_pad_requires_focus_and_an_idle_library() {
        assert!(accepts_pad(true, true, false));
        assert!(!accepts_pad(false, true, false));
        assert!(!accepts_pad(true, false, false));
        assert!(!accepts_pad(true, true, true));
    }
}
