use super::*;
use crate::{
    archive_panel,
    gamepad::{apply_pad, PadAction},
    ArchivePhase,
};
use arcana::{import, paths};
use slint::platform::{EventLoopProxy, Platform};
use std::{fs, os::unix::fs::PermissionsExt, sync::mpsc};

type Event = Box<dyn FnOnce() + Send>;
#[derive(Clone)]
struct ArchivePlatform(mpsc::Sender<Event>);

impl Platform for ArchivePlatform {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        TestPlatform.create_window_adapter()
    }
    fn duration_since_start(&self) -> Duration {
        TestPlatform.duration_since_start()
    }
    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(self.clone()))
    }
}
impl EventLoopProxy for ArchivePlatform {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        Ok(())
    }
    fn invoke_from_event_loop(&self, event: Event) -> Result<(), slint::EventLoopError> {
        self.0
            .send(event)
            .map_err(|_| slint::EventLoopError::EventLoopTerminated)
    }
}

pub(super) fn event_queue() -> mpsc::Receiver<Event> {
    let (sender, events) = mpsc::channel();
    slint::platform::set_platform(Box::new(ArchivePlatform(sender))).unwrap();
    events
}

#[test]
fn slow_backup_and_confirmed_restore_keep_settings_responsive() {
    if !crate::test_home::isolated() {
        return;
    }
    let events = event_queue();
    let (ui, state) = persistence::fixture();
    crate::settings::attach(&ui, &state);
    crate::art_panel::attach(&ui, &state);
    archive_panel::attach(&ui, &state);
    let window = ui.window();
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.invoke_request_settings();
    let sb = ui.global::<SettingsBridge>();
    sb.set_tab(2);
    let home = paths::home_dir();
    // Keep restore offline, with a concurrent addition after the frozen snapshot.
    import::save_library(&paths::library_path(), &arcana::model::Library::empty()).unwrap();
    let dest = home.join("backup.tgz");
    let tar = home.join("tar");
    fs::write(
        &tar,
        r#"#!/bin/sh
if [ "$1" = "-czf" ]; then
    touch "$HOME/compressing"
    for i in $(seq 1 200); do
        [ -f "$HOME/resume" ] && exec /usr/bin/tar "$@"
        sleep 0.02
    done
    exit 1
fi
exec /usr/bin/tar "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&tar, fs::Permissions::from_mode(0o700)).unwrap();
    let finish = || {
        let start = Instant::now();
        while archive_panel::busy(&ui) {
            assert!(start.elapsed() < Duration::from_secs(8));
            events.recv_timeout(Duration::from_secs(6)).unwrap()();
        }
    };
    let frame = || {
        advance_ms(16);
        advance_ms(800);
        window.take_snapshot().unwrap()
    };
    frame();
    archive_panel::backup(&ui, &state, dest.clone());
    for _ in 0..200 {
        if home.join("compressing").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(home.join("compressing").exists());
    assert_eq!(sb.get_archive_phase(), ArchivePhase::Backup);
    let second = home.join("second.tgz");
    archive_panel::backup(&ui, &state, second.clone());
    sb.invoke_save_settings();
    ui.invoke_close_panel();
    assert_eq!(ui.get_mode(), AppMode::Settings);
    assert!(!paths::settings_path().exists());
    let first = frame();
    advance_ms(120);
    assert!(first.as_bytes() != window.take_snapshot().unwrap().as_bytes());
    let mut external = import::load_library(&paths::library_path()).unwrap();
    external
        .games
        .push(row_game("blue", "Changed during compression", false, ""));
    let deferred = home.join("deferred");
    let file = deferred.clone();
    archive_panel::dispatch_write(ui.as_weak(), state.shared.clone(), move |_| {
        fs::write(file, []).unwrap()
    });
    events.recv_timeout(Duration::from_secs(2)).unwrap()();
    assert!(!deferred.exists());
    import::save_library(&paths::library_path(), &external).unwrap();
    fs::write(home.join("resume"), []).unwrap();
    finish();
    assert_eq!(ui.get_notice(), NoticeKind::BackupDone);
    assert!(dest.exists() && !second.exists());
    assert!(deferred.exists());
    let ask = || archive_panel::ask_restore(&ui, &state, dest.clone());
    ask();
    frame();
    assert_eq!(sb.get_archive_phase(), ArchivePhase::Confirm);
    let text: SharedString = slint::platform::Key::Return.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
    assert_eq!(sb.get_archive_phase(), ArchivePhase::Idle);
    assert!(state.ui().restore_archive.is_none());
    frame();
    assert!(ui.get_window_focused());
    ask();
    frame();
    let escape: SharedString = slint::platform::Key::Escape.into();
    window.dispatch_event(WindowEvent::KeyPressed {
        text: escape.clone(),
    });
    window.dispatch_event(WindowEvent::KeyReleased { text: escape });
    assert_eq!(sb.get_archive_phase(), ArchivePhase::Idle);
    assert_eq!(ui.get_mode(), AppMode::Settings);
    let session = arcana::backup::active_session().unwrap();
    ask();
    sb.invoke_confirm_restore();
    finish();
    assert_eq!(ui.get_notice(), NoticeKind::Restore);
    assert_eq!(
        import::load_library(&paths::library_path()).unwrap().games[0].title,
        "Changed during compression"
    );
    drop(session);
    ask();
    apply_pad(&ui.as_weak(), &state, PadAction::Right);
    apply_pad(&ui.as_weak(), &state, PadAction::Confirm);
    assert_eq!(sb.get_archive_phase(), ArchivePhase::Restore);
    sb.invoke_confirm_restore();
    finish();
    assert_eq!(ui.get_notice(), NoticeKind::RestoreDone);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    assert!(state.shared().library.games.is_empty());
    assert!(import::load_library(&paths::library_path())
        .unwrap()
        .games
        .is_empty());
}
