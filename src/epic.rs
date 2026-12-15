use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::Deserialize;

use crate::paths;
use crate::stores::{self, InstallStop};

/// Official AppImage linked from <https://launcher.epicgames.com/>.
pub const APPIMAGE_URL: &str = "https://launcher-public-service-prod06.ol.epicgames.com/launcher/api/installer/download/EpicGamesLauncher-x86_64.AppImage";
pub const APPIMAGE_NAME: &str = "EpicGamesLauncher-x86_64.AppImage";
pub const DESKTOP_FILE_NAME: &str = "epic-games-launcher.desktop";
pub const LAUNCHER_SCHEME: &str = "x-scheme-handler/com.epicgames.launcher";
pub const LAUNCHER_OPEN_URI: &str = "com.epicgames.launcher://";
pub const LAUNCHER_ID: &str = "launcher";
pub const LAUNCHER_TITLE: &str = "Epic Games";

pub const EPIC_POLL: Duration = Duration::from_millis(300);
pub const EPIC_GAME_GONE_FOR: Duration = Duration::from_secs(2);
pub const EPIC_LAUNCHER_GONE_FOR: Duration = Duration::from_secs(2);
pub const EPIC_LAUNCHER_STARTUP: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpicInstall {
    pub identity: String,
    pub title: String,
    pub dir: String,
    pub platform: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewStep {
    Add,
    Install { download: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpicWaitControl {
    Continue,
    Cancelled,
    Abort,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpicSessionEnd {
    Exited,
    LauncherClosed,
    Cancelled { seen_game: bool },
    Aborted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EpicSessionSnap {
    pub seen_game: bool,
    pub game_running: bool,
    pub launcher_running: bool,
    pub saw_launcher: bool,
    pub game_absent_for: Duration,
    pub launcher_absent_for: Duration,
    pub startup_waited: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessClass {
    Launcher,
    Game,
    Other,
}

#[derive(Debug, Clone, Deserialize)]
struct JournalLine {
    #[serde(rename = "installationId")]
    installation_id: Option<String>,
    complete: Option<bool>,
    dir: Option<String>,
    platform: Option<String>,
    namespace: Option<String>,
    #[serde(rename = "itemId")]
    item_id: Option<String>,
    #[serde(rename = "artifactId")]
    artifact_id: Option<String>,
    #[serde(rename = "launchExecutable")]
    launch_executable: Option<String>,
    #[serde(rename = "parentInstallationId")]
    parent_installation_id: Option<String>,
    title: Option<String>,
    #[serde(rename = "displayName")]
    display_name: Option<String>,
}

struct ParsedInstall {
    identity: String,
    title: String,
    dir: String,
    platform: String,
    launch_executable: Option<String>,
}

pub fn is_launcher(identity: &str) -> bool {
    identity == LAUNCHER_ID
}

pub fn preview_step(handler_present: bool, appimage_exists: bool) -> PreviewStep {
    if handler_present {
        PreviewStep::Add
    } else {
        PreviewStep::Install {
            download: !appimage_exists,
        }
    }
}

pub fn epic_counts_playtime(end: EpicSessionEnd) -> bool {
    matches!(end, EpicSessionEnd::Exited)
}

pub fn epic_restores_last_played(end: EpicSessionEnd) -> bool {
    match end {
        EpicSessionEnd::LauncherClosed => true,
        EpicSessionEnd::Cancelled { seen_game } => !seen_game,
        EpicSessionEnd::Exited | EpicSessionEnd::Aborted => false,
    }
}

pub fn epic_session_end(snap: EpicSessionSnap) -> Option<EpicSessionEnd> {
    if snap.game_running {
        return None;
    }
    if snap.seen_game && snap.game_absent_for >= EPIC_GAME_GONE_FOR {
        return Some(EpicSessionEnd::Exited);
    }
    if !snap.seen_game
        && snap.saw_launcher
        && !snap.launcher_running
        && snap.launcher_absent_for >= EPIC_LAUNCHER_GONE_FOR
    {
        return Some(EpicSessionEnd::LauncherClosed);
    }
    if !snap.seen_game && !snap.saw_launcher && snap.startup_waited >= EPIC_LAUNCHER_STARTUP {
        return Some(EpicSessionEnd::LauncherClosed);
    }
    None
}

pub fn launch_uri(identity: &str) -> String {
    let encoded = identity
        .split(':')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("%3A");
    format!("com.epicgames.launcher://apps/{encoded}?action=launch&silent=true")
}

pub fn desktop_entry(appimage: &Path) -> String {
    format!(
        "[Desktop Entry]\nVersion=1.0\nType=Application\nName=Epic Games Launcher\nExec={}\nTerminal=false\nCategories=Game;\nMimeType={LAUNCHER_SCHEME};\nStartupWMClass=EpicGamesLauncher\n",
        desktop_exec(appimage)
    )
}

pub fn appimage_path() -> PathBuf {
    paths::home_dir().join("Applications").join(APPIMAGE_NAME)
}

pub fn journal_path() -> PathBuf {
    paths::data_home()
        .join("com.epicgames.eglv2")
        .join("installations.jsonl")
}

pub fn catalog_path() -> PathBuf {
    paths::data_home()
        .join("com.epicgames.eglv2")
        .join("cache/prod/catalog-cache.json")
}

pub fn handler_present() -> bool {
    let Ok(output) = Command::new("xdg-mime")
        .args(["query", "default", LAUNCHER_SCHEME])
        .output()
    else {
        return false;
    };
    output.status.success() && !String::from_utf8_lossy(&output.stdout).trim().is_empty()
}

pub fn open_launcher() -> std::io::Result<std::process::Child> {
    Command::new("xdg-open").arg(LAUNCHER_OPEN_URI).spawn()
}

pub fn install_preview(
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<(), InstallStop> {
    let dest = appimage_path();
    if !dest.is_file() {
        let Some(parent) = dest.parent() else {
            return Err(InstallStop::Failed);
        };
        fs::create_dir_all(parent).map_err(|_| InstallStop::Download)?;
        let partial = dest.with_extension("partial");
        let downloaded = stores::download(APPIMAGE_URL, &partial, cancel, &mut progress);
        if downloaded.is_err() {
            let _ = fs::remove_file(&partial);
            downloaded?;
        }
        fs::rename(&partial, &dest).map_err(|_| InstallStop::Download)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&dest)
            .map_err(|_| InstallStop::Failed)?
            .permissions();
        permissions.set_mode(permissions.mode() | 0o111);
        fs::set_permissions(&dest, permissions).map_err(|_| InstallStop::Failed)?;
    }
    register_desktop(&dest)
}

pub fn installed_games() -> Vec<EpicInstall> {
    let journal = fs::read_to_string(journal_path()).unwrap_or_default();
    let catalog = fs::read_to_string(catalog_path()).unwrap_or_default();
    read_installs(&journal, &catalog_titles(&catalog), fs_installed)
}

pub fn install_dir(identity: &str) -> Option<String> {
    let journal = fs::read_to_string(journal_path()).ok()?;
    read_installs(&journal, &HashMap::new(), fs_installed)
        .into_iter()
        .find(|game| game.identity == identity)
        .map(|game| game.dir)
}

pub fn read_installs(
    journal: &str,
    titles: &HashMap<(String, String), String>,
    installed: impl Fn(&str, Option<&str>) -> bool,
) -> Vec<EpicInstall> {
    let mut order = Vec::new();
    let mut latest: HashMap<String, JournalLine> = HashMap::new();
    for line in journal.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(row) = serde_json::from_str::<JournalLine>(line) else {
            continue;
        };
        let Some(installation_id) = row.installation_id.clone().filter(|id| !id.is_empty()) else {
            continue;
        };
        if !latest.contains_key(&installation_id) {
            order.push(installation_id.clone());
        }
        latest.insert(installation_id, row);
    }
    let mut games = Vec::new();
    for installation_id in order {
        let Some(row) = latest.remove(&installation_id) else {
            continue;
        };
        let Some(parsed) = accept_line(row, titles) else {
            continue;
        };
        let exe = parsed
            .platform
            .eq_ignore_ascii_case("linux")
            .then_some(parsed.launch_executable.as_deref())
            .flatten();
        if !installed(&parsed.dir, exe) {
            continue;
        }
        games.push(EpicInstall {
            identity: parsed.identity,
            title: parsed.title,
            dir: parsed.dir,
            platform: parsed.platform,
        });
    }
    games.sort_by(|left, right| {
        left.title
            .to_lowercase()
            .cmp(&right.title.to_lowercase())
            .then_with(|| left.identity.cmp(&right.identity))
    });
    games
}

pub fn catalog_titles(text: &str) -> HashMap<(String, String), String> {
    let mut titles = HashMap::new();
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return titles;
    };
    let Some(items) = value.get("items").and_then(|item| item.as_object()) else {
        return titles;
    };
    for item in items.values() {
        let Some(item) = item.get("item") else {
            continue;
        };
        let Some(namespace) = item.get("namespace").and_then(|value| value.as_str()) else {
            continue;
        };
        let Some(id) = item.get("id").and_then(|value| value.as_str()) else {
            continue;
        };
        let Some(title) = item.get("title").and_then(|value| value.as_str()) else {
            continue;
        };
        if namespace.is_empty() || id.is_empty() || title.trim().is_empty() {
            continue;
        }
        titles.insert((namespace.to_string(), id.to_string()), title.to_string());
    }
    titles
}

pub fn mentions_install_dir(text: &str, install_dir: &str) -> bool {
    let dir = install_dir.trim_end_matches('/');
    if dir.len() < 2 {
        return false;
    }
    let bytes = text.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        let Some(found) = text[start..].find(dir) else {
            return false;
        };
        let index = start + found;
        let after = index + dir.len();
        let before_ok = index == 0
            || matches!(
                bytes[index - 1],
                b' ' | b'\t' | b'\n' | b'\0' | b'"' | b'\'' | b'='
            );
        let after_ok = after >= bytes.len()
            || matches!(
                bytes[after],
                b'/' | b'\0' | b'"' | b'\'' | b' ' | b'\n' | b'\t'
            );
        if before_ok && after_ok {
            return true;
        }
        start = index + 1;
    }
    false
}

pub fn classify_process(cmdline: &str, cwd: &str, install_dir: Option<&str>) -> ProcessClass {
    if cmdline.contains("EpicGamesLauncher") {
        return ProcessClass::Launcher;
    }
    if let Some(dir) = install_dir {
        if mentions_install_dir(cmdline, dir) || mentions_install_dir(cwd, dir) {
            return ProcessClass::Game;
        }
    }
    ProcessClass::Other
}

pub fn epic_game_is_running(identity: &str) -> bool {
    let Some(dir) = install_dir(identity) else {
        return false;
    };
    scan_processes(Some(&dir)).0
}

pub fn stop_epic_game(identity: &str) {
    let Some(dir) = install_dir(identity) else {
        return;
    };
    let pids = game_pids(&dir);
    signal_game_pids(&pids);
}

pub fn wait_epic_session(
    identity: &str,
    mut on_tick: impl FnMut() -> EpicWaitControl,
) -> EpicSessionEnd {
    let mut seen_game = false;
    let mut saw_launcher = false;
    let mut game_absent_for = Duration::ZERO;
    let mut launcher_absent_for = Duration::ZERO;
    let mut startup_waited = Duration::ZERO;
    loop {
        match on_tick() {
            EpicWaitControl::Cancelled => {
                return EpicSessionEnd::Cancelled { seen_game };
            }
            EpicWaitControl::Abort => return EpicSessionEnd::Aborted,
            EpicWaitControl::Continue => {}
        }
        let dir = install_dir(identity);
        let (game_running, launcher_running) = scan_processes(dir.as_deref());
        if game_running {
            seen_game = true;
            game_absent_for = Duration::ZERO;
        } else if seen_game {
            game_absent_for = game_absent_for.saturating_add(EPIC_POLL);
        }
        if launcher_running {
            saw_launcher = true;
            launcher_absent_for = Duration::ZERO;
        } else if saw_launcher {
            launcher_absent_for = launcher_absent_for.saturating_add(EPIC_POLL);
        } else {
            startup_waited = startup_waited.saturating_add(EPIC_POLL);
        }
        if let Some(end) = epic_session_end(EpicSessionSnap {
            seen_game,
            game_running,
            launcher_running,
            saw_launcher,
            game_absent_for,
            launcher_absent_for,
            startup_waited,
        }) {
            return end;
        }
        std::thread::sleep(EPIC_POLL);
    }
}

fn accept_line(
    row: JournalLine,
    titles: &HashMap<(String, String), String>,
) -> Option<ParsedInstall> {
    if row
        .parent_installation_id
        .as_deref()
        .is_some_and(|id| !id.is_empty())
    {
        return None;
    }
    if row.complete != Some(true) {
        return None;
    }
    let installation_id = row.installation_id.unwrap_or_default();
    if installation_id.is_empty() {
        return None;
    }
    let platform = row.platform.unwrap_or_default();
    if !platform.eq_ignore_ascii_case("linux") && !platform.eq_ignore_ascii_case("windows") {
        return None;
    }
    let namespace = row.namespace.unwrap_or_default();
    let item_id = row.item_id.unwrap_or_default();
    let artifact_id = row.artifact_id.unwrap_or_default();
    let dir = row.dir.unwrap_or_default();
    if namespace.is_empty()
        || item_id.is_empty()
        || artifact_id.is_empty()
        || dir.is_empty()
        || namespace.contains(':')
        || item_id.contains(':')
        || artifact_id.contains(':')
    {
        return None;
    }
    let launch_executable = row.launch_executable.filter(|exe| !exe.is_empty());
    if platform.eq_ignore_ascii_case("linux") && launch_executable.is_none() {
        return None;
    }
    let title = row
        .title
        .or(row.display_name)
        .filter(|title| !title.trim().is_empty())
        .or_else(|| titles.get(&(namespace.clone(), item_id.clone())).cloned())
        .unwrap_or(artifact_id.clone());
    Some(ParsedInstall {
        identity: format!("{namespace}:{item_id}:{artifact_id}"),
        title,
        dir,
        platform,
        launch_executable,
    })
}

fn fs_installed(dir: &str, exe: Option<&str>) -> bool {
    let path = Path::new(dir);
    if !path.is_dir() {
        return false;
    }
    let Some(exe) = exe else {
        return true;
    };
    let candidate = Path::new(exe);
    if candidate.is_absolute() {
        candidate.is_file()
    } else {
        path.join(exe).is_file()
    }
}

fn register_desktop(appimage: &Path) -> Result<(), InstallStop> {
    let desktop_dir = paths::applications_dir();
    fs::create_dir_all(&desktop_dir).map_err(|_| InstallStop::Failed)?;
    let desktop_path = desktop_dir.join(DESKTOP_FILE_NAME);
    fs::write(&desktop_path, desktop_entry(appimage)).map_err(|_| InstallStop::Failed)?;
    let status = Command::new("xdg-mime")
        .args(["default", DESKTOP_FILE_NAME, LAUNCHER_SCHEME])
        .status()
        .map_err(|_| InstallStop::Failed)?;
    if status.success() {
        Ok(())
    } else {
        Err(InstallStop::Failed)
    }
}

fn desktop_exec(path: &Path) -> String {
    let text = path.display().to_string();
    if text.contains([' ', '"', '\\', '\t']) {
        format!("\"{}\" %u", text.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        format!("{text} %u")
    }
}

fn encode_segment(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn scan_processes(install_dir: Option<&str>) -> (bool, bool) {
    #[cfg(unix)]
    {
        let mut game = false;
        let mut launcher = false;
        let Ok(entries) = fs::read_dir("/proc") else {
            return (false, false);
        };
        let own_pid = std::process::id() as i32;
        for entry in entries.flatten() {
            let Some(pid) = proc_pid(&entry.file_name()) else {
                continue;
            };
            if pid <= 1 || pid == own_pid {
                continue;
            }
            let class = classify_process(&read_cmdline(pid), &read_cwd(pid), install_dir);
            match class {
                ProcessClass::Game => game = true,
                ProcessClass::Launcher => launcher = true,
                ProcessClass::Other => {}
            }
            if game && launcher {
                break;
            }
        }
        (game, launcher)
    }
    #[cfg(not(unix))]
    {
        let _ = install_dir;
        (false, false)
    }
}

fn game_pids(install_dir: &str) -> Vec<i32> {
    #[cfg(unix)]
    {
        let mut pids = Vec::new();
        let Ok(entries) = fs::read_dir("/proc") else {
            return pids;
        };
        let own_pid = std::process::id() as i32;
        for entry in entries.flatten() {
            let Some(pid) = proc_pid(&entry.file_name()) else {
                continue;
            };
            if pid <= 1 || pid == own_pid {
                continue;
            }
            if classify_process(&read_cmdline(pid), &read_cwd(pid), Some(install_dir))
                == ProcessClass::Game
            {
                pids.push(pid);
            }
        }
        pids
    }
    #[cfg(not(unix))]
    {
        let _ = install_dir;
        Vec::new()
    }
}

fn signal_game_pids(pids: &[i32]) {
    #[cfg(unix)]
    {
        if pids.is_empty() {
            return;
        }
        for &pid in pids {
            unsafe {
                let _ = libc::kill(pid, libc::SIGTERM);
            }
        }
        let owned = pids.to_vec();
        std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_millis(1500);
            while std::time::Instant::now() < deadline {
                let any_alive = owned.iter().any(|&pid| unsafe { libc::kill(pid, 0) == 0 });
                if !any_alive {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            for &pid in &owned {
                unsafe {
                    let _ = libc::kill(pid, libc::SIGKILL);
                }
            }
        });
    }
    #[cfg(not(unix))]
    {
        let _ = pids;
    }
}

fn proc_pid(name: &std::ffi::OsStr) -> Option<i32> {
    name.to_str()?.parse().ok()
}

fn read_cmdline(pid: i32) -> String {
    fs::read(format!("/proc/{pid}/cmdline"))
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

fn read_cwd(pid: i32) -> String {
    fs::read_link(format!("/proc/{pid}/cwd"))
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles() -> HashMap<(String, String), String> {
        let mut map = HashMap::new();
        map.insert(("ns".into(), "cat".into()), "Kept".into());
        map.insert(("crab".into(), "item".into()), "Crab Game".into());
        map
    }

    fn present(dir: &str, exe: Option<&str>) -> bool {
        if dir == "/missing" {
            return false;
        }
        if !dir.starts_with("/games") {
            return false;
        }
        exe != Some("missing-bin")
    }

    fn sample_journal() -> String {
        [
            r#"{"version":1,"writtenAt":"t","entries":4}"#,
            r#"{"installationId":"old","complete":true,"dir":"/games/old","platform":"Windows","namespace":"ns","itemId":"cat","artifactId":"art","launchExecutable":"game.exe"}"#,
            r#"{"installationId":"old","complete":true,"dir":"/games/new","platform":"Windows","namespace":"ns","itemId":"cat","artifactId":"art","launchExecutable":"game.exe"}"#,
            r#"{"installationId":"dlc","complete":true,"dir":"/games/dlc","platform":"Windows","namespace":"ns","itemId":"dlc","artifactId":"dlc","parentInstallationId":"old","launchExecutable":"dlc.exe"}"#,
            r#"{"installationId":"gone","complete":true,"dir":"/missing","platform":"Linux","namespace":"ns","itemId":"gone","artifactId":"gone","launchExecutable":"bin"}"#,
            r#"{"installationId":"half","complete":false,"dir":"/games/half","platform":"Windows","namespace":"ns","itemId":"half","artifactId":"half"}"#,
            r#"{"installationId":"linux","complete":true,"dir":"/games/linux","platform":"Linux","namespace":"crab","itemId":"item","artifactId":"art","launchExecutable":"game"}"#,
            r#"{"installationId":"broken-linux","complete":true,"dir":"/games/linux","platform":"Linux","namespace":"crab","itemId":"broken","artifactId":"art","launchExecutable":"missing-bin"}"#,
            "not json",
        ]
        .join("\n")
    }

    #[test]
    fn journal_keeps_the_last_record_and_skips_dlc_and_missing_dirs() {
        let games = read_installs(&sample_journal(), &titles(), present);
        assert_eq!(
            games,
            vec![
                EpicInstall {
                    identity: "crab:item:art".into(),
                    title: "Crab Game".into(),
                    dir: "/games/linux".into(),
                    platform: "Linux".into(),
                },
                EpicInstall {
                    identity: "ns:cat:art".into(),
                    title: "Kept".into(),
                    dir: "/games/new".into(),
                    platform: "Windows".into(),
                },
            ]
        );
    }

    #[test]
    fn launch_uri_encodes_colons_and_stays_stable() {
        let uri = launch_uri("ns:cat:art");
        assert_eq!(
            uri,
            "com.epicgames.launcher://apps/ns%3Acat%3Aart?action=launch&silent=true"
        );
        assert_eq!(uri, launch_uri("ns:cat:art"));
    }

    #[test]
    fn seen_game_ends_when_it_leaves_and_counts_time() {
        let end = epic_session_end(EpicSessionSnap {
            seen_game: true,
            game_running: false,
            launcher_running: true,
            saw_launcher: true,
            game_absent_for: EPIC_GAME_GONE_FOR,
            launcher_absent_for: Duration::ZERO,
            startup_waited: Duration::ZERO,
        });
        assert_eq!(end, Some(EpicSessionEnd::Exited));
        assert!(epic_counts_playtime(end.unwrap()));
        assert!(!epic_restores_last_played(end.unwrap()));
    }

    #[test]
    fn unseen_game_waits_while_the_launcher_stays_open() {
        let end = epic_session_end(EpicSessionSnap {
            seen_game: false,
            game_running: false,
            launcher_running: true,
            saw_launcher: true,
            game_absent_for: Duration::from_secs(600),
            launcher_absent_for: Duration::ZERO,
            startup_waited: Duration::from_secs(600),
        });
        assert_eq!(end, None);
    }

    #[test]
    fn launcher_closed_without_a_game_counts_no_time() {
        let end = epic_session_end(EpicSessionSnap {
            seen_game: false,
            game_running: false,
            launcher_running: false,
            saw_launcher: true,
            game_absent_for: Duration::ZERO,
            launcher_absent_for: EPIC_LAUNCHER_GONE_FOR,
            startup_waited: Duration::ZERO,
        })
        .unwrap();
        assert_eq!(end, EpicSessionEnd::LauncherClosed);
        assert!(!epic_counts_playtime(end));
        assert!(epic_restores_last_played(end));
    }

    #[test]
    fn installed_handler_adds_the_shortcut_without_a_download() {
        assert_eq!(preview_step(true, true), PreviewStep::Add);
        assert_eq!(preview_step(true, false), PreviewStep::Add);
        assert_eq!(
            preview_step(false, true),
            PreviewStep::Install { download: false }
        );
        assert_eq!(
            preview_step(false, false),
            PreviewStep::Install { download: true }
        );
    }

    #[test]
    fn desktop_entry_registers_the_protocol_on_the_appimage() {
        let entry = desktop_entry(Path::new(
            "/home/player/Applications/EpicGamesLauncher-x86_64.AppImage",
        ));
        assert!(
            entry.contains("Exec=/home/player/Applications/EpicGamesLauncher-x86_64.AppImage %u\n")
        );
        assert!(entry.contains("MimeType=x-scheme-handler/com.epicgames.launcher;"));
    }

    #[test]
    fn a_launcher_process_is_not_the_game_even_inside_the_install_dir() {
        assert_eq!(
            classify_process(
                "/home/player/Applications/EpicGamesLauncher-x86_64.AppImage\0",
                "/games/new",
                Some("/games/new")
            ),
            ProcessClass::Launcher
        );
        assert_eq!(
            classify_process("game\0", "/games/new", Some("/games/new")),
            ProcessClass::Game
        );
        assert!(!mentions_install_dir("/games/foobar/game", "/games/foo"));
        assert!(mentions_install_dir("/games/foo/game", "/games/foo"));
    }
}
