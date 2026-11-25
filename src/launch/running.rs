use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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

pub fn steam_game_is_running(app_id: &str) -> bool {
    #[cfg(unix)]
    {
        if !app_id.bytes().all(|byte| byte.is_ascii_digit()) || app_id.is_empty() {
            return false;
        }
        let tokens = [
            format!("SteamAppId={app_id}"),
            format!("SteamGameId={app_id}"),
            format!("STEAM_COMPAT_APP_ID={app_id}"),
        ];
        let Ok(entries) = fs::read_dir("/proc") else {
            return false;
        };
        for entry in entries.flatten() {
            if proc_pid(&entry.file_name()).is_none() {
                continue;
            }
            let pid_dir = entry.path();
            let Some((name, _)) = proc_name_ppid(&pid_dir) else {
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
            let has_app = tokens
                .iter()
                .any(|token| environ_has_marker(&environ, token.as_bytes()));
            if !has_app {
                continue;
            }
            // Shader pre-caching also runs a Proton .exe with this app id, from the
            // shared compatdata/0 prefix, before Steam's real `SteamLaunch` line.
            if !process_has_steam_launch(&pid_dir, app_id) {
                continue;
            }
            return true;
        }
        false
    }
    #[cfg(not(unix))]
    {
        let _ = app_id;
        false
    }
}

pub fn steam_game_is_showing(app_id: &str) -> bool {
    #[cfg(unix)]
    {
        let pids = steam_window_pids(app_id);
        if pids.is_empty() {
            return false;
        }
        visible_windows().iter().any(|window| {
            window.width >= 640 && window.height >= 360 && pids.contains(&window.pid)
        })
    }
    #[cfg(not(unix))]
    {
        let _ = app_id;
        false
    }
}

fn steam_window_pids(app_id: &str) -> Vec<u32> {
    if !app_id.bytes().all(|byte| byte.is_ascii_digit()) || app_id.is_empty() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut pids = Vec::new();
    for entry in entries.flatten() {
        let Some(pid) = proc_pid(&entry.file_name()) else {
            continue;
        };
        if pid <= 1 {
            continue;
        }
        let pid_dir = entry.path();
        let Some((name, _)) = proc_name_ppid(&pid_dir) else {
            continue;
        };
        if ignores_launch_window(&name) {
            continue;
        }
        if process_has_steam_launch(&pid_dir, app_id) {
            pids.push(pid as u32);
        }
    }
    pids
}

fn ignores_launch_window(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    is_steam_bootstrap(&name)
        || name == "gameoverlayui"
        || name.starts_with("d3ddriverquery")
        || name.starts_with("explorer.exe")
        || name.starts_with("wineboot")
        || name.starts_with("iscriptevaluato")
}

struct VisibleWindow {
    pid: u32,
    width: u32,
    height: u32,
}

fn visible_windows() -> Vec<VisibleWindow> {
    let mut windows = Vec::new();
    if let Some(text) = command_stdout(
        "kdotool",
        &[
            "search",
            "--name",
            ".*",
            "getwindowpid",
            "%@",
            "getwindowname",
            "%@",
            "getwindowgeometry",
            "%@",
        ],
    ) {
        windows.extend(parse_kdotool_dump(&text));
    }
    windows.extend(x11_windows());
    windows
}

fn parse_kdotool_dump(text: &str) -> Vec<VisibleWindow> {
    let lines: Vec<&str> = text.lines().collect();
    let count = lines
        .iter()
        .filter(|line| line.starts_with("Window {"))
        .count();
    if count == 0 || lines.len() < count * 2 + count * 3 {
        return Vec::new();
    }
    let geometry_at = count * 2;
    let mut windows = Vec::new();
    for index in 0..count {
        let Some(pid) = lines[index].trim().parse::<u32>().ok() else {
            continue;
        };
        let Some(line) = lines.get(geometry_at + index * 3 + 2) else {
            continue;
        };
        let Some((width, height)) = parse_geometry_line(line) else {
            continue;
        };
        windows.push(VisibleWindow {
            pid,
            width,
            height,
        });
    }
    windows
}

fn parse_geometry_line(line: &str) -> Option<(u32, u32)> {
    let rest = line.trim().strip_prefix("Geometry:")?.trim();
    let (width, height) = rest.split_once('x')?;
    let width: f64 = width.trim().parse().ok()?;
    let height: f64 = height.trim().parse().ok()?;
    if !width.is_finite() || !height.is_finite() || width < 1.0 || height < 1.0 {
        return None;
    }
    Some((width.round() as u32, height.round() as u32))
}

fn x11_windows() -> Vec<VisibleWindow> {
    let Some(list) = command_stdout("xprop", &["-root", "_NET_CLIENT_LIST"]) else {
        return Vec::new();
    };
    let mut windows = Vec::new();
    for token in list.split_whitespace() {
        let id = token.trim_end_matches(',');
        if !id.starts_with("0x") {
            continue;
        }
        let Some(pid_text) = command_stdout("xdotool", &["getwindowpid", id]) else {
            continue;
        };
        let Ok(pid) = pid_text.trim().parse::<u32>() else {
            continue;
        };
        if let Some(state) = command_stdout("xprop", &["-id", id, "WM_STATE"]) {
            if state.contains("Iconic") {
                continue;
            }
        }
        let Some(geometry) = command_stdout("xdotool", &["getwindowgeometry", id]) else {
            continue;
        };
        let Some((width, height)) = geometry.lines().find_map(parse_geometry_line) else {
            continue;
        };
        windows.push(VisibleWindow {
            pid,
            width,
            height,
        });
    }
    windows
}

fn command_stdout(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if output.stdout.is_empty() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

fn marker_is_usable(game_id: &str) -> bool {
    !game_id.is_empty() && !game_id.contains('\0')
}

fn arcana_id_token(game_id: &str) -> Vec<u8> {
    let mut token = b"ARCANAID=".to_vec();
    token.extend_from_slice(game_id.as_bytes());
    token
}

fn environ_has_marker(environ: &[u8], token: &[u8]) -> bool {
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

fn is_steam_bootstrap(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(
        name.as_str(),
        "sh"
            | "bash"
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

fn cmdline_mentions_steam_launch(cmdline: &[u8], app_id: &str) -> bool {
    let text = String::from_utf8_lossy(cmdline);
    if !text.contains("SteamLaunch") {
        return false;
    }
    let needle = format!("AppId={app_id}");
    let bytes = text.as_bytes();
    let mut start = 0;
    while let Some(rel) = text[start..].find(&needle) {
        let after = start + rel + needle.len();
        match bytes.get(after) {
            Some(byte) if byte.is_ascii_digit() => {}
            _ => return true,
        }
        start = after;
    }
    false
}

fn process_has_steam_launch(pid_dir: &Path, app_id: &str) -> bool {
    let mut dir = pid_dir.to_path_buf();
    for _ in 0..24 {
        if let Ok(cmdline) = fs::read(dir.join("cmdline")) {
            if cmdline_mentions_steam_launch(&cmdline, app_id) {
                return true;
            }
        }
        let Some((_, ppid)) = proc_name_ppid(&dir) else {
            return false;
        };
        if ppid <= 1 {
            return false;
        }
        let parent = PathBuf::from(format!("/proc/{ppid}"));
        if parent == dir {
            return false;
        }
        dir = parent;
    }
    false
}

fn environ_is_shader_job(environ: &[u8]) -> bool {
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

fn cmdline_is_running_steam_game(cmdline: &[u8]) -> bool {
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

fn cmdline_is_running_wine_game(cmdline: &[u8], target_exe_lower: &str) -> bool {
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

fn environ_has_wineprefix(environ: &[u8], expected_prefix: &str) -> bool {
    let prefix_key = b"WINEPREFIX=";
    environ.split(|&b| b == 0).any(|entry| {
        entry
            .strip_prefix(prefix_key)
            .and_then(|val| std::str::from_utf8(val).ok())
            .map(|val| val == expected_prefix)
            .unwrap_or(false)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::process::CommandExt;
    use std::time::{Duration, Instant};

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
        let mut marked = Command::new("sleep")
            .arg("30")
            .env("ARCANAID", &marker)
            .spawn()
            .expect("spawn marked sleep");
        let mut other = Command::new("sleep")
            .arg("30")
            .env("ARCANAID", format!("{marker}-other"))
            .spawn()
            .expect("spawn other sleep");
        let _keep_marked = KillChild(marked.id());
        let _keep_other = KillChild(other.id());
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

    #[cfg(unix)]
    #[test]
    fn steam_game_is_running_sees_only_that_app() {
        let shader = Command::new("sleep")
            .arg("40")
            .env("SteamGameId", "12200")
            .env(
                "STEAM_COMPAT_DATA_PATH",
                "/home/player/.local/share/Steam/steamapps/compatdata/0",
            )
            .spawn()
            .expect("spawn shader job");
        let _keep_shader = KillChild(shader.id());
        let shader_visible = wait_until(Duration::from_secs(2), || {
            spawned_process_has_env(shader.id(), "SteamGameId=12200")
        });
        assert!(shader_visible, "shader job was not visible in /proc");
        assert!(
            !steam_game_is_running("12200"),
            "a shader pre-cache process must not dismiss the loader"
        );

        let game = spawn_steam_launch("12200");
        let other = spawn_steam_launch("122001");
        let _keep_game = KillChild(game.id());
        let _keep_other = KillChild(other.id());

        assert!(
            wait_until(Duration::from_secs(2), || steam_game_is_running("12200")),
            "the game process was not visible"
        );
        assert!(steam_game_is_running("122001"));
        assert!(!steam_game_is_running("1220"));
    }

    #[cfg(unix)]
    fn spawn_steam_launch(app_id: &str) -> std::process::Child {
        let script = "import os, subprocess, time\nsubprocess.Popen(['/bin/sleep', '40'], env={**os.environ, 'SteamGameId': os.environ['GAME_ID']})\ntime.sleep(40)\n";
        let mut cmd = Command::new("bash");
        cmd.process_group(0)
            .env("GAME_ID", app_id)
            .args([
                "-c",
                "exec -a reaper python3 -c \"$1\" SteamLaunch \"AppId=$GAME_ID\"",
                "bash",
                script,
            ]);
        cmd.spawn().expect("spawn steam launch")
    }

    #[cfg(unix)]
    struct KillChild(u32);

    #[cfg(unix)]
    impl Drop for KillChild {
        fn drop(&mut self) {
            unsafe {
                let _ = libc::killpg(self.0 as i32, libc::SIGKILL);
                let _ = libc::kill(self.0 as i32, libc::SIGKILL);
            }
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
