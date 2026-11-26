use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use arcana::runtime::{self, FetchEvent, PrepareStop};

use crate::app_state::MODE_LAUNCHING;
use crate::MainWindow;

pub(crate) struct FetchReady {
    pub proton: PathBuf,
    pub umu: PathBuf,
}

pub(crate) enum FetchFail {
    Proton,
    Umu,
    Cancelled,
}

pub(crate) struct FetchOutcome {
    pub result: Result<FetchReady, FetchFail>,
    pub previous_mode: i32,
}

struct Slot {
    gen: u64,
    cancel: Arc<AtomicBool>,
    previous_mode: i32,
}

static GEN: AtomicU64 = AtomicU64::new(0);

fn slot() -> &'static Mutex<Option<Slot>> {
    static SLOT: std::sync::OnceLock<Mutex<Option<Slot>>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

pub(crate) fn cancel_fetch() -> Option<i32> {
    let guard = slot().lock().expect("fetch");
    let slot = guard.as_ref()?;
    slot.cancel.store(true, Ordering::Relaxed);
    Some(slot.previous_mode)
}

fn fetch_live(gen: u64) -> bool {
    let guard = slot().lock().expect("fetch");
    match guard.as_ref() {
        Some(slot) if slot.gen == gen && !slot.cancel.load(Ordering::Relaxed) => true,
        _ => false,
    }
}

pub(crate) fn start(
    ui: slint::Weak<MainWindow>,
    title: String,
    proton_name: String,
    refresh: bool,
    done: impl FnOnce(FetchOutcome) + Send + 'static,
) {
    begin(
        ui,
        title,
        proton_name,
        runtime::Prepare {
            refresh,
            runtimes: true,
            proton: true,
        },
        done,
    );
}

pub(crate) fn start_linux(
    ui: slint::Weak<MainWindow>,
    title: String,
    refresh: bool,
    done: impl FnOnce(FetchOutcome) + Send + 'static,
) {
    begin(
        ui,
        title,
        String::new(),
        runtime::Prepare {
            refresh,
            runtimes: false,
            proton: false,
        },
        done,
    );
}

fn begin(
    ui: slint::Weak<MainWindow>,
    title: String,
    proton_name: String,
    options: runtime::Prepare,
    done: impl FnOnce(FetchOutcome) + Send + 'static,
) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let previous_mode = window.get_mode();
    let cancel = Arc::new(AtomicBool::new(false));
    let gen = GEN.fetch_add(1, Ordering::Relaxed) + 1;
    {
        let mut guard = slot().lock().expect("fetch");
        if guard.is_some() {
            return;
        }
        *guard = Some(Slot {
            gen,
            cancel: cancel.clone(),
            previous_mode,
        });
    }
    std::thread::spawn(move || {
        let ui_progress = ui.clone();
        let title_progress = title;
        let result = runtime::prepare(&proton_name, options, &cancel, |event| {
            if !fetch_live(gen) {
                return;
            }
            let ui_progress = ui_progress.clone();
            let title_progress = title_progress.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if !fetch_live(gen) {
                    return;
                }
                let Some(window) = ui_progress.upgrade() else {
                    return;
                };
                window.set_launching_title(title_progress.into());
                window.set_launch_install(false);
                window.set_launch_note(slint::SharedString::new());
                window.set_mode(MODE_LAUNCHING);
                paint_transfer(&window, &event);
            });
        });
        let outcome = FetchOutcome {
            result: match result {
                Ok(prepared) => Ok(FetchReady {
                    proton: prepared.proton,
                    umu: prepared.umu,
                }),
                Err(PrepareStop::ProtonMissing) => Err(FetchFail::Proton),
                Err(PrepareStop::UmuMissing) => Err(FetchFail::Umu),
                Err(PrepareStop::Cancelled) => Err(FetchFail::Cancelled),
            },
            previous_mode,
        };
        let _ = slint::invoke_from_event_loop(move || {
            {
                let mut guard = slot().lock().expect("fetch");
                if guard.as_ref().map(|slot| slot.gen) == Some(gen) {
                    *guard = None;
                }
            }
            if let Some(window) = ui.upgrade() {
                window.set_launch_fetch(false);
            }
            done(outcome);
        });
    });
}

pub(crate) fn paint_transfer(window: &MainWindow, event: &FetchEvent) {
    let view = fetch_view(event);
    window.set_launch_fetch(true);
    window.set_launch_phase(view.phase);
    window.set_launch_known(view.known);
    window.set_launch_progress(view.progress);
    window.set_launch_amount(view.amount.into());
}

struct FetchView {
    phase: i32,
    known: bool,
    progress: f32,
    amount: String,
}

fn fetch_view(event: &FetchEvent) -> FetchView {
    match event {
        FetchEvent::Extract { label } => FetchView {
            phase: 2,
            known: true,
            progress: 1.0,
            amount: label.clone(),
        },
        FetchEvent::Download {
            label,
            received,
            total,
        } => {
            let received = *received;
            if let Some(total) = (*total).filter(|total| *total > 0) {
                let fraction = (received as f32 / total as f32).clamp(0.0, 1.0);
                FetchView {
                    phase: 1,
                    known: true,
                    progress: fraction,
                    amount: format!("{label} {}%", (fraction * 100.0) as u32),
                }
            } else {
                FetchView {
                    phase: 1,
                    known: false,
                    progress: 0.0,
                    amount: format!("{label} {}", format_bytes(received)),
                }
            }
        }
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}
