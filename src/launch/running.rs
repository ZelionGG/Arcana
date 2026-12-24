use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

#[cfg(unix)]
use super::proc_scan::steam_window_pids;
pub use super::proc_scan::{is_umu_exe_running, kill_marked_processes};
use super::proc_scan::{steam_games, steam_pid_is_live, steam_session_scan};
#[cfg(unix)]
use super::windows::visible_windows_for_pids;

pub const STEAM_SESSION_POLL: Duration = Duration::from_millis(300);
const STEAM_GAME_GONE_FOR: Duration = Duration::from_secs(2);
const STEAM_GAME_NEVER_SEEN: Duration = Duration::from_secs(600);
const STEAM_CLIENT_GONE_FOR: Duration = Duration::from_secs(15);
const STEAM_UPDATE_POLL: Duration = Duration::from_secs(1);

// A surviving reaper normally bridges a launcher handoff. Only a fresh
// removal from Steam's running list can override it, never a live game.
struct RunningList {
    file: std::fs::File,
    start: u64,
}

impl RunningList {
    fn open(root: &Path) -> Option<Self> {
        let file = std::fs::File::open(root.join("logs/gameprocess_log.txt")).ok()?;
        let start = file.metadata().ok()?.len();
        Some(Self { file, start })
    }

    fn removed(&mut self, app_id: &str) -> bool {
        let Ok(end) = self.file.seek(SeekFrom::End(0)) else {
            return false;
        };
        if end <= self.start {
            return false;
        }
        let offset = self.start.max(end.saturating_sub(65536));
        if self.file.seek(SeekFrom::Start(offset)).is_err() {
            return false;
        }
        let mut bytes = Vec::new();
        if (&mut self.file)
            .take(end - offset)
            .read_to_end(&mut bytes)
            .is_err()
        {
            return false;
        }
        let removed = format!("Remove {app_id} from running list");
        let added = format!("AppID {app_id} adding PID ");
        let text = String::from_utf8_lossy(&bytes);
        for line in text.lines().rev() {
            let Some((_, event)) = line.split_once("] ") else {
                continue;
            };
            if event == removed {
                return true;
            }
            if event.starts_with(&added) {
                return false;
            }
        }
        false
    }
}

/// A Steam session ends when the game process has been seen and then stayed
/// gone, or when that process never appeared before the launch wait elapsed.
/// The Steam client staying open does not keep the session running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteamWaitControl {
    Continue,
    Cancelled,
    Abort,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteamSessionEnd {
    Exited,
    TimedOut,
    Cancelled { seen_game: bool },
    Aborted,
}

pub fn wait_steam_session(
    app_id: &str,
    mut on_tick: impl FnMut() -> SteamWaitControl,
) -> SteamSessionEnd {
    let mut logs = Vec::new();
    let mut previous = None;
    let mut seen = false;
    let mut absent_since: Option<Instant> = None;
    let mut never_seen_waited = Duration::ZERO;
    let mut saw_client = false;
    let mut client_gone_since: Option<Instant> = None;
    let mut last_tick = Instant::now();
    let mut last_update_check: Option<Instant> = None;
    let mut updating = false;

    loop {
        std::thread::sleep(STEAM_SESSION_POLL);
        let dt = last_tick.elapsed();
        last_tick = Instant::now();

        match on_tick() {
            SteamWaitControl::Abort => return SteamSessionEnd::Aborted,
            SteamWaitControl::Cancelled => {
                if steam_game_is_running(app_id) {
                    continue;
                }
                return SteamSessionEnd::Cancelled { seen_game: seen };
            }
            SteamWaitControl::Continue => {}
        }

        let (game, launch) = steam_session_scan(app_id);
        if game && !seen {
            logs = crate::steam_library::steam_roots()
                .iter()
                .filter_map(|root| RunningList::open(root))
                .collect::<Vec<_>>();
        }
        let removed = seen && !game && launch && logs.iter_mut().any(|log| log.removed(app_id));
        let running = game || (launch && !removed);
        seen |= game;
        let sample = (game, launch, removed);
        if previous.replace(sample) != Some(sample)
            && std::env::var_os("ARCANA_TRACE_SESSION").is_some()
        {
            eprintln!("arcana {:?} steam {app_id}: game={game} launch={launch} removed={removed} seen={seen}", std::time::SystemTime::now());
        }
        if running {
            absent_since = None;
            client_gone_since = None;
            updating = false;
            last_update_check = None;
        } else if seen {
            absent_since.get_or_insert_with(Instant::now);
        } else {
            if last_update_check.is_none_or(|at| at.elapsed() >= STEAM_UPDATE_POLL) {
                updating = crate::steam_library::steam_app_is_updating(app_id);
                last_update_check = Some(Instant::now());
            }
            if steam_client_is_running() {
                saw_client = true;
                client_gone_since = None;
            } else if saw_client {
                client_gone_since.get_or_insert_with(Instant::now);
            }
            if !updating {
                never_seen_waited += dt;
            }
        }

        let absent_for = absent_since
            .map(|since| since.elapsed())
            .unwrap_or_default();
        let client_gone_for = client_gone_since
            .map(|since| since.elapsed())
            .unwrap_or_default();

        if let Some(end) = steam_session_outcome(
            seen,
            running,
            updating,
            absent_for,
            never_seen_waited,
            saw_client,
            client_gone_for,
        ) {
            return end;
        }
    }
}

pub fn steam_session_outcome(
    seen_game: bool,
    game_running: bool,
    updating: bool,
    absent_for: Duration,
    waited: Duration,
    saw_client: bool,
    client_gone_for: Duration,
) -> Option<SteamSessionEnd> {
    if game_running {
        return None;
    }
    if seen_game {
        return (absent_for >= STEAM_GAME_GONE_FOR).then_some(SteamSessionEnd::Exited);
    }
    if saw_client && client_gone_for >= STEAM_CLIENT_GONE_FOR {
        return Some(SteamSessionEnd::TimedOut);
    }
    if !updating && waited >= STEAM_GAME_NEVER_SEEN {
        return Some(SteamSessionEnd::TimedOut);
    }
    None
}

pub fn steam_session_should_finish(
    seen_game: bool,
    game_running: bool,
    absent_for: Duration,
    waited: Duration,
) -> bool {
    if game_running {
        return false;
    }
    if seen_game {
        absent_for >= STEAM_GAME_GONE_FOR
    } else {
        waited >= STEAM_GAME_NEVER_SEEN
    }
}

/// True when Steam's pid file points at a live `steam` process.
/// `~/.steam/steam.pipe` stays on disk after the client exits, so the fifo
/// cannot say whether a client is actually running.
pub fn steam_client_is_running() -> bool {
    steam_pid_is_live(&crate::paths::home_dir().join(".steam/steam.pid"))
}

pub fn steam_game_is_running(app_id: &str) -> bool {
    !steam_game_pids(app_id).is_empty()
}

/// The game process can vanish for a few seconds while Proton hands off from a
/// launcher exe to the real one. Steam's `reaper SteamLaunch AppId=<id>` stays
/// up for that whole launch and exits with the game. The Steam client does not
/// carry that command line, so a client left open does not keep the session.
pub fn steam_session_is_running(app_id: &str) -> bool {
    let (game_running, launch_alive) = steam_session_scan(app_id);
    game_running || launch_alive
}

/// `(seen_game, still_running)`.
/// The reaper keeps a session up across a handoff, but it is not the game.
/// Steam may still be preparing Proton after that reaper exits. Treating the
/// reaper as a finished game would shut the client down mid-launch.
pub fn steam_session_flags(
    seen_game: bool,
    game_running: bool,
    launch_alive: bool,
) -> (bool, bool) {
    (seen_game || game_running, game_running || launch_alive)
}

pub fn steam_session_poll(app_id: &str, seen_game: bool) -> (bool, bool) {
    let (game_running, launch_alive) = steam_session_scan(app_id);
    steam_session_flags(seen_game, game_running, launch_alive)
}

pub fn any_steam_game_running() -> bool {
    !steam_games().is_empty()
}

pub fn steam_game_pids(app_id: &str) -> Vec<i32> {
    if !app_id.bytes().all(|byte| byte.is_ascii_digit()) || app_id.is_empty() {
        return Vec::new();
    }
    steam_games()
        .into_iter()
        .filter(|(_, id)| id == app_id)
        .map(|(pid, _)| pid)
        .collect()
}

pub fn stop_steam_game(app_id: &str) {
    #[cfg(unix)]
    {
        let pids: Vec<i32> = steam_game_pids(app_id)
            .into_iter()
            .filter(|pid| *pid > 1)
            .collect();
        if pids.is_empty() {
            return;
        }
        for &pid in &pids {
            unsafe {
                let _ = libc::kill(pid, libc::SIGTERM);
            }
        }
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < deadline {
                let any_alive = pids.iter().any(|&pid| unsafe { libc::kill(pid, 0) == 0 });
                if !any_alive {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            for &pid in &pids {
                unsafe {
                    let _ = libc::kill(pid, libc::SIGKILL);
                }
            }
        });
    }
    #[cfg(not(unix))]
    {
        let _ = app_id;
    }
}

pub fn shutdown_steam(steam: &Path) {
    if let Ok(mut child) = Command::new(steam).arg("-shutdown").spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

pub fn steam_game_is_showing(app_id: &str) -> bool {
    #[cfg(unix)]
    {
        let pids = steam_window_pids(app_id);
        if pids.is_empty() {
            return false;
        }
        visible_windows_for_pids(&pids)
            .iter()
            .any(|window| window.width >= 640 && window.height >= 360 && pids.contains(&window.pid))
    }
    #[cfg(not(unix))]
    {
        let _ = app_id;
        false
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::process::CommandExt;
    use std::time::{Duration, Instant};

    use super::super::proc_scan::{
        arcana_id_token, cmdline_is_running_steam_game, cmdline_is_running_wine_game,
        cmdline_mentions_steam_launch, environ_has_marker, environ_has_wineprefix,
        environ_is_shader_job, ignores_launch_window, is_steam_bootstrap, marker_is_usable,
        steam_launch_is_alive, steam_pid_is_live,
    };
    use super::super::windows::parse_kdotool_dump;
    use super::*;

    #[test]
    fn wine_cmdline_filter_ignores_wrappers_and_daemons_but_matches_game_exe() {
        // umu-run / python / pressure-vessel passing Example.exe as argument must NOT match
        assert!(!cmdline_is_running_wine_game(
            b"/usr/bin/python3\0/usr/bin/umu-run\0/games/Example/Example.exe\0",
            "example.exe"
        ));
        assert!(!cmdline_is_running_wine_game(
            b"bwrap\0--\0/protons/GE/proton\0waitforexitandrun\0/games/Example/Example.exe\0",
            "example.exe"
        ));

        // Wine system daemons must NOT match
        assert!(!cmdline_is_running_wine_game(
            b"C:\\windows\\system32\\services.exe\0",
            "example.exe"
        ));
        assert!(!cmdline_is_running_wine_game(
            b"C:\\windows\\system32\\steam.exe\0Z:\\games\\Example\\Example.exe\0",
            "example.exe"
        ));
        assert!(!cmdline_is_running_wine_game(
            b"/protons/GE/files/bin/wine64-preloader\0C:\\windows\\system32\\wineboot.exe\0",
            "example.exe"
        ));

        // Real Wine game .exe (either direct argv[0] or via wine64-preloader, or child *-Shipping.exe) MUST match
        assert!(cmdline_is_running_wine_game(
            b"Z:\\games\\Example\\Example.exe\0-dx12\0",
            "example.exe"
        ));
        assert!(cmdline_is_running_wine_game(
            b"/protons/GE/files/bin/wine64-preloader\0Z:\\games\\Example\\Example-Win64-Shipping.exe\0",
            "example.exe"
        ));
        assert!(environ_has_wineprefix(
            b"PATH=/usr/bin\0WINEPREFIX=/home/player/Faugus/example-game\0GAMEID=umu-1\0",
            "/home/player/Faugus/example-game"
        ));
        assert!(!environ_has_wineprefix(
            b"WINEPREFIX=/home/player/Faugus/other\0",
            "/home/player/Faugus/example-game"
        ));
    }

    #[test]
    fn arcana_id_marker_matches_the_whole_environ_entry() {
        let token = arcana_id_token("example-game");
        assert!(environ_has_marker(
            b"PATH=/usr/bin\0ARCANAID=example-game\0HOME=/home/player\0",
            &token
        ));
        assert!(!environ_has_marker(b"ARCANAID=example-game-2\0", &token));
        assert!(!environ_has_marker(b"NOTARCANAID=example-game\0", &token));
        assert!(!marker_is_usable(""));
    }

    #[cfg(unix)]
    #[test]
    fn kill_marked_processes_stops_only_the_marked_sleep() {
        let marker = format!(
            "arcana-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        );
        let mut marked = KillChild::new(
            Command::new("sleep")
                .arg("30")
                .env("ARCANAID", &marker)
                .spawn()
                .expect("spawn marked sleep"),
        );
        let mut other = KillChild::new(
            Command::new("sleep")
                .arg("30")
                .env("ARCANAID", format!("{marker}-other"))
                .spawn()
                .expect("spawn other sleep"),
        );
        let marked_id = marked.id();

        let seen = wait_until(Duration::from_secs(2), || {
            spawned_process_has_marker(marked_id, &marker)
        });
        assert!(seen, "marked sleep was not visible in /proc");
        kill_marked_processes(&marker);

        let stopped = wait_until(Duration::from_secs(2), || {
            marked.try_wait().ok().flatten().is_some()
        });
        assert!(stopped, "marked sleep was not killed");
        assert!(
            other.try_wait().expect("poll other").is_none(),
            "a different ARCANAID must stay alive"
        );
    }

    #[test]
    fn steam_bootstrap_and_wrappers_are_not_the_game() {
        assert!(is_steam_bootstrap("bash"));
        assert!(is_steam_bootstrap("steam"));
        assert!(is_steam_bootstrap("steamwebhelper"));
        assert!(is_steam_bootstrap("steam-runtime-s"));
        assert!(is_steam_bootstrap("steam-launch-wr"));
        assert!(is_steam_bootstrap("reaper"));
        assert!(is_steam_bootstrap("fossilize_repla"));
        assert!(is_steam_bootstrap("pressure-vessel"));
        assert!(is_steam_bootstrap("_v2-entry-point"));
        assert!(is_steam_bootstrap("bwrap"));
        assert!(!is_steam_bootstrap("hl2_linux"));

        // Wrappers, shader pre-caching, and Wine system processes must NOT dismiss the loader.
        assert!(!cmdline_is_running_steam_game(
            b"/home/player/.local/share/Steam/steamrt64/reaper\0SteamLaunch\0AppId=12200\0"
        ));
        assert!(!cmdline_is_running_steam_game(
            b"/home/player/.local/share/Steam/ubuntu12_64/fossilize_replay\0/shadercache/12200/steam_pipeline_cache.foz\0"
        ));
        assert!(!cmdline_is_running_steam_game(
            b"/home/player/.local/share/Steam/steamapps/common/SteamLinuxRuntime_4/_v2-entry-point\0--verb=waitforexitandrun\0"
        ));
        assert!(!cmdline_is_running_steam_game(
            b"/usr/bin/python3\0/home/player/.local/share/Steam/compatibilitytools.d/Proton-GE/proton\0waitforexitandrun\0/games/Bully.exe\0"
        ));
        assert!(!cmdline_is_running_steam_game(
            b"C:\\windows\\system32\\services.exe\0"
        ));
        assert!(!cmdline_is_running_steam_game(
            b"/games/Portal 2/portal2.sh\0-game\0portal2\0"
        ));
        assert!(!cmdline_is_running_steam_game(
            b"/proton/files/bin/wine64-preloader\0C:\\windows\\system32\\iscriptevaluator.exe\0"
        ));
        assert!(cmdline_mentions_steam_launch(
            b"/steam/reaper\0SteamLaunch\0AppId=12200\0--\0",
            "12200"
        ));
        assert!(!cmdline_mentions_steam_launch(
            b"/steam/reaper\0SteamLaunch\0AppId=122001\0--\0",
            "12200"
        ));
        assert!(!cmdline_mentions_steam_launch(
            b"/steam/reaper\0SteamLaunch\0AppId=1220\0--\0",
            "12200"
        ));
        assert!(environ_is_shader_job(
            b"STEAM_COMPAT_DATA_PATH=/home/player/.local/share/Steam/steamapps/compatdata/0\0"
        ));
        assert!(environ_is_shader_job(
            b"FOSSILIZE_DUMP_PATH=/home/player/.local/share/Steam/shader_cache_temp_dir_d3d11_64/foz\0"
        ));
        assert!(!environ_is_shader_job(
            b"STEAM_COMPAT_DATA_PATH=/home/player/.local/share/Steam/steamapps/compatdata/12200\0"
        ));
        assert!(ignores_launch_window("gameoverlayui"));
        assert!(ignores_launch_window("d3ddriverquery"));
        assert!(ignores_launch_window("explorer.exe"));
        assert!(!ignores_launch_window("bully.exe"));

        let dump = "\
4242
7
Bully
panel
Window {aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee}
  Position: 0,0
  Geometry: 1920x1080
Window {bbbbbbbb-bbbb-cccc-dddd-eeeeeeeeeeee}
  Position: 0,0
  Geometry: 1920x48
";
        let windows = parse_kdotool_dump(dump);
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].pid, 4242);
        assert_eq!((windows[0].width, windows[0].height), (1920, 1080));
        assert!(windows[0].width >= 640 && windows[0].height >= 360);
        assert!(windows[1].height < 360);

        // Real Proton game .exe or native Linux game binary MUST match.
        assert!(cmdline_is_running_steam_game(
            b"Z:\\run\\media\\Games\\Bully Scholarship Edition\\Bully.exe\0"
        ));
        assert!(cmdline_is_running_steam_game(
            b"/protons/GE/files/bin/wine64-preloader\0Z:\\games\\Helldivers 2\\helldivers2.exe\0"
        ));
        assert!(cmdline_is_running_steam_game(
            b"/run/media/Games/Portal 2/portal2_linux\0-game\0portal2\0"
        ));
    }

    #[test]
    fn steam_session_ends_when_the_game_stays_gone_not_when_steam_stays_up() {
        let gone_for = Duration::from_secs(2);
        let launch_wait = Duration::from_secs(600);
        assert!(!steam_session_should_finish(
            true,
            true,
            gone_for,
            launch_wait,
        ));
        assert!(!steam_session_should_finish(
            true,
            false,
            Duration::from_millis(1900),
            Duration::from_secs(30),
        ));
        assert!(steam_session_should_finish(
            true,
            false,
            gone_for,
            Duration::from_secs(30),
        ));
        assert!(!steam_session_should_finish(
            false,
            false,
            Duration::ZERO,
            Duration::from_secs(599),
        ));
        assert!(steam_session_should_finish(
            false,
            false,
            Duration::ZERO,
            launch_wait,
        ));
        assert!(!steam_session_should_finish(
            false,
            true,
            Duration::ZERO,
            launch_wait,
        ));

        // A launch reaper that exits before any game exe is still preparation.
        let (seen, running) = steam_session_flags(false, false, true);
        assert!(!seen);
        assert!(running);
        assert!(!steam_session_should_finish(
            seen,
            running,
            gone_for,
            Duration::from_secs(15),
        ));
        let (seen, running) = steam_session_flags(false, false, false);
        assert!(!seen);
        assert!(!steam_session_should_finish(
            seen,
            running,
            Duration::ZERO,
            Duration::from_secs(15),
        ));
        // Once the exe has been seen, the reaper still bridges the handoff.
        let (seen, running) = steam_session_flags(true, false, true);
        assert!(seen);
        assert!(running);
        assert!(!steam_session_should_finish(
            seen,
            running,
            gone_for,
            Duration::from_secs(30),
        ));
    }

    #[test]
    fn steam_update_pauses_launch_timeout_and_closed_client_ends_wait() {
        let gone_for = Duration::from_secs(2);
        let launch_wait = Duration::from_secs(600);
        let client_gone = Duration::from_secs(15);

        // Active Steam update keeps the wait alive even past 600s when the client is running.
        assert_eq!(
            steam_session_outcome(
                false,
                false,
                true,
                Duration::ZERO,
                launch_wait,
                true,
                Duration::ZERO,
            ),
            None
        );

        // Once the update finishes (updating=false) and wait exceeds 600s without game, it times out.
        assert_eq!(
            steam_session_outcome(
                false,
                false,
                false,
                Duration::ZERO,
                launch_wait,
                true,
                Duration::ZERO,
            ),
            Some(SteamSessionEnd::TimedOut)
        );

        // If Steam client itself was seen and then stayed closed, end the wait without waiting 600s.
        assert_eq!(
            steam_session_outcome(
                false,
                false,
                true,
                Duration::ZERO,
                Duration::from_secs(5),
                true,
                client_gone,
            ),
            Some(SteamSessionEnd::TimedOut)
        );

        // If client was never seen (e.g. Flatpak Steam), client_gone_for does not force timeout.
        assert_eq!(
            steam_session_outcome(
                false,
                false,
                false,
                Duration::ZERO,
                Duration::from_secs(30),
                false,
                client_gone,
            ),
            None
        );

        // Game that actually ran and then exited ends as Exited.
        assert_eq!(
            steam_session_outcome(
                true,
                false,
                false,
                gone_for,
                Duration::from_secs(30),
                true,
                Duration::ZERO,
            ),
            Some(SteamSessionEnd::Exited)
        );
    }

    #[cfg(unix)]
    #[test]
    fn steam_removal_ends_the_session_even_if_a_reaper_stays_alive() {
        if !crate::test_home::isolated() {
            return;
        }
        let id = "13373";
        let dir = crate::paths::home_dir().join(".local/share/Steam/logs");
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("gameprocess_log.txt");
        fs::write(&log, "").unwrap();
        let _reaper = KillChild::new(spawn_steam_reaper(id));
        let mut game = KillChild::new(spawn_steam_launch(id));
        assert!(wait_until(
            Duration::from_secs(2),
            || steam_game_is_running(id)
        ));
        let mut ticks = 0;
        let result = wait_steam_session(id, || {
            ticks += 1;
            if ticks == 2 {
                game.reap();
                fs::write(&log, "[time] Remove 13373 from running list\n").unwrap();
            }
            if ticks > 18 {
                SteamWaitControl::Abort
            } else {
                SteamWaitControl::Continue
            }
        });
        assert_eq!(result, SteamSessionEnd::Exited);
        assert!(steam_launch_is_alive(id));
    }

    #[test]
    fn only_a_fresh_matching_steam_removal_can_end_a_handoff() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("logs")).unwrap();
        let path = dir.path().join("logs/gameprocess_log.txt");
        let mut text = String::from("[old] Remove 42 from running list\n");
        fs::write(&path, &text).unwrap();
        let mut log = RunningList::open(dir.path()).unwrap();
        assert!(!log.removed("42"));
        for (line, removed) in [
            ("Remove 420 from running list", false),
            ("Remove 42 from running list", true),
            ("AppID 420 adding PID 1", true),
            ("AppID 42 adding PID 2", false),
        ] {
            text.push_str(&format!("[time] {line}\r\n"));
            fs::write(&path, &text).unwrap();
            assert_eq!(log.removed("42"), removed);
        }
    }

    #[test]
    fn steam_install_marker_only_applies_before_the_game_command() {
        for cmd in [
            &b"reaper\0SteamLaunch\0AppId=1623730\0Install=1\0--\0proton\0run\0"[..],
            b"sh\0-c\0reaper SteamLaunch AppId=1623730 Install=1 -- proton run\0",
        ] {
            assert!(!cmdline_mentions_steam_launch(cmd, "1623730"));
        }
        assert!(cmdline_mentions_steam_launch(
            b"reaper\0SteamLaunch\0AppId=1623730\0--\0game\0Install=1\0",
            "1623730"
        ));
    }

    #[cfg(unix)]
    #[test]
    fn steam_install_helpers_do_not_end_the_session_before_shader_processing() {
        let id = "13372";
        let install = KillChild::new(spawn_steam_launch_with_args(id, &["Install=1", "--"]));
        let children = format!("/proc/{0}/task/{0}/children", install.id());
        assert!(wait_until(Duration::from_secs(2), || {
            fs::read_to_string(&children).is_ok_and(|s| !s.trim().is_empty())
        }));
        let (seen, running) = steam_session_poll(id, false);
        assert_eq!((seen, running), (false, false));
        assert!(steam_game_pids(id).is_empty());
        drop(install);
        assert_eq!(
            steam_session_outcome(
                seen,
                false,
                false,
                Duration::from_secs(18),
                Duration::from_secs(52),
                true,
                Duration::ZERO,
            ),
            None
        );
        let _game = KillChild::new(spawn_steam_launch(id));
        assert!(wait_until(Duration::from_secs(2), || {
            steam_session_poll(id, seen) == (true, true)
        }));
    }

    #[cfg(unix)]
    #[test]
    fn a_live_steam_game_is_still_running_until_that_process_is_gone() {
        let _keep_game = KillChild::new(spawn_steam_launch("13370"));
        assert!(
            wait_until(Duration::from_secs(2), || {
                !steam_game_pids("13370").is_empty()
            }),
            "the game process was not visible"
        );
        assert!(any_steam_game_running());
        assert!(steam_game_pids("1337").is_empty());
        assert!(steam_game_is_running("13370"));
        assert!(steam_session_is_running("13370"));
    }

    #[cfg(unix)]
    #[test]
    fn steam_launch_reaper_keeps_the_session_without_counting_as_the_game() {
        let _keep = KillChild::new(spawn_steam_reaper("13371"));
        assert!(
            wait_until(Duration::from_secs(2), || steam_launch_is_alive("13371")),
            "the SteamLaunch reaper was not visible"
        );
        assert!(
            !steam_game_is_running("13371"),
            "the reaper is not the game process"
        );
        assert!(steam_session_is_running("13371"));
        assert!(!steam_launch_is_alive("133710"));
        assert!(!steam_session_is_running("133710"));
    }

    #[cfg(unix)]
    #[test]
    fn a_leftover_steam_pipe_does_not_count_as_a_running_client() {
        let dir = std::env::temp_dir().join(format!(
            "arcana-steam-pid-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        let pid_file = dir.join("steam.pid");
        assert!(!steam_pid_is_live(dir.join("missing.pid").as_path()));

        fs::write(&pid_file, "1\n").expect("pid file");
        assert!(!steam_pid_is_live(&pid_file));

        let other = KillChild::new(
            Command::new("sleep")
                .arg("30")
                .spawn()
                .expect("spawn sleep"),
        );
        fs::write(&pid_file, format!("{}\n", other.id())).expect("pid file");
        assert!(
            !steam_pid_is_live(&pid_file),
            "a live process that is not steam must not count"
        );

        let bin = dir.join("steam");
        let mut steam = KillChild::new(spawn_copied_sleep(&bin));
        fs::write(&pid_file, format!("{}\n", steam.id())).expect("pid file");
        assert!(
            wait_until(Duration::from_secs(2), || steam_pid_is_live(&pid_file)),
            "a live steam pid was not recognized"
        );

        steam.reap();
        assert!(!steam_pid_is_live(&pid_file));
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn steam_game_is_running_sees_only_that_app() {
        let shader = KillChild::new(
            Command::new("sleep")
                .arg("40")
                .env("SteamGameId", "12200")
                .env(
                    "STEAM_COMPAT_DATA_PATH",
                    "/home/player/.local/share/Steam/steamapps/compatdata/0",
                )
                .spawn()
                .expect("spawn shader job"),
        );
        let shader_visible = wait_until(Duration::from_secs(2), || {
            spawned_process_has_env(shader.id(), "SteamGameId=12200")
        });
        assert!(shader_visible, "shader job was not visible in /proc");
        assert!(
            !steam_game_is_running("12200"),
            "a shader pre-cache process must not dismiss the loader"
        );

        let _keep_game = KillChild::new(spawn_steam_launch("12200"));
        let _keep_other = KillChild::new(spawn_steam_launch("122001"));

        assert!(
            wait_until(Duration::from_secs(2), || steam_game_is_running("12200")),
            "the game process was not visible"
        );
        assert!(
            wait_until(Duration::from_secs(2), || steam_game_is_running("122001")),
            "the other game process was not visible"
        );
        assert!(!steam_game_is_running("1220"));
    }

    #[cfg(unix)]
    fn spawn_copied_sleep(bin: &std::path::Path) -> std::process::Child {
        fs::copy("/bin/sleep", bin)
            .or_else(|_| fs::copy("/usr/bin/sleep", bin))
            .expect("copy sleep as steam");
        if let Ok(file) = fs::File::open(bin) {
            let _ = file.sync_all();
        }
        let mut last = String::new();
        for _ in 0..8 {
            let mut cmd = Command::new(bin);
            cmd.process_group(0).arg("30");
            match cmd.spawn() {
                Ok(child) => return child,
                Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    last = error.to_string();
                    std::thread::sleep(Duration::from_millis(30));
                }
                Err(error) => panic!("spawn steam comm: {error}"),
            }
        }
        panic!("spawn steam comm: {last}");
    }

    #[cfg(unix)]
    fn spawn_steam_launch(app_id: &str) -> std::process::Child {
        spawn_steam_launch_with_args(app_id, &[])
    }

    #[cfg(unix)]
    fn spawn_steam_launch_with_args(app_id: &str, args: &[&str]) -> std::process::Child {
        let script = "import os, subprocess, time\nsubprocess.Popen(['/bin/sleep', '40'], env={**os.environ, 'SteamGameId': os.environ['GAME_ID']})\ntime.sleep(40)\n";
        Command::new("python3")
            .arg0("reaper")
            .process_group(0)
            .env("GAME_ID", app_id)
            .args(["-c", script, "SteamLaunch", &format!("AppId={app_id}")])
            .args(args)
            .spawn()
            .expect("spawn steam launch")
    }

    #[cfg(unix)]
    fn spawn_steam_reaper(app_id: &str) -> std::process::Child {
        let app_arg = format!("AppId={app_id}");
        let mut cmd = Command::new("python3");
        cmd.process_group(0)
            .args(["-c", "import time; time.sleep(40)", "SteamLaunch", &app_arg]);
        cmd.spawn().expect("spawn steam reaper")
    }

    #[cfg(unix)]
    struct KillChild(Option<std::process::Child>);

    #[cfg(unix)]
    impl KillChild {
        fn new(child: std::process::Child) -> Self {
            Self(Some(child))
        }

        fn id(&self) -> u32 {
            self.0.as_ref().expect("live child").id()
        }

        fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
            self.0.as_mut().expect("live child").try_wait()
        }

        fn reap(&mut self) {
            let Some(mut child) = self.0.take() else {
                return;
            };
            let id = child.id() as i32;
            unsafe {
                let _ = libc::killpg(id, libc::SIGKILL);
                let _ = libc::kill(id, libc::SIGKILL);
            }
            let _ = child.wait();
        }
    }

    #[cfg(unix)]
    impl Drop for KillChild {
        fn drop(&mut self) {
            self.reap();
        }
    }

    #[cfg(unix)]
    fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if pred() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        pred()
    }

    #[cfg(unix)]
    fn spawned_process_has_env(pid: u32, token: &str) -> bool {
        let Ok(environ) = fs::read(format!("/proc/{pid}/environ")) else {
            return false;
        };
        environ_has_marker(&environ, token.as_bytes())
    }

    #[cfg(unix)]
    fn spawned_process_has_marker(pid: u32, game_id: &str) -> bool {
        let Ok(environ) = fs::read(format!("/proc/{pid}/environ")) else {
            return false;
        };
        environ_has_marker(&environ, &arcana_id_token(game_id))
    }
}
