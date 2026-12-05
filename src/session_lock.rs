use std::sync::{Arc, Mutex};

use crate::app_state::AppState;
use crate::MainWindow;

pub(crate) fn spawn(ui: slint::Weak<MainWindow>, state: Arc<Mutex<AppState>>) {
    #[cfg(target_os = "linux")]
    linux::spawn(ui, state);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (ui, state);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    pub(crate) fn spawn(ui: slint::Weak<MainWindow>, state: Arc<Mutex<AppState>>) {
        let logind_ui = ui.clone();
        let logind_state = state.clone();
        std::thread::spawn(move || {
            listen_signal(
                zbus::blocking::Connection::system,
                "org.freedesktop.login1",
                "/org/freedesktop/login1/session/auto",
                "org.freedesktop.login1.Session",
                "Lock",
                false,
                logind_ui,
                logind_state,
            );
        });
        std::thread::spawn(move || {
            listen_signal(
                zbus::blocking::Connection::session,
                "org.freedesktop.ScreenSaver",
                "/org/freedesktop/ScreenSaver",
                "org.freedesktop.ScreenSaver",
                "ActiveChanged",
                true,
                ui,
                state,
            );
        });
    }

    fn listen_signal(
        connect: fn() -> zbus::Result<zbus::blocking::Connection>,
        dest: &'static str,
        path: &'static str,
        interface: &'static str,
        member: &'static str,
        screensaver: bool,
        ui: slint::Weak<MainWindow>,
        state: Arc<Mutex<AppState>>,
    ) {
        let Ok(conn) = connect() else {
            return;
        };
        let Ok(proxy) = zbus::blocking::Proxy::new(&conn, dest, path, interface) else {
            return;
        };
        let Ok(iter) = proxy.receive_signal(member) else {
            return;
        };
        for message in iter {
            if screensaver {
                let active = message.body().deserialize::<bool>().unwrap_or(false);
                if !active {
                    continue;
                }
            }
            let ui = ui.clone();
            let state = state.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui.upgrade() {
                    crate::hidden_lock::on_session_locked(&ui, &state);
                }
            });
        }
    }
}
