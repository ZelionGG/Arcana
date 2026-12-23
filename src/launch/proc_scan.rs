use std::collections::HashMap;
use std::fs;
use std::path::Path;

const WINE_SYSTEM_EXES: &[&str] = &[
    "wineboot.exe",
    "services.exe",
    "plugplay.exe",
    "svchost.exe",
    "rpcss.exe",
    "explorer.exe",
    "conhost.exe",
    "tabtip.exe",
    "start.exe",
    "cmd.exe",
    "steam.exe",
    "rundll32.exe",
    "regedit.exe",
    "regsvr32.exe",
    "msiexec.exe",
    "winedevice.exe",
    "winedbg.exe",
    "iscriptevaluator.exe",
    "d3ddriverquery.exe",
    "d3ddriverquery64.exe",
];

pub fn kill_marked_processes(game_id: &str) {
    #[cfg(unix)]
    {
        if !marker_is_usable(game_id) {
            return;
        }
        let token = arcana_id_token(game_id);
        let own_pid = std::process::id() as i32;
        let Ok(entries) = fs::read_dir("/proc") else {
            return;
        };
        for entry in entries.flatten() {
            let Some(pid) = proc_pid(&entry.file_name()) else {
                continue;
            };
            if pid <= 1 || pid == own_pid {
                continue;
            }
            let Ok(environ) = fs::read(entry.path().join("environ")) else {
                continue;
            };
            if environ_has_marker(&environ, &token) {
                unsafe {
                    let _ = libc::kill(pid, libc::SIGKILL);
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = game_id;
    }
}

pub(super) fn steam_pid_is_live(pid_file: &Path) -> bool {
    let Ok(text) = fs::read_to_string(pid_file) else {
        return false;
    };
    let Ok(pid) = text.trim().parse::<i32>() else {
        return false;
    };
    process_comm_is(pid, "steam") || process_comm_is(pid, "steam.sh")
}

fn process_comm_is(pid: i32, expected: &str) -> bool {
    if pid <= 1 {
        return false;
    }
    #[cfg(unix)]
    {
        let Ok(comm) = fs::read_to_string(format!("/proc/{pid}/comm")) else {
            return false;
        };
        comm.trim() == expected
    }
    #[cfg(not(unix))]
    {
        let _ = expected;
        false
    }
}

#[cfg(test)]
pub(super) fn steam_launch_is_alive(app_id: &str) -> bool {
    #[cfg(unix)]
    {
        if !app_id.bytes().all(|byte| byte.is_ascii_digit()) || app_id.is_empty() {
            return false;
        }
        let Ok(entries) = fs::read_dir("/proc") else {
            return false;
        };
        for entry in entries.flatten() {
            let Some(pid) = proc_pid(&entry.file_name()) else {
                continue;
            };
            if pid <= 1 {
                continue;
            }
            let Ok(cmdline) = fs::read(entry.path().join("cmdline")) else {
                continue;
            };
            if cmdline_mentions_steam_launch(&cmdline, app_id) {
                return true;
            }
        }
        false
    }
    #[cfg(not(unix))]
    {
        let _ = app_id;
        false
    }
}

#[cfg(unix)]
#[derive(Default)]
struct ProcCache {
    status: HashMap<u32, Option<(String, u32)>>,
    launch_hit: HashMap<(u32, String), bool>,
}

#[cfg(unix)]
impl ProcCache {
    fn name_ppid(&mut self, pid: u32) -> Option<(String, u32)> {
        if let Some(cached) = self.status.get(&pid) {
            return cached.clone();
        }
        let parsed = proc_name_ppid(Path::new(&format!("/proc/{pid}")));
        self.status.insert(pid, parsed.clone());
        parsed
    }

    fn cmdline_is_launch(&mut self, pid: u32, app_id: &str) -> bool {
        let key = (pid, app_id.to_string());
        if let Some(&hit) = self.launch_hit.get(&key) {
            return hit;
        }
        let hit = fs::read(format!("/proc/{pid}/cmdline"))
            .map(|bytes| cmdline_mentions_steam_launch(&bytes, app_id))
            .unwrap_or(false);
        self.launch_hit.insert(key, hit);
        hit
    }

    fn has_steam_launch(&mut self, start_pid: u32, app_id: &str) -> bool {
        let mut pid = start_pid;
        for _ in 0..24 {
            if self.cmdline_is_launch(pid, app_id) {
                return true;
            }
            let Some((_, ppid)) = self.name_ppid(pid) else {
                return false;
            };
            if ppid <= 1 || ppid == pid {
                return false;
            }
            pid = ppid;
        }
        false
    }
}

/// Scans `/proc` once per tick to compute `(game_running, launch_alive)` for `app_id`.
pub(super) fn steam_session_scan(app_id: &str) -> (bool, bool) {
    #[cfg(unix)]
    {
        if !app_id.bytes().all(|byte| byte.is_ascii_digit()) || app_id.is_empty() {
            return (false, false);
        }
        let Ok(entries) = fs::read_dir("/proc") else {
            return (false, false);
        };
        let mut cache = ProcCache::default();
        let mut game_running = false;
        let mut launch_alive = false;
        for entry in entries.flatten() {
            let Some(pid) = proc_pid(&entry.file_name()) else {
                continue;
            };
            if pid <= 1 {
                continue;
            }
            let pid_u32 = pid as u32;
            let pid_dir = entry.path();
            let Ok(cmdline) = fs::read(pid_dir.join("cmdline")) else {
                continue;
            };
            if cmdline_mentions_steam_launch(&cmdline, app_id) {
                launch_alive = true;
                cache.launch_hit.insert((pid_u32, app_id.to_string()), true);
            } else {
                cache
                    .launch_hit
                    .insert((pid_u32, app_id.to_string()), false);
            }
            if !game_running && cmdline_is_running_steam_game(&cmdline) {
                let Some((name, _)) = cache.name_ppid(pid_u32) else {
                    continue;
                };
                if is_steam_bootstrap(&name) {
                    continue;
                }
                let Ok(environ) = fs::read(pid_dir.join("environ")) else {
                    continue;
                };
                if environ_is_shader_job(&environ) {
                    continue;
                }
                if steam_app_id(&environ).as_deref() == Some(app_id)
                    && cache.has_steam_launch(pid_u32, app_id)
                {
                    game_running = true;
                    break;
                }
            }
        }
        (game_running, launch_alive)
    }
    #[cfg(not(unix))]
    {
        let _ = app_id;
        (false, false)
    }
}

pub(super) fn steam_games() -> Vec<(i32, String)> {
    #[cfg(unix)]
    {
        let Ok(entries) = fs::read_dir("/proc") else {
            return Vec::new();
        };
        let mut cache = ProcCache::default();
        let mut games = Vec::new();
        for entry in entries.flatten() {
            let Some(pid) = proc_pid(&entry.file_name()) else {
                continue;
            };
            if pid <= 1 {
                continue;
            }
            let pid_u32 = pid as u32;
            let pid_dir = entry.path();
            let Some((name, _)) = cache.name_ppid(pid_u32) else {
                continue;
            };
            if is_steam_bootstrap(&name) {
                continue;
            }
            let Ok(cmdline) = fs::read(pid_dir.join("cmdline")) else {
                continue;
            };
            if !cmdline_is_running_steam_game(&cmdline) {
                continue;
            }
            let Ok(environ) = fs::read(pid_dir.join("environ")) else {
                continue;
            };
            if environ_is_shader_job(&environ) {
                continue;
            }
            let Some(app_id) = steam_app_id(&environ) else {
                continue;
            };
            // Shader pre-caching also runs a Proton .exe with this app id, from the
            // shared compatdata/0 prefix, before Steam's real `SteamLaunch` line.
            if !cache.has_steam_launch(pid_u32, &app_id) {
                continue;
            }
            games.push((pid, app_id));
        }
        games
    }
    #[cfg(not(unix))]
    {
        Vec::new()
    }
}

fn steam_app_id(environ: &[u8]) -> Option<String> {
    for key in ["SteamAppId=", "SteamGameId=", "STEAM_COMPAT_APP_ID="] {
        for entry in environ.split(|&byte| byte == 0) {
            let Ok(text) = std::str::from_utf8(entry) else {
                continue;
            };
            let Some(id) = text.strip_prefix(key) else {
                continue;
            };
            if !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()) {
                return Some(id.to_string());
            }
        }
    }
    None
}

#[cfg(unix)]
pub(super) fn steam_window_pids(app_id: &str) -> Vec<u32> {
    if !app_id.bytes().all(|byte| byte.is_ascii_digit()) || app_id.is_empty() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut cache = ProcCache::default();
    let mut pids = Vec::new();
    for entry in entries.flatten() {
        let Some(pid) = proc_pid(&entry.file_name()) else {
            continue;
        };
        if pid <= 1 {
            continue;
        }
        let pid_u32 = pid as u32;
        let Some((name, _)) = cache.name_ppid(pid_u32) else {
            continue;
        };
        if ignores_launch_window(&name) {
            continue;
        }
        if cache.has_steam_launch(pid_u32, app_id) {
            pids.push(pid_u32);
        }
    }
    pids
}

pub(super) fn ignores_launch_window(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    is_steam_bootstrap(&name)
        || name == "gameoverlayui"
        || name.starts_with("d3ddriverquery")
        || name.starts_with("explorer.exe")
        || name.starts_with("wineboot")
        || name.starts_with("iscriptevaluato")
}

pub(super) fn marker_is_usable(game_id: &str) -> bool {
    !game_id.is_empty() && !game_id.contains('\0')
}

pub(super) fn arcana_id_token(game_id: &str) -> Vec<u8> {
    let mut token = b"ARCANAID=".to_vec();
    token.extend_from_slice(game_id.as_bytes());
    token
}

pub(super) fn environ_has_marker(environ: &[u8], token: &[u8]) -> bool {
    environ.split(|&byte| byte == 0).any(|entry| entry == token)
}

fn proc_pid(name: &std::ffi::OsStr) -> Option<i32> {
    let name = name.to_str()?;
    if !name.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    name.parse().ok()
}

fn proc_name_ppid(pid_dir: &Path) -> Option<(String, u32)> {
    let text = fs::read_to_string(pid_dir.join("status")).ok()?;
    let mut name = None;
    let mut ppid = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Name:\t") {
            name = Some(rest.trim().to_ascii_lowercase());
        } else if let Some(rest) = line.strip_prefix("PPid:\t") {
            ppid = rest.trim().parse().ok();
        }
        if name.is_some() && ppid.is_some() {
            break;
        }
    }
    Some((name?, ppid?))
}

pub(super) fn is_steam_bootstrap(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(
        name.as_str(),
        "sh" | "bash"
            | "dash"
            | "steam"
            | "steamwebhelper"
            | "steamsysinfo"
            | "reaper"
            | "bwrap"
            | "wineserver"
    ) || name.starts_with("python")
        || name.starts_with("steam-runtime")
        || name.starts_with("steam-launch")
        || name.starts_with("pressure-vessel")
        || name.starts_with("pv-")
        || name.starts_with("srt-")
        || name.starts_with("fossilize")
        || name.starts_with("_v2-entry-point")
        || name.starts_with("scout-on-")
}

pub(super) fn cmdline_mentions_steam_launch(cmdline: &[u8], app_id: &str) -> bool {
    let text = String::from_utf8_lossy(cmdline);
    let Some((_, launch)) = text.split_once("SteamLaunch") else {
        return false;
    };
    // Install scripts run under the same AppId and can spawn game-like helpers.
    // Only inspect Steam's flags, never arguments passed to the game after "--".
    let mut matched = false;
    for arg in launch.split(|c: char| c == '\0' || c.is_ascii_whitespace()) {
        match arg {
            "--" => break,
            "Install=1" => return false,
            _ => matched |= arg.strip_prefix("AppId=") == Some(app_id),
        }
    }
    matched
}

pub(super) fn environ_is_shader_job(environ: &[u8]) -> bool {
    environ.split(|&byte| byte == 0).any(|entry| {
        let Ok(text) = std::str::from_utf8(entry) else {
            return false;
        };
        if text.contains("shader_cache_temp_dir") {
            return true;
        }
        let Some(value) = text
            .strip_prefix("STEAM_COMPAT_DATA_PATH=")
            .or_else(|| text.strip_prefix("WINEPREFIX="))
        else {
            return false;
        };
        let trimmed = value.trim_end_matches('/');
        trimmed.ends_with("/compatdata/0") || trimmed.ends_with("/compatdata/0/pfx")
    })
}

pub(super) fn cmdline_is_running_steam_game(cmdline: &[u8]) -> bool {
    if cmdline_is_running_wine_game(cmdline, "") {
        return true;
    }
    let Some(first) = cmdline
        .split(|&b| b == 0)
        .find(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part))
    else {
        return false;
    };
    let first_lower = first.trim().to_ascii_lowercase();
    let base = exe_basename_lower(&first);
    if base.is_empty()
        || base.ends_with(".exe")
        || base.ends_with(".sh")
        || is_steam_bootstrap(&base)
        || matches!(
            base.as_str(),
            "env"
                | "wine"
                | "wine64"
                | "wine-preloader"
                | "wine64-preloader"
                | "proton"
                | "umu-run"
                | "gamemoderun"
                | "mangohud"
                | "gamescope"
        )
    {
        return false;
    }
    if first_lower.contains("/steamlinuxruntime")
        || first_lower.contains("/compatibilitytools.d/")
        || first_lower.contains("/ubuntu12_32/")
        || first_lower.contains("/ubuntu12_64/")
        || first_lower.contains("/steamrt")
    {
        return false;
    }
    true
}

pub fn is_umu_exe_running(prefix: &str, exe_path: &str) -> bool {
    if prefix.is_empty() {
        return false;
    }
    let target_exe = exe_basename_lower(exe_path);
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let pid_dir = entry.path();
        let Ok(cmdline) = fs::read(pid_dir.join("cmdline")) else {
            continue;
        };
        if !cmdline_is_running_wine_game(&cmdline, &target_exe) {
            continue;
        }
        let Ok(environ) = fs::read(pid_dir.join("environ")) else {
            continue;
        };
        if environ_has_wineprefix(&environ, prefix) {
            return true;
        }
    }
    false
}

fn exe_basename_lower(raw: &str) -> String {
    raw.rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

pub(super) fn cmdline_is_running_wine_game(cmdline: &[u8], target_exe_lower: &str) -> bool {
    let mut tokens = cmdline
        .split(|&b| b == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part));
    let Some(first) = tokens.next() else {
        return false;
    };
    let first_base = exe_basename_lower(&first);
    let exe_name = if first_base.ends_with(".exe") {
        first_base
    } else if matches!(
        first_base.as_str(),
        "wine" | "wine64" | "wine-preloader" | "wine64-preloader"
    ) {
        let Some(second) = tokens.next() else {
            return false;
        };
        let second_base = exe_basename_lower(&second);
        if !second_base.ends_with(".exe") {
            return false;
        }
        second_base
    } else {
        return false;
    };

    if !target_exe_lower.is_empty() && exe_name == target_exe_lower {
        return true;
    }
    !WINE_SYSTEM_EXES.contains(&exe_name.as_str())
}

pub(super) fn environ_has_wineprefix(environ: &[u8], expected_prefix: &str) -> bool {
    let prefix_key = b"WINEPREFIX=";
    environ.split(|&b| b == 0).any(|entry| {
        entry
            .strip_prefix(prefix_key)
            .and_then(|val| std::str::from_utf8(val).ok())
            .map(|val| val == expected_prefix)
            .unwrap_or(false)
    })
}
