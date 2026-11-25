#[cfg(target_os = "linux")]
use ksni::blocking::TrayMethods;
use std::sync::{Arc, Mutex};

use slint::ComponentHandle;

use crate::app_state::AppState;
use crate::MainWindow;

pub(crate) fn apply(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let tray = state.lock().expect("library").settings.system_tray;
    let ui_weak = ui.as_weak();
    let state_close = state.clone();
    ui.window().on_close_requested(move || {
        let keep = state_close
            .lock()
            .map(|app| app.settings.system_tray)
            .unwrap_or(false);
        if keep {
            if let Some(ui) = ui_weak.upgrade() {
                let _ = ui.window().hide();
            }
            slint::CloseRequestResponse::KeepWindowShown
        } else {
            slint::CloseRequestResponse::HideWindow
        }
    });
    #[cfg(target_os = "linux")]
    sync_icon(ui, tray);
}

#[cfg(target_os = "linux")]
fn sync_icon(ui: &MainWindow, enabled: bool) {
    use std::sync::Mutex as StdMutex;
    static HANDLE: StdMutex<Option<ksni::blocking::Handle<ArcanaTray>>> = StdMutex::new(None);
    let mut slot = HANDLE.lock().expect("tray");
    if !enabled {
        if let Some(handle) = slot.take() {
            handle.shutdown();
        }
        return;
    }
    if slot.is_some() {
        return;
    }
    if let Ok(service) = (ArcanaTray { ui: ui.as_weak() }).spawn() {
        *slot = Some(service);
    }
}

#[cfg(target_os = "linux")]
struct ArcanaTray {
    ui: slint::Weak<MainWindow>,
}

#[cfg(target_os = "linux")]
impl ksni::Tray for ArcanaTray {
    fn id(&self) -> String {
        "arcana".into()
    }

    fn title(&self) -> String {
        "Arcana".into()
    }

    fn icon_name(&self) -> String {
        "arcana".into()
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            ksni::menu::StandardItem {
                label: "Show".into(),
                activate: Box::new(|tray: &mut Self| {
                    let ui = tray.ui.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui.upgrade() {
                            let _ = ui.window().show();
                        }
                    });
                }),
                ..Default::default()
            }
            .into(),
            ksni::menu::StandardItem {
                label: "Quit".into(),
                activate: Box::new(|_tray: &mut Self| {
                    let _ = slint::invoke_from_event_loop(|| {
                        let _ = slint::quit_event_loop();
                    });
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}
