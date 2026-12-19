use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use slint::ComponentHandle;

use arcana::hidden_pin;

use crate::app_state::*;
use crate::shelf;
use crate::{HiddenPinBridge, MainWindow, PinPrompt, SettingsBridge};

const FAIL_SHAKE: Duration = Duration::from_millis(480);
const FAIL_PAUSE: Duration = Duration::from_millis(480);

static FAIL_GEN: AtomicU64 = AtomicU64::new(0);
static CRYPTO_GEN: AtomicU64 = AtomicU64::new(0);

fn bump_fail_gen() -> u64 {
    FAIL_GEN.fetch_add(1, Ordering::Relaxed) + 1
}

fn bump_crypto_gen() -> u64 {
    CRYPTO_GEN.fetch_add(1, Ordering::Relaxed) + 1
}

fn clear_fail_feedback(ui: &MainWindow) {
    bump_fail_gen();
    let pin = ui.global::<HiddenPinBridge>();
    pin.set_shake(false);
    pin.set_busy(false);
    pin.set_wrong(false);
    pin.set_mismatch(false);
}

fn start_fail_pause(ui: &MainWindow, mismatch: bool) {
    let gen = bump_fail_gen();
    let pin = ui.global::<HiddenPinBridge>();
    pin.set_shake(true);
    pin.set_busy(true);
    pin.set_wrong(true);
    pin.set_mismatch(mismatch);
    let shake_ui = ui.as_weak();
    slint::Timer::single_shot(FAIL_SHAKE, move || {
        if let Some(window) = shake_ui.upgrade() {
            let pin = window.global::<HiddenPinBridge>();
            if pin.get_open() && FAIL_GEN.load(Ordering::Relaxed) == gen {
                pin.set_shake(false);
            }
        }
    });
    let busy_ui = ui.as_weak();
    slint::Timer::single_shot(FAIL_PAUSE, move || {
        if let Some(window) = busy_ui.upgrade() {
            let pin = window.global::<HiddenPinBridge>();
            if pin.get_open() && FAIL_GEN.load(Ordering::Relaxed) == gen {
                pin.set_busy(false);
            }
        }
    });
}

fn prompt_kind(pending: &HiddenPinPending) -> PinPrompt {
    match pending {
        HiddenPinPending::DisableHidden
        | HiddenPinPending::SettingsChange
        | HiddenPinPending::SettingsClear { .. } => PinPrompt::Current,
        HiddenPinPending::SettingsSetup { first, .. } if first.is_empty() => PinPrompt::Choose,
        HiddenPinPending::SettingsSetup { .. } => PinPrompt::Confirm,
        _ => PinPrompt::Enter,
    }
}

fn tries_apply(pending: &HiddenPinPending) -> bool {
    matches!(
        pending,
        HiddenPinPending::EnterFilter(_)
            | HiddenPinPending::ManageHidden
            | HiddenPinPending::DisableHidden
            | HiddenPinPending::SettingsClear { .. }
            | HiddenPinPending::SettingsChange
    )
}

fn reset_overlay(ui: &MainWindow) {
    bump_crypto_gen();
    let pin = ui.global::<HiddenPinBridge>();
    pin.set_open(false);
    pin.set_digits(slint::SharedString::new());
    pin.set_pad(9);
    pin.set_wait_min(0);
    pin.set_prompt(PinPrompt::Enter);
    clear_fail_feedback(ui);
}

pub(crate) fn open_modal(ui: &MainWindow, state: &AppState) {
    bump_crypto_gen();
    let pending = state.ui().hidden_pin_pending.clone();
    let pin = ui.global::<HiddenPinBridge>();
    pin.set_digits(slint::SharedString::new());
    pin.set_pad(9);
    pin.set_open(true);
    ui.set_hidden_pin_restore_keys(true);
    pin.set_prompt(prompt_kind(&pending));
    clear_fail_feedback(ui);
    if tries_apply(&pending) {
        sync_wait(ui, state);
    } else {
        pin.set_wait_min(0);
    }
    if matches!(pending, HiddenPinPending::EnterFilter(_)) {
        shelf::warm_hidden_detail(state);
    }
}

fn persist_tries(ui: &MainWindow, state: &AppState) {
    let (fails, window) = state.ui().hidden_pin_tries.saved();
    let (path, settings) = {
        let mut shared = state.shared();
        shared.settings.hidden_pin_fails = fails;
        shared.settings.hidden_pin_window = window;
        (shared.settings_path.clone(), shared.settings.clone())
    };
    save_settings_noticing(ui, &path, &settings);
}

fn sync_wait(ui: &MainWindow, state: &AppState) {
    let wait = state.ui().hidden_pin_tries.wait_minutes(SystemTime::now());
    ui.global::<HiddenPinBridge>().set_wait_min(wait);
}

pub(crate) fn close_modal(ui: &MainWindow, state: &AppState) {
    let pending = std::mem::take(&mut state.ui_mut().hidden_pin_pending);
    match pending {
        HiddenPinPending::SettingsSetup {
            replacing: false, ..
        } => {
            ui.global::<SettingsBridge>().set_set_hidden_lock(false);
        }
        HiddenPinPending::SettingsClear { leave: false } => {
            ui.global::<SettingsBridge>().set_set_hidden_lock(true);
        }
        _ => {}
    }
    reset_overlay(ui);
}

fn append_digit(ui: &MainWindow, state: &AppState, digit: &str) {
    let pin = ui.global::<HiddenPinBridge>();
    if !pin.get_open() || pin.get_busy() {
        return;
    }
    let pending = state.ui().hidden_pin_pending.clone();
    if tries_apply(&pending) && state.ui().hidden_pin_tries.blocked(SystemTime::now()) {
        sync_wait(ui, state);
        return;
    }
    if digit.len() != 1
        || !digit
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_digit())
    {
        return;
    }
    pin.set_wrong(false);
    pin.set_mismatch(false);
    let mut digits = pin.get_digits().to_string();
    if digits.len() >= 4 {
        return;
    }
    digits.push_str(digit);
    pin.set_digits(digits.clone().into());
    if digits.len() == 4 {
        submit(ui, state, &digits);
    }
}

fn backspace(ui: &MainWindow) {
    let pin = ui.global::<HiddenPinBridge>();
    if !pin.get_open() || pin.get_busy() {
        return;
    }
    let mut digits = pin.get_digits().to_string();
    digits.pop();
    pin.set_digits(digits.into());
}

fn submit(ui: &MainWindow, state: &AppState, pin: &str) {
    let hash = state.shared().settings.hidden_pin.clone();
    let pending = state.ui().hidden_pin_pending.clone();
    if let HiddenPinPending::SettingsSetup { first, replacing } = pending {
        submit_setup(ui, state, pin, first, replacing);
        return;
    }
    let gen = bump_crypto_gen();
    ui.global::<HiddenPinBridge>().set_busy(true);
    let pin = pin.to_string();
    let ui_weak = ui.as_weak();
    let shared_clone = state.shared.clone();
    std::thread::spawn(move || {
        let verified = hidden_pin::verify_pin(&pin, &hash);
        let _ = slint::invoke_from_event_loop(move || {
            if CRYPTO_GEN.load(Ordering::Relaxed) != gen {
                return;
            }
            let Some(window) = ui_weak.upgrade() else {
                return;
            };
            let bridge = window.global::<HiddenPinBridge>();
            if !bridge.get_open() {
                return;
            }
            bridge.set_busy(false);
            with_app_state(&shared_clone, |state| {
                finish_verify(&window, state, pending, verified);
            });
        });
    });
}

fn finish_verify(ui: &MainWindow, state: &AppState, pending: HiddenPinPending, verified: bool) {
    if !verified {
        state.ui_mut().hidden_pin_tries.note_fail(SystemTime::now());
        persist_tries(ui, state);
        ui.global::<HiddenPinBridge>()
            .set_digits(slint::SharedString::new());
        sync_wait(ui, state);
        start_fail_pause(ui, false);
        return;
    }
    match pending {
        HiddenPinPending::EnterFilter(_) | HiddenPinPending::ManageHidden => {
            {
                let mut ui_st = state.ui_mut();
                ui_st.hidden_unlocked = true;
                ui_st.hidden_unlocked_at = Some(Instant::now());
                ui_st.hidden_pin_pending = HiddenPinPending::None;
                ui_st.hidden_pin_tries.clear();
            }
            persist_tries(ui, state);
            reset_overlay(ui);
            if let HiddenPinPending::EnterFilter(index) = pending {
                shelf::apply_filter(ui, state, index);
            } else if ui.get_mode() == crate::AppMode::CategoryManager {
                ui.global::<crate::Categories>().invoke_act(
                    crate::CategoryAction::Hidden,
                    0,
                    "".into(),
                );
            }
        }
        HiddenPinPending::DisableHidden => {
            state.ui_mut().hidden_pin_pending = HiddenPinPending::None;
            state.ui_mut().hidden_pin_tries.clear();
            persist_tries(ui, state);
            reset_overlay(ui);
            if ui.get_mode() == crate::AppMode::Settings {
                crate::settings::confirm_disable_hidden(ui, state);
            }
        }
        HiddenPinPending::SettingsClear { leave } => {
            {
                let mut ui_st = state.ui_mut();
                ui_st.hidden_pin_pending = HiddenPinPending::None;
                ui_st.hidden_pin_tries.clear();
            }
            reset_overlay(ui);
            crate::settings::finish_hidden_pin_save(ui, state, None, leave);
        }
        HiddenPinPending::SettingsChange => {
            {
                let mut ui_st = state.ui_mut();
                ui_st.hidden_pin_pending = HiddenPinPending::SettingsSetup {
                    first: String::new(),
                    replacing: true,
                };
                ui_st.hidden_pin_tries.clear();
            }
            persist_tries(ui, state);
            let bridge = ui.global::<HiddenPinBridge>();
            bridge.set_digits(slint::SharedString::new());
            bridge.set_prompt(PinPrompt::Choose);
            bridge.set_wait_min(0);
            clear_fail_feedback(ui);
        }
        HiddenPinPending::None | HiddenPinPending::SettingsSetup { .. } => {
            close_modal(ui, state);
        }
    }
}

fn submit_setup(ui: &MainWindow, state: &AppState, pin: &str, first: String, replacing: bool) {
    if first.is_empty() {
        state.ui_mut().hidden_pin_pending = HiddenPinPending::SettingsSetup {
            first: pin.to_string(),
            replacing,
        };
        let bridge = ui.global::<HiddenPinBridge>();
        bridge.set_digits(slint::SharedString::new());
        bridge.set_prompt(PinPrompt::Confirm);
        bridge.set_wrong(false);
        bridge.set_mismatch(false);
        return;
    }
    if first != pin {
        ui.global::<HiddenPinBridge>()
            .set_digits(slint::SharedString::new());
        start_fail_pause(ui, true);
        return;
    }
    let gen = bump_crypto_gen();
    ui.global::<HiddenPinBridge>().set_busy(true);
    let pin = pin.to_string();
    let ui_weak = ui.as_weak();
    let shared_clone = state.shared.clone();
    std::thread::spawn(move || {
        let hashed = hidden_pin::hash_pin(&pin);
        let _ = slint::invoke_from_event_loop(move || {
            if CRYPTO_GEN.load(Ordering::Relaxed) != gen {
                return;
            }
            let Some(window) = ui_weak.upgrade() else {
                return;
            };
            let bridge = window.global::<HiddenPinBridge>();
            if !bridge.get_open() {
                return;
            }
            bridge.set_busy(false);
            with_app_state(&shared_clone, |state| {
                let Ok(hash) = hashed else {
                    close_modal(&window, state);
                    return;
                };
                {
                    let mut ui_st = state.ui_mut();
                    ui_st.hidden_pin_pending = HiddenPinPending::None;
                    ui_st.hidden_pin_tries.clear();
                }
                reset_overlay(&window);
                crate::settings::finish_hidden_pin_save(&window, state, Some(hash), false);
            });
        });
    });
}

fn relock(ui: &MainWindow, state: &AppState) {
    shelf::relock_hidden(ui, state);
    if ui.get_mode() == crate::AppMode::CategoryManager {
        ui.global::<crate::Categories>()
            .invoke_act(crate::CategoryAction::Relock, 0, "".into());
    }
}

pub(crate) fn on_session_locked(ui: &MainWindow, state: &AppState) {
    let should = {
        let app = state.shared();
        !app.settings.hidden_pin.is_empty()
            && app.settings.hidden_relock == arcana::model::HiddenRelock::SessionLock
    };
    if !should {
        return;
    }
    if ui.global::<HiddenPinBridge>().get_open() {
        let pending = state.ui().hidden_pin_pending.clone();
        if matches!(
            pending,
            HiddenPinPending::EnterFilter(_) | HiddenPinPending::ManageHidden
        ) {
            close_modal(ui, state);
        }
    }
    relock(ui, state);
}

pub(crate) fn tick_relock(ui: &MainWindow, state: &AppState) {
    let due = {
        let ui_st = state.ui();
        let relock = state.shared().settings.hidden_relock;
        ui_st.hidden_unlocked
            && hidden_pin::relock_due(relock, ui_st.hidden_unlocked_at, Instant::now())
    };
    if due {
        relock(ui, state);
    }
    if ui.global::<HiddenPinBridge>().get_open() {
        sync_wait(ui, state);
    }
}

pub(crate) fn attach(ui: &MainWindow, state: &AppState) {
    let pin = ui.global::<HiddenPinBridge>();
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    pin.on_digit(move |digit| {
        if let Some(ui) = ui_weak.upgrade() {
            append_digit(&ui, &ui_state, &digit);
        }
    });
    let ui_weak = ui.as_weak();
    pin.on_backspace(move || {
        if let Some(ui) = ui_weak.upgrade() {
            backspace(&ui);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    pin.on_cancel(move || {
        if let Some(ui) = ui_weak.upgrade() {
            close_modal(&ui, &ui_state);
        }
    });
}
