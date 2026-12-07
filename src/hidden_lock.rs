use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use slint::ComponentHandle;

use arcana::hidden_pin;
use arcana::import;

use crate::app_state::*;
use crate::shelf;
use crate::MainWindow;

const FAIL_SHAKE: Duration = Duration::from_millis(480);
const FAIL_PAUSE: Duration = Duration::from_millis(480);

static FAIL_GEN: AtomicU64 = AtomicU64::new(0);

fn bump_fail_gen() -> u64 {
    FAIL_GEN.fetch_add(1, Ordering::Relaxed) + 1
}

fn clear_fail_feedback(ui: &MainWindow) {
    bump_fail_gen();
    ui.set_hidden_pin_shake(false);
    ui.set_hidden_pin_busy(false);
    ui.set_hidden_pin_wrong(false);
    ui.set_hidden_pin_mismatch(false);
}

fn start_fail_pause(ui: &MainWindow, mismatch: bool) {
    let gen = bump_fail_gen();
    ui.set_hidden_pin_shake(true);
    ui.set_hidden_pin_busy(true);
    ui.set_hidden_pin_wrong(true);
    ui.set_hidden_pin_mismatch(mismatch);
    let shake_ui = ui.as_weak();
    slint::Timer::single_shot(FAIL_SHAKE, move || {
        if let Some(window) = shake_ui.upgrade() {
            if window.get_hidden_pin_open() && FAIL_GEN.load(Ordering::Relaxed) == gen {
                window.set_hidden_pin_shake(false);
            }
        }
    });
    let busy_ui = ui.as_weak();
    slint::Timer::single_shot(FAIL_PAUSE, move || {
        if let Some(window) = busy_ui.upgrade() {
            if window.get_hidden_pin_open() && FAIL_GEN.load(Ordering::Relaxed) == gen {
                window.set_hidden_pin_busy(false);
            }
        }
    });
}

fn prompt_kind(pending: &HiddenPinPending) -> i32 {
    match pending {
        HiddenPinPending::SettingsChange | HiddenPinPending::SettingsClear { .. } => 1,
        HiddenPinPending::SettingsSetup { first, .. } if first.is_empty() => 2,
        HiddenPinPending::SettingsSetup { .. } => 3,
        _ => 0,
    }
}

fn tries_apply(pending: &HiddenPinPending) -> bool {
    matches!(
        pending,
        HiddenPinPending::EnterFilter(_)
            | HiddenPinPending::SettingsClear { .. }
            | HiddenPinPending::SettingsChange
    )
}

fn reset_overlay(ui: &MainWindow) {
    ui.set_hidden_pin_open(false);
    ui.set_hidden_pin_digits(slint::SharedString::new());
    ui.set_hidden_pin_pad(9);
    ui.set_hidden_pin_wait_min(0);
    ui.set_hidden_pin_prompt(0);
    clear_fail_feedback(ui);
}

pub(crate) fn open_modal(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let pending = state.lock().expect("library").hidden_pin_pending.clone();
    ui.set_hidden_pin_digits(slint::SharedString::new());
    ui.set_hidden_pin_pad(9);
    ui.set_hidden_pin_open(true);
    ui.set_hidden_pin_restore_keys(true);
    ui.set_hidden_pin_prompt(prompt_kind(&pending));
    clear_fail_feedback(ui);
    if tries_apply(&pending) {
        sync_wait(ui, state);
    } else {
        ui.set_hidden_pin_wait_min(0);
    }
}

fn persist_tries(state: &Arc<Mutex<AppState>>) {
    let mut app = state.lock().expect("library");
    let (fails, window) = app.hidden_pin_tries.saved();
    app.settings.hidden_pin_fails = fails;
    app.settings.hidden_pin_window = window;
    let path = app.settings_path.clone();
    let settings = app.settings.clone();
    drop(app);
    let _ = import::save_settings(&path, &settings);
}

fn sync_wait(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let wait = state
        .lock()
        .expect("library")
        .hidden_pin_tries
        .wait_minutes(SystemTime::now());
    ui.set_hidden_pin_wait_min(wait);
}

pub(crate) fn close_modal(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let pending = {
        let mut app = state.lock().expect("library");
        std::mem::take(&mut app.hidden_pin_pending)
    };
    match pending {
        HiddenPinPending::SettingsSetup {
            replacing: false, ..
        } => {
            ui.set_set_hidden_lock(false);
        }
        HiddenPinPending::SettingsClear { leave: false } => {
            ui.set_set_hidden_lock(true);
        }
        _ => {}
    }
    reset_overlay(ui);
}

fn append_digit(ui: &MainWindow, state: &Arc<Mutex<AppState>>, digit: &str) {
    if !ui.get_hidden_pin_open() || ui.get_hidden_pin_busy() {
        return;
    }
    let pending = state.lock().expect("library").hidden_pin_pending.clone();
    if tries_apply(&pending)
        && state
            .lock()
            .expect("library")
            .hidden_pin_tries
            .blocked(SystemTime::now())
    {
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
    ui.set_hidden_pin_wrong(false);
    ui.set_hidden_pin_mismatch(false);
    let mut digits = ui.get_hidden_pin_digits().to_string();
    if digits.len() >= 4 {
        return;
    }
    digits.push_str(digit);
    ui.set_hidden_pin_digits(digits.clone().into());
    if digits.len() == 4 {
        submit(ui, state, &digits);
    }
}

fn backspace(ui: &MainWindow) {
    if !ui.get_hidden_pin_open() || ui.get_hidden_pin_busy() {
        return;
    }
    let mut digits = ui.get_hidden_pin_digits().to_string();
    digits.pop();
    ui.set_hidden_pin_digits(digits.into());
}

fn submit(ui: &MainWindow, state: &Arc<Mutex<AppState>>, pin: &str) {
    let (hash, pending) = {
        let app = state.lock().expect("library");
        (
            app.settings.hidden_pin.clone(),
            app.hidden_pin_pending.clone(),
        )
    };
    if let HiddenPinPending::SettingsSetup { first, replacing } = pending {
        submit_setup(ui, state, pin, first, replacing);
        return;
    }
    if !hidden_pin::verify_pin(pin, &hash) {
        state
            .lock()
            .expect("library")
            .hidden_pin_tries
            .note_fail(SystemTime::now());
        persist_tries(state);
        ui.set_hidden_pin_digits(slint::SharedString::new());
        sync_wait(ui, state);
        start_fail_pause(ui, false);
        return;
    }
    match pending {
        HiddenPinPending::EnterFilter(index) => {
            {
                let mut app = state.lock().expect("library");
                app.hidden_unlocked = true;
                app.hidden_unlocked_at = Some(Instant::now());
                app.hidden_pin_pending = HiddenPinPending::None;
                app.hidden_pin_tries.clear();
            }
            persist_tries(state);
            reset_overlay(ui);
            shelf::apply_filter(ui, state, index);
        }
        HiddenPinPending::SettingsClear { leave } => {
            {
                let mut app = state.lock().expect("library");
                app.hidden_pin_pending = HiddenPinPending::None;
                app.hidden_pin_tries.clear();
            }
            reset_overlay(ui);
            crate::settings::finish_hidden_pin_save(ui, state, None, leave);
        }
        HiddenPinPending::SettingsChange => {
            {
                let mut app = state.lock().expect("library");
                app.hidden_pin_pending = HiddenPinPending::SettingsSetup {
                    first: String::new(),
                    replacing: true,
                };
                app.hidden_pin_tries.clear();
            }
            persist_tries(state);
            ui.set_hidden_pin_digits(slint::SharedString::new());
            ui.set_hidden_pin_prompt(2);
            ui.set_hidden_pin_wait_min(0);
            clear_fail_feedback(ui);
        }
        HiddenPinPending::None | HiddenPinPending::SettingsSetup { .. } => {
            close_modal(ui, state);
        }
    }
}

fn submit_setup(
    ui: &MainWindow,
    state: &Arc<Mutex<AppState>>,
    pin: &str,
    first: String,
    replacing: bool,
) {
    if first.is_empty() {
        state.lock().expect("library").hidden_pin_pending = HiddenPinPending::SettingsSetup {
            first: pin.to_string(),
            replacing,
        };
        ui.set_hidden_pin_digits(slint::SharedString::new());
        ui.set_hidden_pin_prompt(3);
        ui.set_hidden_pin_wrong(false);
        ui.set_hidden_pin_mismatch(false);
        return;
    }
    if first != pin {
        ui.set_hidden_pin_digits(slint::SharedString::new());
        start_fail_pause(ui, true);
        return;
    }
    {
        let mut app = state.lock().expect("library");
        app.hidden_pin_pending = HiddenPinPending::None;
        app.hidden_pin_tries.clear();
    }
    reset_overlay(ui);
    crate::settings::finish_hidden_pin_save(ui, state, Some(pin.to_string()), false);
}

pub(crate) fn on_session_locked(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let should = {
        let app = state.lock().expect("library");
        !app.settings.hidden_pin.is_empty()
            && app.settings.hidden_relock == arcana::model::HiddenRelock::SessionLock
    };
    if !should {
        return;
    }
    if ui.get_hidden_pin_open() {
        let pending = state.lock().expect("library").hidden_pin_pending.clone();
        if matches!(pending, HiddenPinPending::EnterFilter(_)) {
            close_modal(ui, state);
        }
    }
    shelf::relock_hidden(ui, state);
}

pub(crate) fn tick_relock(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let due = {
        let app = state.lock().expect("library");
        app.hidden_unlocked
            && hidden_pin::relock_due(
                app.settings.hidden_relock,
                app.hidden_unlocked_at,
                Instant::now(),
            )
    };
    if due {
        shelf::relock_hidden(ui, state);
    }
    if ui.get_hidden_pin_open() {
        sync_wait(ui, state);
    }
}

pub(crate) fn attach(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_hidden_pin_digit(move |digit| {
        if let Some(ui) = ui_weak.upgrade() {
            append_digit(&ui, &ui_state, &digit);
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_hidden_pin_backspace(move || {
        if let Some(ui) = ui_weak.upgrade() {
            backspace(&ui);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_hidden_pin_cancel(move || {
        if let Some(ui) = ui_weak.upgrade() {
            close_modal(&ui, &ui_state);
        }
    });
}
