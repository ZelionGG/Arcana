#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::model::{split_words, Game, GameKind};

#[derive(Debug, Clone)]
pub struct ToolPaths {
    pub umu: PathBuf,
    pub steam: PathBuf,
    pub gamemoderun: Option<PathBuf>,
    pub mangohud: Option<PathBuf>,
    pub gamescope: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandPlan {
    pub env: Vec<(String, String)>,
    pub argv: Vec<String>,
    pub pre_launch: Option<String>,
    pub cwd: Option<PathBuf>,
    pub tracks_session: bool,
    pub log_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefixTool {
    Winecfg,
    Winetricks,
}

#[derive(Debug, Clone)]
pub struct LaunchDefaults {
    pub wayland: bool,
    pub wow64: bool,
    pub umu_auto_update: bool,
    pub gpu_env: Vec<(String, String)>,
    pub global_env: Vec<(String, String)>,
    pub verbose_logs: bool,
    pub log_dir: Option<PathBuf>,
}

impl Default for LaunchDefaults {
    fn default() -> Self {
        Self {
            wayland: false,
            wow64: false,
            umu_auto_update: true,
            gpu_env: Vec::new(),
            global_env: Vec::new(),
            verbose_logs: false,
            log_dir: None,
        }
    }
}

pub fn plan_game(
    game: &Game,
    proton_path: Option<&Path>,
    tools: &ToolPaths,
) -> Result<CommandPlan, String> {
    plan_game_with(game, proton_path, tools, &LaunchDefaults::default())
}

pub fn plan_game_with(
    game: &Game,
    proton_path: Option<&Path>,
    tools: &ToolPaths,
    defaults: &LaunchDefaults,
) -> Result<CommandPlan, String> {
    if game.kind == GameKind::Steam {
        return Ok(steam_plan(game, tools));
    }
    if game.kind == GameKind::Epic {
        return Ok(epic_plan(game));
    }
    if game.kind == GameKind::Native {
        return Ok(native_plan(game, tools, defaults));
    }
    let proton_path = proton_path.ok_or_else(|| format!("Proton introuvable : {}", game.proton))?;
    Ok(umu_plan(game, proton_path, tools, None, defaults))
}

pub fn plan_tool(
    game: &Game,
    proton_path: &Path,
    tools: &ToolPaths,
    tool: PrefixTool,
) -> CommandPlan {
    plan_tool_with(game, proton_path, tools, tool, &LaunchDefaults::default())
}

pub fn plan_tool_with(
    game: &Game,
    proton_path: &Path,
    tools: &ToolPaths,
    tool: PrefixTool,
    defaults: &LaunchDefaults,
) -> CommandPlan {
    umu_plan(game, proton_path, tools, Some(tool), defaults)
}

fn epic_plan(game: &Game) -> CommandPlan {
    let launcher = crate::epic::is_launcher(&game.path);
    let uri = if launcher {
        crate::epic::LAUNCHER_OPEN_URI.to_string()
    } else {
        crate::epic::launch_uri(&game.path)
    };
    CommandPlan {
        env: Vec::new(),
        argv: vec!["xdg-open".into(), uri],
        pre_launch: None,
        cwd: None,
        tracks_session: !launcher,
        log_path: None,
    }
}

fn steam_plan(game: &Game, tools: &ToolPaths) -> CommandPlan {
    let mut env = Vec::new();
    if !game.id.is_empty() && !game.id.contains('\0') {
        push_env(&mut env, "ARCANAID", &game.id);
    }
    CommandPlan {
        env,
        argv: vec![
            tools.steam.to_string_lossy().into_owned(),
            "-nobigpicture".into(),
            "-nochatui".into(),
            "-nofriendsui".into(),
            "-silent".into(),
            "-applaunch".into(),
            game.path.clone(),
        ],
        pre_launch: None,
        cwd: None,
        tracks_session: true,
        log_path: None,
    }
}

fn push_wrappers(argv: &mut Vec<String>, game: &Game, tools: &ToolPaths) {
    if game.gamemode {
        if let Some(path) = &tools.gamemoderun {
            argv.push(path.to_string_lossy().into_owned());
        }
    }
    if game.gamescope {
        if let Some(path) = &tools.gamescope {
            argv.push(path.to_string_lossy().into_owned());
            argv.push("--".into());
        }
    }
    if game.mangohud {
        if let Some(path) = &tools.mangohud {
            argv.push(path.to_string_lossy().into_owned());
        }
    }
}

fn native_plan(game: &Game, tools: &ToolPaths, defaults: &LaunchDefaults) -> CommandPlan {
    let direct = game.linux_direct();
    let mut env = Vec::new();
    if !game.id.is_empty() && !game.id.contains('\0') {
        push_env(&mut env, "ARCANAID", &game.id);
    }
    for (key, value) in &defaults.gpu_env {
        push_env(&mut env, key, value);
    }
    for (key, value) in &defaults.global_env {
        push_env(&mut env, key, value);
    }
    for (key, value) in env_assignments(&game.launch_arguments) {
        push_env(&mut env, &key, &value);
    }
    if !direct {
        let runtime = game.linux_runtime().unwrap_or("umu-steamrt4");
        push_env(&mut env, "PROTONPATH", runtime);
        if !defaults.umu_auto_update {
            push_env(&mut env, "UMU_RUNTIME_UPDATE", "0");
        }
        push_env(&mut env, "UMU_USE_STEAM", "1");
        push_env(&mut env, "UMU_CONTAINER_NSENTER", "1");
    }
    let mut argv = Vec::new();
    push_wrappers(&mut argv, game, tools);
    if !direct {
        argv.push(tools.umu.to_string_lossy().into_owned());
    }
    argv.push(game.path.clone());
    argv.extend(split_words(&game.game_arguments));
    let pre_launch = if game.pre_launch.trim().is_empty() {
        None
    } else {
        Some(game.pre_launch.trim().to_string())
    };
    CommandPlan {
        env,
        argv,
        pre_launch,
        cwd: Path::new(&game.path).parent().map(Path::to_path_buf),
        tracks_session: true,
        log_path: plan_log_path(game, defaults),
    }
}

fn umu_plan(
    game: &Game,
    proton_path: &Path,
    tools: &ToolPaths,
    tool: Option<PrefixTool>,
    defaults: &LaunchDefaults,
) -> CommandPlan {
    let mut env = Vec::new();
    push_env(&mut env, "WINEPREFIX", &game.prefix);
    push_env(&mut env, "PROTONPATH", &proton_path.to_string_lossy());
    push_env(
        &mut env,
        "PROTON_EAC_RUNTIME",
        &crate::paths::eac_dir().to_string_lossy(),
    );
    push_env(
        &mut env,
        "PROTON_BATTLEYE_RUNTIME",
        &crate::paths::be_dir().to_string_lossy(),
    );
    match tool {
        Some(PrefixTool::Winetricks) => {
            push_env(&mut env, "GAMEID", "winetricks-gui");
            push_env(&mut env, "STORE", "none");
        }
        _ => push_env(&mut env, "GAMEID", &game.umu_game_id),
    }
    if defaults.wayland {
        push_env(&mut env, "PROTON_ENABLE_WAYLAND", "1");
    }
    if defaults.wow64 {
        push_env(&mut env, "PROTON_USE_WOW64", "1");
    }
    if !defaults.umu_auto_update {
        push_env(&mut env, "UMU_RUNTIME_UPDATE", "0");
    }
    for (key, value) in &defaults.gpu_env {
        push_env(&mut env, key, value);
    }
    for (key, value) in &defaults.global_env {
        push_env(&mut env, key, value);
    }
    if defaults.verbose_logs {
        push_env(&mut env, "UMU_LOG", "1");
        push_env(&mut env, "PROTON_LOG", "1");
        if let Some(dir) = &defaults.log_dir {
            let name = if game.id.is_empty() {
                "default"
            } else {
                &game.id
            };
            push_env(
                &mut env,
                "PROTON_LOG_DIR",
                &dir.join(name).to_string_lossy(),
            );
        }
    }
    push_env(&mut env, "UMU_USE_STEAM", "1");
    push_env(&mut env, "UMU_CONTAINER_NSENTER", "1");

    if tool.is_none() {
        for (key, value) in env_assignments(&game.launch_arguments) {
            push_env(&mut env, &key, &value);
        }
    }

    let mut argv = Vec::new();
    if tool.is_none() {
        push_wrappers(&mut argv, game, tools);
    }
    argv.push(tools.umu.to_string_lossy().into_owned());
    match tool {
        Some(PrefixTool::Winecfg) => argv.push("winecfg".into()),
        Some(PrefixTool::Winetricks) => argv.push(String::new()),
        None => {
            argv.push(game.path.clone());
            argv.extend(split_words(&game.game_arguments));
        }
    }

    let pre_launch = if tool.is_none() && !game.pre_launch.trim().is_empty() {
        Some(game.pre_launch.trim().to_string())
    } else {
        None
    };
    let cwd = if tool.is_none() {
        Path::new(&game.path).parent().map(Path::to_path_buf)
    } else {
        None
    };

    CommandPlan {
        env,
        argv,
        pre_launch,
        cwd,
        tracks_session: tool.is_none(),
        log_path: plan_log_path(game, defaults),
    }
}

fn plan_log_path(game: &Game, defaults: &LaunchDefaults) -> Option<PathBuf> {
    defaults
        .log_dir
        .as_deref()
        .map(|dir| game_log_path(game, dir))
}

pub fn game_log_path(game: &Game, dir: &Path) -> PathBuf {
    let name = if game.id.is_empty() {
        "default"
    } else {
        &game.id
    };
    dir.join(format!("{name}.log"))
}

pub struct SpawnedProcess {
    pub child: std::process::Child,
    pub pgid: Option<i32>,
    pub pre_pgid: Option<i32>,
}

pub fn spawn(plan: &CommandPlan) -> Result<SpawnedProcess, String> {
    let mut pre_pgid = None;
    if let Some(command) = &plan.pre_launch {
        let mut pre_cmd = Command::new("sh");
        pre_cmd.arg("-c").arg(command);
        #[cfg(unix)]
        if plan.tracks_session {
            pre_cmd.process_group(0);
        }
        if let Ok(mut child) = pre_cmd.spawn() {
            #[cfg(unix)]
            if plan.tracks_session {
                pre_pgid = Some(child.id() as i32);
            }
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
    let program = plan
        .argv
        .first()
        .cloned()
        .ok_or_else(|| "commande vide".to_string())?;
    let mut command = Command::new(program);
    command.args(plan.argv.iter().skip(1));
    for (key, value) in &plan.env {
        command.env(key, value);
    }
    if let Some(cwd) = &plan.cwd {
        if cwd.is_dir() {
            command.current_dir(cwd);
        }
    }
    #[cfg(unix)]
    if plan.tracks_session {
        command.process_group(0);
    }
    if let Some(path) = &plan.log_path {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut file) = std::fs::File::create(path) {
            use std::io::Write;
            let _ = writeln!(file, "arcana {}", plan.argv.join(" "));
            for (key, value) in &plan.env {
                let _ = writeln!(file, "{key}={value}");
            }
            let _ = writeln!(file, "---");
            if let Ok(err_file) = file.try_clone() {
                command.stdout(file);
                command.stderr(err_file);
            }
        }
    }
    let child = command.spawn().map_err(|error| {
        format!(
            "impossible de lancer {} : {error}",
            plan.argv.first().unwrap_or(&String::new())
        )
    })?;
    #[cfg(unix)]
    let pgid = plan.tracks_session.then(|| child.id() as i32);
    #[cfg(not(unix))]
    let pgid = None;

    Ok(SpawnedProcess {
        child,
        pgid,
        pre_pgid,
    })
}

pub fn stop_process_group(pgid: Option<i32>, pre_pgid: Option<i32>) {
    #[cfg(unix)]
    {
        let targets: Vec<i32> = [pre_pgid, pgid]
            .into_iter()
            .flatten()
            .filter(|&id| id > 1)
            .collect();
        if targets.is_empty() {
            return;
        }
        for &id in &targets {
            unsafe {
                let _ = libc::killpg(id, libc::SIGTERM);
            }
        }
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < deadline {
                let any_alive = targets
                    .iter()
                    .any(|&id| unsafe { libc::killpg(id, 0) == 0 });
                if !any_alive {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            for &id in &targets {
                unsafe {
                    let _ = libc::killpg(id, libc::SIGKILL);
                }
            }
        });
    }
}

fn push_env(env: &mut Vec<(String, String)>, key: &str, value: &str) {
    if let Some((_, existing)) = env.iter_mut().find(|(name, _)| name == key) {
        *existing = value.to_string();
    } else {
        env.push((key.to_string(), value.to_string()));
    }
}

pub fn parse_env_lines(arguments: &str) -> Vec<(String, String)> {
    env_assignments(arguments)
}

fn env_assignments(arguments: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for line in arguments.lines() {
        for token in split_words(line) {
            let Some((key, value)) = token.split_once('=') else {
                continue;
            };
            if is_env_name(key) {
                found.push((key.to_string(), value.to_string()));
            }
        }
    }
    found
}

fn is_env_name(key: &str) -> bool {
    let mut chars = key.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {
            chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        }
        _ => false,
    }
}

pub fn env_value<'a>(plan: &'a CommandPlan, key: &str) -> Option<&'a str> {
    plan.env
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{umu_game_id, Game, GameKind};

    fn tools() -> ToolPaths {
        ToolPaths {
            umu: PathBuf::from("/usr/bin/umu-run"),
            steam: PathBuf::from("steam"),
            gamemoderun: Some(PathBuf::from("/usr/bin/gamemoderun")),
            mangohud: Some(PathBuf::from("/usr/bin/mangohud")),
            gamescope: Some(PathBuf::from("/usr/bin/gamescope")),
        }
    }

    fn umu_game() -> Game {
        Game {
            id: "example-game".into(),
            title: "Example".into(),
            kind: GameKind::Umu,
            path: "/games/Example/Example.exe".into(),
            prefix: "/home/player/Faugus/example-game".into(),
            proton: "Proton-CachyOS Latest".into(),
            runtime: String::new(),
            umu_game_id: umu_game_id("example-game"),
            launch_arguments: String::new(),
            game_arguments: String::new(),
            pre_launch: String::new(),
            gamemode: false,
            mangohud: false,
            gamescope: false,
            hidden: false,
            favorite: false,
            categories: vec![],
            cover: String::new(),
            banner: String::new(),
            icon: String::new(),
            logo: String::new(),
            cover_mode: crate::model::ArtMode::Auto,
            banner_mode: crate::model::ArtMode::Auto,
            logo_mode: crate::model::ArtMode::Auto,
            genres: vec![],
            release_year: String::new(),
            screenshots: vec![],
            trailers: vec![],
            trailers_checked: false,
            playtime_seconds: 90,
            last_session_seconds: 0,
            last_played: String::new(),
        }
    }

    #[test]
    fn plain_umu_matches_faugus_shape() {
        let game = umu_game();
        let proton = Path::new("/protons/Proton-CachyOS Latest");
        let plan = plan_game(&game, Some(proton), &tools()).unwrap();
        assert_eq!(
            plan.argv,
            vec![
                "/usr/bin/umu-run".to_string(),
                "/games/Example/Example.exe".into()
            ]
        );
        assert_eq!(
            env_value(&plan, "WINEPREFIX"),
            Some("/home/player/Faugus/example-game")
        );
        assert_eq!(
            env_value(&plan, "PROTONPATH"),
            Some("/protons/Proton-CachyOS Latest")
        );
        assert_eq!(env_value(&plan, "GAMEID"), Some("umu-faugus9f8d4bb1"));
        assert_eq!(env_value(&plan, "PROTON_ENABLE_WAYLAND"), None);
        assert_eq!(env_value(&plan, "PROTON_USE_WOW64"), None);
        assert_eq!(env_value(&plan, "UMU_USE_STEAM"), Some("1"));
        assert_eq!(env_value(&plan, "UMU_CONTAINER_NSENTER"), Some("1"));
        assert!(plan.tracks_session);
        assert_eq!(plan.cwd.as_deref(), Some(Path::new("/games/Example")));
    }

    #[test]
    fn wrappers_follow_gamemode_gamescope_mangohud() {
        let mut game = umu_game();
        game.gamemode = true;
        game.gamescope = true;
        game.mangohud = true;
        let plan = plan_game(&game, Some(Path::new("/proton")), &tools()).unwrap();
        assert_eq!(
            plan.argv,
            vec![
                "/usr/bin/gamemoderun",
                "/usr/bin/gamescope",
                "--",
                "/usr/bin/mangohud",
                "/usr/bin/umu-run",
                "/games/Example/Example.exe",
            ]
        );
    }

    #[test]
    fn missing_wrapper_is_skipped() {
        let mut game = umu_game();
        game.gamemode = true;
        let mut paths = tools();
        paths.gamemoderun = None;
        let plan = plan_game(&game, Some(Path::new("/proton")), &paths).unwrap();
        assert_eq!(plan.argv[0], "/usr/bin/umu-run");
    }

    #[test]
    fn launch_flags_follow_the_settings() {
        let game = umu_game();
        let defaults = LaunchDefaults {
            wayland: true,
            wow64: true,
            umu_auto_update: false,
            global_env: vec![("DXVK_HUD".into(), "fps".into())],
            ..LaunchDefaults::default()
        };
        let plan = plan_game_with(&game, Some(Path::new("/proton")), &tools(), &defaults).unwrap();
        assert_eq!(env_value(&plan, "PROTON_ENABLE_WAYLAND"), Some("1"));
        assert_eq!(env_value(&plan, "PROTON_USE_WOW64"), Some("1"));
        assert_eq!(env_value(&plan, "UMU_RUNTIME_UPDATE"), Some("0"));
        assert_eq!(env_value(&plan, "DXVK_HUD"), Some("fps"));
        assert!(plan.log_path.is_none());
    }

    #[test]
    fn launch_arguments_override_wayland() {
        let mut game = umu_game();
        game.launch_arguments =
            "WINE_SIMULATE_WRITECOPY=1\nPROTON_ENABLE_WAYLAND=0\nWINEDLLOVERRIDES=locationapi=d"
                .into();
        let plan = plan_game(&game, Some(Path::new("/proton")), &tools()).unwrap();
        assert_eq!(env_value(&plan, "PROTON_ENABLE_WAYLAND"), Some("0"));
        assert_eq!(env_value(&plan, "WINE_SIMULATE_WRITECOPY"), Some("1"));
        assert_eq!(env_value(&plan, "WINEDLLOVERRIDES"), Some("locationapi=d"));
    }

    #[test]
    fn pre_launch_is_kept() {
        let mut game = umu_game();
        game.pre_launch = "echo ready".into();
        let plan = plan_game(&game, Some(Path::new("/proton")), &tools()).unwrap();
        assert_eq!(plan.pre_launch.as_deref(), Some("echo ready"));
    }

    #[test]
    fn epic_opens_the_launcher_protocol() {
        let mut game = umu_game();
        game.kind = GameKind::Epic;
        game.path = "ns:cat:art".into();
        let plan = plan_game(&game, None, &tools()).unwrap();
        assert_eq!(
            plan.argv,
            vec![
                "xdg-open".to_string(),
                crate::epic::launch_uri("ns:cat:art"),
            ]
        );
        assert!(plan.tracks_session);
        assert!(plan.env.is_empty());
    }

    #[test]
    fn epic_launcher_opens_the_root_protocol_without_a_session() {
        let mut game = umu_game();
        game.kind = GameKind::Epic;
        game.path = crate::epic::LAUNCHER_ID.into();
        let plan = plan_game(&game, None, &tools()).unwrap();
        assert_eq!(
            plan.argv,
            vec![
                "xdg-open".to_string(),
                crate::epic::LAUNCHER_OPEN_URI.to_string(),
            ]
        );
        assert!(!plan.tracks_session);
    }

    #[test]
    fn steam_uses_the_faugus_applaunch_line() {
        let mut game = umu_game();
        game.kind = GameKind::Steam;
        game.path = "12200".into();
        let plan = plan_game(&game, None, &tools()).unwrap();
        assert_eq!(
            plan.argv,
            vec![
                "steam",
                "-nobigpicture",
                "-nochatui",
                "-nofriendsui",
                "-silent",
                "-applaunch",
                "12200",
            ]
        );
        assert_eq!(env_value(&plan, "ARCANAID"), Some("example-game"));
        assert!(plan.tracks_session);
    }

    #[test]
    fn winecfg_and_winetricks_use_the_same_prefix() {
        let game = umu_game();
        let proton = Path::new("/protons/GE");
        let winecfg = plan_tool(&game, proton, &tools(), PrefixTool::Winecfg);
        assert_eq!(winecfg.argv, vec!["/usr/bin/umu-run", "winecfg"]);
        assert_eq!(
            env_value(&winecfg, "WINEPREFIX"),
            Some(game.prefix.as_str())
        );
        assert!(!winecfg.tracks_session);

        let winetricks = plan_tool(&game, proton, &tools(), PrefixTool::Winetricks);
        assert_eq!(winetricks.argv, vec!["/usr/bin/umu-run", ""]);
        assert_eq!(env_value(&winetricks, "GAMEID"), Some("winetricks-gui"));
        assert_eq!(env_value(&winetricks, "STORE"), Some("none"));
        assert_eq!(env_value(&winetricks, "PROTONPATH"), Some("/protons/GE"));
    }

    #[test]
    fn linux_game_runs_directly_or_inside_a_steam_runtime() {
        let mut game = umu_game();
        game.kind = GameKind::Native;
        game.runtime = "disable-runtime".into();
        game.gamemode = true;
        game.gamescope = true;
        let direct = plan_game(&game, None, &tools()).unwrap();
        assert_eq!(
            direct.argv,
            vec![
                "/usr/bin/gamemoderun",
                "/usr/bin/gamescope",
                "--",
                "/games/Example/Example.exe",
            ]
        );
        assert!(env_value(&direct, "PROTONPATH").is_none());
        assert!(env_value(&direct, "WINEPREFIX").is_none());

        game.runtime = "umu-steamrt4".into();
        game.gamemode = false;
        game.gamescope = false;
        let runtime = plan_game(&game, None, &tools()).unwrap();
        assert_eq!(
            runtime.argv,
            vec!["/usr/bin/umu-run", "/games/Example/Example.exe"]
        );
        assert_eq!(env_value(&runtime, "PROTONPATH"), Some("umu-steamrt4"));
        assert!(env_value(&runtime, "WINEPREFIX").is_none());
    }

    #[test]
    fn native_plan_writes_the_same_log_as_proton() {
        let mut game = umu_game();
        game.kind = GameKind::Native;
        game.runtime = "disable-runtime".into();
        let defaults = LaunchDefaults {
            log_dir: Some(PathBuf::from("/tmp/arcana-logs")),
            ..LaunchDefaults::default()
        };
        let host = plan_game_with(&game, None, &tools(), &defaults).unwrap();
        assert_eq!(
            host.log_path.as_deref(),
            Some(Path::new("/tmp/arcana-logs/example-game.log"))
        );

        game.runtime = "umu-steamrt4".into();
        let runtime = plan_game_with(&game, None, &tools(), &defaults).unwrap();
        assert_eq!(
            runtime.log_path.as_deref(),
            Some(Path::new("/tmp/arcana-logs/example-game.log"))
        );
    }

    #[test]
    fn game_arguments_follow_the_binary() {
        let mut game = umu_game();
        game.kind = GameKind::Native;
        game.runtime = "disable-runtime".into();
        game.game_arguments = "play".into();
        let plan = plan_game(&game, None, &tools()).unwrap();
        assert_eq!(
            plan.argv,
            vec!["/games/Example/Example.exe".to_string(), "play".into()]
        );
    }

    #[test]
    fn launch_arguments_stay_on_the_environment() {
        let mut game = umu_game();
        game.kind = GameKind::Native;
        game.runtime = "disable-runtime".into();
        game.launch_arguments = "DXVK_HUD=fps play".into();
        let plan = plan_game(&game, None, &tools()).unwrap();
        assert_eq!(plan.argv, vec!["/games/Example/Example.exe".to_string()]);
        assert_eq!(env_value(&plan, "DXVK_HUD"), Some("fps"));
    }

    #[test]
    fn winecfg_and_winetricks_share_each_prefix() {
        let proton = Path::new("/protons/GE");
        let mut default_prefix = umu_game();
        default_prefix.prefix = "/home/player/Arcana/default".into();
        default_prefix.id = "default".into();
        let mut game = umu_game();
        game.prefix = "/home/player/Faugus/example-game".into();
        for host in [&default_prefix, &game] {
            let winecfg = plan_tool(host, proton, &tools(), PrefixTool::Winecfg);
            let winetricks = plan_tool(host, proton, &tools(), PrefixTool::Winetricks);
            assert_eq!(
                env_value(&winecfg, "WINEPREFIX"),
                Some(host.prefix.as_str())
            );
            assert_eq!(
                env_value(&winetricks, "WINEPREFIX"),
                env_value(&winecfg, "WINEPREFIX")
            );
            assert_eq!(env_value(&winecfg, "PROTONPATH"), Some("/protons/GE"));
            assert_eq!(env_value(&winetricks, "PROTONPATH"), Some("/protons/GE"));
            assert!(!winecfg.tracks_session);
            assert!(!winetricks.tracks_session);
        }
    }

    #[cfg(unix)]
    #[test]
    fn stop_process_group_terminates_spawned_tree() {
        let plan = CommandPlan {
            env: Vec::new(),
            argv: vec!["sh".into(), "-c".into(), "sleep 30 & wait".into()],
            pre_launch: None,
            cwd: None,
            log_path: None,
            tracks_session: true,
        };
        let mut spawned = spawn(&plan).expect("spawn sh");
        assert!(spawned.pgid.is_some());
        stop_process_group(spawned.pgid, spawned.pre_pgid);
        let status = spawned.child.wait().expect("wait child");
        assert!(!status.success());
    }
}
