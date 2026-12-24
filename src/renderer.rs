use std::process::Command;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

// Skia exposes a graphics API for OpenGL and WGPU (unstable-wgpu-30),
// but not for its software fallback. Start reduced until setup confirms a GPU.
pub(crate) fn attach_motion(ui: &crate::MainWindow) {
    use slint::{ComponentHandle, RenderingState};
    ui.set_reduced_motion(true);
    let weak = ui.as_weak();
    let _ = ui.window().set_rendering_notifier(move |state, _| {
        let reduced = match state {
            RenderingState::RenderingSetup => false,
            RenderingState::RenderingTeardown => true,
            _ => return,
        };
        let _ = weak.upgrade_in_event_loop(move |window| window.set_reduced_motion(reduced));
    });
}

const LOW_VRAM_MIB: u32 = 512;

fn parse_free(output: &[u8]) -> Option<u32> {
    // Multiple readings are ambiguous on systems with several NVIDIA cards.
    std::str::from_utf8(output).ok()?.trim().parse().ok()
}

fn free_mib() -> Option<u32> {
    Command::new("timeout")
        .args([
            "-s",
            "KILL",
            "0.5s",
            "nvidia-smi",
            "--query-gpu=memory.free",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| parse_free(&output.stdout))
}

const RECOVER_MIB: u32 = 1024;

#[derive(Default)]
pub(crate) struct ArtBudget {
    monitored: bool,
    pub(crate) compact: bool,
    pending: Option<Receiver<Option<u32>>>,
    next: Option<Instant>,
}

impl ArtBudget {
    pub(crate) fn startup() -> Self {
        let mut budget = Self::default();
        if std::path::Path::new("/proc/driver/nvidia/gpus").exists() {
            budget.record(free_mib());
        }
        budget
    }

    fn record(&mut self, free: Option<u32>) {
        self.monitored = free.is_some();
        let threshold = if self.compact {
            RECOVER_MIB
        } else {
            LOW_VRAM_MIB
        };
        self.compact = free.is_some_and(|mib| mib < threshold);
        self.next = Some(Instant::now() + Duration::from_secs(if self.compact { 5 } else { 15 }));
    }

    pub(crate) fn game_started(&mut self) {
        // Discard any result sampled before launch. Recheck after the last exit.
        self.pending = None;
        self.next = None;
        self.compact = self.monitored;
    }

    // Called by the shelf clock only when there are no tracked sessions.
    pub(crate) fn tick(&mut self, browsing: bool) -> bool {
        if let Some(rx) = &self.pending {
            let free = match rx.try_recv() {
                Ok(free) => free,
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => None,
            };
            self.pending = None;
            let old = self.compact;
            self.record(free);
            return old != self.compact;
        }
        if self.monitored
            && (self.compact || browsing)
            && self.next.is_none_or(|t| Instant::now() >= t)
        {
            let (tx, rx) = mpsc::channel();
            self.pending = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(free_mib());
            });
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_pressure_has_separate_entry_and_recovery_thresholds() {
        let mut budget = ArtBudget::default();
        for (mib, compact) in [
            (512, false),
            (511, true),
            (900, true),
            (1024, false),
            (700, false),
        ] {
            budget.record(Some(mib));
            assert_eq!(budget.compact, compact);
        }
    }

    #[test]
    fn discard_prelaunch_sample_and_fall_back_to_session_tracking_if_probe_fails() {
        let mut budget = ArtBudget::default();
        budget.record(Some(2048));
        let (tx, rx) = mpsc::channel();
        tx.send(Some(4096)).unwrap();
        budget.pending = Some(rx);
        budget.game_started();
        assert!(budget.pending.is_none() && budget.compact && budget.next.is_none());
        budget.record(None);
        budget.game_started();
        assert!(!budget.compact && !budget.monitored);
    }

    #[test]
    fn only_a_single_nvidia_reading_is_usable() {
        assert_eq!(parse_free(b" 239\n"), Some(239));
        for output in ["", "N/A", "239\n4096\n", "239 MiB"] {
            assert_eq!(parse_free(output.as_bytes()), None);
        }
    }
}
