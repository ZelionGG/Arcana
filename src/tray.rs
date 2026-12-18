#[cfg(target_os = "linux")]
use ksni::blocking::TrayMethods;
use std::sync::{Arc, Mutex};

use slint::ComponentHandle;

use crate::app_state::{with_app_state, AppState, SharedState};
use crate::MainWindow;

pub(crate) fn apply(ui: &MainWindow, state: &AppState) {
    let tray = state.shared().settings.system_tray;
    let ui_weak = ui.as_weak();
    let shared_close = state.shared.clone();
    ui.window().on_close_requested(move || {
        if ui_weak
            .upgrade()
            .is_some_and(|ui| crate::archive_panel::busy(&ui))
        {
            return slint::CloseRequestResponse::KeepWindowShown;
        }
        let keep = shared_close
            .lock()
            .map(|app| app.settings.system_tray)
            .unwrap_or(false);
        if keep {
            if let Some(ui) = ui_weak.upgrade() {
                crate::gamepad::set_window_active(false);
                let _ = ui.window().hide();
            }
            slint::CloseRequestResponse::KeepWindowShown
        } else {
            let _ = slint::quit_event_loop();
            slint::CloseRequestResponse::HideWindow
        }
    });
    #[cfg(target_os = "linux")]
    sync_icon(ui, &state.shared, tray);
}

#[cfg(target_os = "linux")]
static HANDLE: Mutex<Option<ksni::blocking::Handle<ArcanaTray>>> = Mutex::new(None);

pub(crate) fn refresh_language() {
    #[cfg(target_os = "linux")]
    if let Some(handle) = HANDLE.lock().expect("tray").as_ref() {
        // The menu reads the current language from SharedState.
        handle.update(|_| ());
    }
}

#[cfg(target_os = "linux")]
fn sync_icon(ui: &MainWindow, shared: &Arc<Mutex<SharedState>>, enabled: bool) {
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
    if let Ok(service) = (ArcanaTray {
        ui: ui.as_weak(),
        shared: shared.clone(),
    })
    .spawn()
    {
        *slot = Some(service);
    }
}

#[cfg(target_os = "linux")]
struct ArcanaTray {
    ui: slint::Weak<MainWindow>,
    shared: Arc<Mutex<SharedState>>,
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
        // Hosts use the theme icon whenever a name is set, and ignore the pixmap.
        String::new()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![tray_icon()]
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let lang = self.shared.lock().map(|app| app.lang).unwrap_or("en");
        vec![
            ksni::menu::StandardItem {
                label: arcana::i18n::label(lang, "Show", "Afficher").into(),
                activate: Box::new(|tray: &mut Self| {
                    let ui = tray.ui.clone();
                    let shared = tray.shared.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui.upgrade() {
                            with_app_state(&shared, |state| {
                                crate::play::reveal_window(&ui, state);
                            });
                        }
                    });
                }),
                ..Default::default()
            }
            .into(),
            ksni::menu::StandardItem {
                label: arcana::i18n::label(lang, "Quit", "Quitter").into(),
                activate: Box::new(|tray: &mut Self| {
                    let weak = tray.ui.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if !weak
                            .upgrade()
                            .is_some_and(|ui| crate::archive_panel::busy(&ui))
                        {
                            let _ = slint::quit_event_loop();
                        }
                    });
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

#[cfg(target_os = "linux")]
fn tray_icon() -> ksni::Icon {
    use std::sync::OnceLock;
    static ICON: OnceLock<ksni::Icon> = OnceLock::new();
    ICON.get_or_init(decode_tray_icon).clone()
}

#[cfg(target_os = "linux")]
fn decode_tray_icon() -> ksni::Icon {
    let image = image::load_from_memory(include_bytes!("../assets/arcana.png"))
        .expect("arcana icon")
        .to_rgba8();
    let (x, y, width, height) = opaque_bounds(&image);
    let cropped = image::imageops::crop_imm(&image, x, y, width, height).to_image();
    let (width, height) = cropped.dimensions();
    let mut data = cropped.into_raw();
    let (pixels, _) = data.as_chunks_mut::<4>();
    for pixel in pixels {
        pixel.rotate_right(1);
    }
    ksni::Icon {
        width: width as i32,
        height: height as i32,
        data,
    }
}

#[cfg(target_os = "linux")]
fn opaque_bounds(image: &image::RgbaImage) -> (u32, u32, u32, u32) {
    let mut bounds: Option<(u32, u32, u32, u32)> = None;
    for (x, y, pixel) in image.enumerate_pixels() {
        if pixel.0[3] == 0 {
            continue;
        }
        bounds = Some(match bounds {
            Some((min_x, min_y, max_x, max_y)) => {
                (min_x.min(x), min_y.min(y), max_x.max(x), max_y.max(y))
            }
            None => (x, y, x, y),
        });
    }
    let (min_x, min_y, max_x, max_y) = bounds.expect("arcana icon");
    (min_x, min_y, max_x - min_x + 1, max_y - min_y + 1)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::decode_tray_icon;

    #[test]
    fn tray_icon_drops_transparent_margin() {
        let icon = decode_tray_icon();
        assert_eq!((icon.width, icon.height), (216, 216));
        assert_eq!(icon.data.len(), 216 * 216 * 4);
        let opaque = |x: usize, y: usize| icon.data[(y * 216 + x) * 4] > 0;
        assert!((0..216).any(|x| opaque(x, 0)));
        assert!((0..216).any(|x| opaque(x, 215)));
        assert!((0..216).any(|y| opaque(0, y)));
        assert!((0..216).any(|y| opaque(215, y)));
    }
}
