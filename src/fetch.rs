use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use arcana::runtime::{self, FetchEvent, PrepareStop};

use slint::ComponentHandle;

use crate::app_state::set_notice;
use crate::{AppMode, LaunchBridge, MainWindow, NoticeKind, TransferPhase};

pub(crate) fn fetch_fail_notice(fail: FetchFail) -> Option<NoticeKind> {
    match fail {
        FetchFail::Proton => Some(NoticeKind::Proton),
        FetchFail::Umu => Some(NoticeKind::Umu),
        FetchFail::Cancelled => None,
    }
}

pub(crate) fn show_fetch_fail(window: &MainWindow, fail: FetchFail) {
    if let Some(kind) = fetch_fail_notice(fail) {
        set_notice(window, kind, None);
    }
}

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
    pub previous_mode: AppMode,
}

struct Slot {
    gen: u64,
    cancel: Arc<AtomicBool>,
    previous_mode: AppMode,
}

static GEN: AtomicU64 = AtomicU64::new(0);

fn slot() -> &'static Mutex<Option<Slot>> {
    static SLOT: std::sync::OnceLock<Mutex<Option<Slot>>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

pub(crate) fn cancel_fetch() -> Option<AppMode> {
    let guard = slot().lock().expect("fetch");
    let slot = guard.as_ref()?;
    slot.cancel.store(true, Ordering::Relaxed);
    Some(slot.previous_mode)
}

fn fetch_live(gen: u64) -> bool {
    let guard = slot().lock().expect("fetch");
    matches!(
        guard.as_ref(),
        Some(slot) if slot.gen == gen && !slot.cancel.load(Ordering::Relaxed)
    )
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
        None,
        proton_name,
        runtime::Prepare {
            refresh,
            runtimes: true,
            proton: true,
        },
        done,
    );
}

pub(crate) fn start_game(
    ui: slint::Weak<MainWindow>,
    id: String,
    title: String,
    proton: Option<String>,
    refresh: bool,
    done: impl FnOnce(FetchOutcome) + Send + 'static,
) {
    let needs_proton = proton.is_some();
    begin(
        ui,
        title,
        Some(id),
        proton.unwrap_or_default(),
        runtime::Prepare {
            refresh,
            runtimes: needs_proton,
            proton: needs_proton,
        },
        done,
    );
}

fn begin(
    ui: slint::Weak<MainWindow>,
    title: String,
    game_id: Option<String>,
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
    let launching_game = game_id.is_some();
    if let Some(id) = game_id {
        crate::play::show_game_launch(&window, &id, &title);
    }
    std::thread::spawn(move || {
        let ui_progress = ui.clone();
        let mut pending_title = (!launching_game).then_some(title);
        let result = runtime::prepare(&proton_name, options, &cancel, |event| {
            if !fetch_live(gen) {
                return;
            }
            let ui_progress = ui_progress.clone();
            let title = pending_title.take();
            let _ = slint::invoke_from_event_loop(move || {
                if !fetch_live(gen) {
                    return;
                }
                let Some(window) = ui_progress.upgrade() else {
                    return;
                };
                if let Some(title) = title {
                    let launch = window.global::<LaunchBridge>();
                    launch.set_launching_title(title.into());
                    launch.set_launch_install(false);
                    launch.set_launch_note(slint::SharedString::new());
                    window.set_mode(AppMode::Launching);
                }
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
            // Cancel can arrive after preparation finished but before this UI callback.
            if launching_game && cancel.load(Ordering::Relaxed) {
                return;
            }
            if let Some(window) = ui.upgrade() {
                window.global::<LaunchBridge>().set_launch_fetch(false);
            }
            done(outcome);
        });
    });
}

pub(crate) fn paint_transfer(window: &MainWindow, event: &FetchEvent) {
    let view = TransferView::from_fetch_event(event);
    let launch = window.global::<LaunchBridge>();
    launch.set_launch_fetch(true);
    launch.set_launch_phase(view.phase);
    launch.set_launch_known(view.known);
    launch.set_launch_progress(view.progress);
    launch.set_launch_amount(view.amount.into());
}

pub(crate) struct TransferView {
    pub phase: TransferPhase,
    pub known: bool,
    pub progress: f32,
    pub amount: String,
}

impl TransferView {
    pub(crate) fn from_fetch_event(event: &FetchEvent) -> Self {
        match event {
            FetchEvent::Extract { label } => Self {
                phase: TransferPhase::Extract,
                known: true,
                progress: 1.0,
                amount: label.clone(),
            },
            FetchEvent::Download {
                label,
                received,
                total,
            } => Self::download(Some(label.as_str()), *received, *total),
        }
    }

    pub(crate) fn from_install_event(event: arcana::proton_manager::InstallEvent) -> Self {
        match event {
            arcana::proton_manager::InstallEvent::Extract => Self {
                phase: TransferPhase::Extract,
                known: true,
                progress: 1.0,
                amount: String::new(),
            },
            arcana::proton_manager::InstallEvent::Download { received, total } => {
                Self::download(None, received, total)
            }
        }
    }

    fn download(label: Option<&str>, received: u64, total: Option<u64>) -> Self {
        let prefix = |value: String| match label {
            Some(label) => format!("{label} {value}"),
            None => value,
        };
        if let Some(total) = total.filter(|total| *total > 0) {
            let fraction = (received as f32 / total as f32).clamp(0.0, 1.0);
            Self {
                phase: TransferPhase::Download,
                known: true,
                progress: fraction,
                amount: prefix(format!("{}%", (fraction * 100.0) as u32)),
            }
        } else {
            Self {
                phase: TransferPhase::Download,
                known: false,
                progress: 0.0,
                amount: prefix(arcana::model::format_bytes(received)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{fetch_fail_notice, FetchFail};
    use crate::NoticeKind;

    #[test]
    fn cancel_is_silent_and_a_missing_tool_is_an_error() {
        assert_eq!(fetch_fail_notice(FetchFail::Cancelled), None);
        assert_eq!(
            fetch_fail_notice(FetchFail::Proton),
            Some(NoticeKind::Proton)
        );
        assert_eq!(fetch_fail_notice(FetchFail::Umu), Some(NoticeKind::Umu));
    }
}
