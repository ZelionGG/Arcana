use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use crate::app_state::{set_notice, with_app_state, AppState, SharedState};
use crate::play::toggle_fullscreen;
use crate::shelf::{shift_filter, toggle_favorite};
use crate::{
    AppMode, ArtBridge, HiddenPinBridge, LaunchBridge, MainWindow, NoticeKind, OnboardingBridge,
    SettingsBridge, SheetBridge,
};

static GAMEPAD_ON: AtomicBool = AtomicBool::new(true);
static WINDOW_ACTIVE: AtomicBool = AtomicBool::new(false);
static GAME_IN_FRONT: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_gamepad(on: bool) {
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
    use slint::winit_030::{winit, EventResult, WinitWindowAccessor};

    ui.window().on_winit_window_event(|_, event| {
        if let winit::event::WindowEvent::Focused(active) = event {
            set_window_active(*active);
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
    Up,
    Down,
    Confirm,
    Back,
    Options,
    Favorite,
    Fullscreen,
    FilterPrev,
    FilterNext,
}

pub(crate) fn spawn_gamepad(ui: &MainWindow, shared: Arc<Mutex<SharedState>>) {
    watch_window_active(ui);
    let ui = ui.as_weak();
    std::thread::spawn(move || {
        let Ok(mut gilrs) = gilrs::Gilrs::new() else {
            return;
        };
        let mut last_stick = Instant::now() - Duration::from_secs(1);
        loop {
            while let Some(gilrs::Event { event, .. }) = gilrs.next_event() {
                let action = match event {
                    gilrs::EventType::ButtonPressed(button, _) => match button {
                        gilrs::Button::DPadLeft => Some(PadAction::Left),
                        gilrs::Button::DPadRight => Some(PadAction::Right),
                        gilrs::Button::DPadUp => Some(PadAction::Up),
                        gilrs::Button::DPadDown => Some(PadAction::Down),
                        gilrs::Button::South => Some(PadAction::Confirm),
                        gilrs::Button::East => Some(PadAction::Back),
                        gilrs::Button::West => Some(PadAction::Options),
                        gilrs::Button::North => Some(PadAction::Favorite),
                        gilrs::Button::Start => Some(PadAction::Fullscreen),
                        gilrs::Button::LeftTrigger => Some(PadAction::FilterPrev),
                        gilrs::Button::RightTrigger => Some(PadAction::FilterNext),
                        _ => None,
                    },
                    gilrs::EventType::AxisChanged(gilrs::Axis::LeftStickX, value, _) => {
                        if value.abs() < 0.55 || last_stick.elapsed() < Duration::from_millis(220) {
                            None
                        } else {
                            last_stick = Instant::now();
                            Some(if value < 0.0 {
                                PadAction::Left
                            } else {
                                PadAction::Right
                            })
                        }
                    }
                    _ => None,
                };
                if let Some(action) = action {
                    if !accepts_pad(
                        GAMEPAD_ON.load(Ordering::Relaxed),
                        WINDOW_ACTIVE.load(Ordering::Acquire),
                        GAME_IN_FRONT.load(Ordering::Acquire),
                    ) {
                        continue;
                    }
                    let ui = ui.clone();
                    let shared = shared.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        with_app_state(&shared, |state| apply_pad(&ui, state, action));
                    });
                }
            }
            gilrs.inc();
            std::thread::sleep(Duration::from_millis(16));
        }
    });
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
        _ if pin.get_busy() => {}
        PadAction::Left => pin.invoke_move(-1, 0),
        PadAction::Right => pin.invoke_move(1, 0),
        PadAction::Up => pin.invoke_move(0, -1),
        PadAction::Down => pin.invoke_move(0, 1),
        PadAction::Confirm => pin.invoke_press(),
        _ => {}
    }
}

fn apply_mode_pad(ui: &MainWindow, state: &AppState, action: PadAction) {
    match action {
        PadAction::Fullscreen => toggle_fullscreen(ui, state),
        PadAction::Back => match ui.get_mode() {
            AppMode::Launching => ui.global::<LaunchBridge>().invoke_cancel_launch(),
            AppMode::Shelf => {
                if ui.get_confirm_stop() {
                    ui.invoke_cancel_confirm_stop();
                }
            }
            _ => ui.invoke_close_panel(),
        },
        PadAction::Left if ui.get_mode() == AppMode::Shelf => {
            ui.invoke_select(ui.get_selected() - 1)
        }
        PadAction::Right if ui.get_mode() == AppMode::Shelf => {
            ui.invoke_select(ui.get_selected() + 1)
        }
        PadAction::Left | PadAction::Right | PadAction::Up | PadAction::Down => {}
        PadAction::Confirm => match ui.get_mode() {
            AppMode::Options => ui.global::<SheetBridge>().invoke_save_options(),
            AppMode::Add => ui.global::<SheetBridge>().invoke_confirm_add(),
            AppMode::Shots => ui.invoke_close_panel(),
            AppMode::Settings => ui.global::<SettingsBridge>().invoke_save_settings(),
            AppMode::Visuals => ui.global::<ArtBridge>().invoke_save(),
            AppMode::Launching => {}
            AppMode::Shelf => ui.invoke_activate_shelf(),
        },
        PadAction::Options => {
            if ui.get_mode() == AppMode::Shelf {
                ui.invoke_request_options();
            }
        }
        PadAction::Favorite => toggle_favorite(ui, state),
        PadAction::FilterPrev => shift_filter(ui, state, -1),
        PadAction::FilterNext => shift_filter(ui, state, 1),
    }
}

pub(crate) fn apply_pad(ui: &slint::Weak<MainWindow>, state: &AppState, action: PadAction) {
    let Some(ui) = ui.upgrade() else {
        return;
    };
    let ob = ui.global::<OnboardingBridge>();
    if !ui.get_window_focused() && ui.get_mode() != AppMode::Settings {
        // The shortcut scope lost focus to the search field. One press gives
        // the keyboard back. The action waits for the next press.
        if ob.get_open() && ob.get_search_focused() {
            ui.set_onboarding_restore_keys(true);
        }
        return;
    }
    let settings = ui.global::<SettingsBridge>();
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
