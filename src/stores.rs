use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use crate::import::new_client_game;
use crate::launch::{spawn, stop_process_group, CommandPlan};
use crate::model::{slugify, Game};
use crate::paths;

// Copié de Faugus launcher.py : LAUNCHER_EXE_PATHS et download_launcher.
// Faugus ne pose pas de GAMEID sur l'installeur ; l'entrée garde umu_game_id habituel.

#[derive(Clone, Copy)]
pub struct StoreClient {
    pub id: &'static str,
    pub title: &'static str,
    pub url: &'static str,
    pub file_name: &'static str,
    pub exe: &'static str,
    pub launch_arguments: &'static str,
    pub opens_window: bool,
    wayland_off: bool,
    writecopy: bool,
    kind: InstallKind,
}

#[derive(Clone, Copy)]
enum InstallKind {
    Exe(&'static [&'static str]),
    Msi,
}

const CLIENTS: &[StoreClient] = &[
    StoreClient {
        id: "amazon",
        title: "Amazon Games",
        url: "https://download.amazongames.com/AmazonGamesSetup.exe",
        file_name: "AmazonGamesSetup.exe",
        exe: "drive_c/users/steamuser/AppData/Local/Amazon Games/App/Amazon Games.exe",
        launch_arguments: "PROTON_ENABLE_WAYLAND=0",
        opens_window: true,
        wayland_off: true,
        writecopy: false,
        kind: InstallKind::Exe(&[]),
    },
    StoreClient {
        id: "battle",
        title: "Battle.net",
        url: "https://downloader.battle.net/download/getInstaller?os=win&installer=Battle.net-Setup.exe",
        file_name: "Battle.net-Setup.exe",
        exe: "drive_c/Program Files (x86)/Battle.net/Battle.net.exe",
        launch_arguments: "WINE_SIMULATE_WRITECOPY=1\nPROTON_ENABLE_WAYLAND=0",
        opens_window: true,
        wayland_off: true,
        writecopy: true,
        kind: InstallKind::Exe(&[
            "--installpath=C:\\Program Files (x86)\\Battle.net",
            "--lang=enUS",
        ]),
    },
    StoreClient {
        id: "ea",
        title: "EA App",
        url: "https://origin-a.akamaihd.net/EA-Desktop-Client-Download/installer-releases/EAappInstaller.exe",
        file_name: "EAappInstaller.exe",
        exe: "drive_c/Program Files/Electronic Arts/EA Desktop/EA Desktop/EALauncher.exe",
        launch_arguments: "PROTON_ENABLE_WAYLAND=0",
        opens_window: false,
        wayland_off: true,
        writecopy: false,
        kind: InstallKind::Exe(&["/S"]),
    },
    StoreClient {
        id: "epic",
        title: "Epic Games",
        url: "https://launcher-public-service-prod06.ol.epicgames.com/launcher/api/installer/download/EpicGamesLauncherInstaller.msi",
        file_name: "EpicGamesLauncherInstaller.msi",
        exe: "drive_c/Program Files/Epic Games/Launcher/Portal/Binaries/Win64/EpicGamesLauncher.exe",
        launch_arguments: "PROTON_ENABLE_WAYLAND=0",
        opens_window: true,
        wayland_off: true,
        writecopy: false,
        kind: InstallKind::Msi,
    },
    StoreClient {
        id: "gog",
        title: "GOG Galaxy",
        url: "https://content-system.gog.com/open_link/download?path=/open/galaxy/client/setup_galaxy_2.0.94.27.exe",
        file_name: "setup_galaxy_2.0.94.27.exe",
        exe: "drive_c/Program Files/GOG Galaxy/GalaxyClient.exe",
        launch_arguments: "",
        opens_window: false,
        wayland_off: false,
        writecopy: false,
        kind: InstallKind::Exe(&["/VERYSILENT", "/NORESTART", "/SUPPRESSMSGBOXES"]),
    },
    StoreClient {
        id: "rockstar",
        title: "Rockstar Launcher",
        url: "https://gamedownloads.rockstargames.com/public/installer/Rockstar-Games-Launcher.exe",
        file_name: "Rockstar-Games-Launcher.exe",
        exe: "drive_c/Program Files/Rockstar Games/Launcher/Launcher.exe",
        launch_arguments: "PROTON_ENABLE_WAYLAND=0",
        opens_window: true,
        wayland_off: true,
        writecopy: false,
        kind: InstallKind::Exe(&[]),
    },
    StoreClient {
        id: "ubisoft",
        title: "Ubisoft Connect",
        url: "https://static3.cdn.ubi.com/orbit/launcher_installer/UbisoftConnectInstaller.exe",
        file_name: "UbisoftConnectInstaller.exe",
        exe: "drive_c/Program Files (x86)/Ubisoft/Ubisoft Game Launcher/UbisoftConnect.exe",
        launch_arguments: "PROTON_ENABLE_WAYLAND=0",
        opens_window: false,
        wayland_off: true,
        writecopy: false,
        kind: InstallKind::Exe(&["/S"]),
    },
    StoreClient {
        id: "wargaming",
        title: "Wargaming Game Center",
        url: "https://redirect.wargaming.net/WGC/Wargaming_Game_Center_Install_NA.exe",
        file_name: "wargaming_game_center_install_na_dgp3m1ci2u7l.exe",
        exe: "drive_c/ProgramData/Wargaming.net/GameCenter/wgc.exe",
        launch_arguments: "",
        opens_window: true,
        wayland_off: false,
        writecopy: false,
        kind: InstallKind::Exe(&["/SILENT"]),
    },
];

pub fn clients() -> &'static [StoreClient] {
    CLIENTS
}

pub fn client_at(index: usize) -> Option<&'static StoreClient> {
    CLIENTS.get(index)
}

pub fn client_id(id: &str) -> Option<&'static StoreClient> {
    CLIENTS.iter().find(|client| client.id == id)
}

pub fn client_taken(games: &[Game], client: &StoreClient) -> bool {
    let needle = client.exe.replace('\\', "/");
    let id = slugify(client.title);
    games
        .iter()
        .any(|game| game.id == id || game.path.replace('\\', "/").ends_with(needle.as_str()))
}

pub fn client_exe(prefix: &Path, client: &StoreClient) -> PathBuf {
    prefix.join(client.exe)
}

pub fn adopt_client(
    client: &StoreClient,
    title: &str,
    prefix: &Path,
    existing: &std::collections::HashSet<String>,
) -> Option<Game> {
    if client.id == "ea" {
        settle_ea(prefix);
    }
    let exe = client_exe(prefix, client);
    if !exe.is_file() {
        return None;
    }
    Some(new_client_game(
        client.title,
        title,
        &exe,
        prefix,
        client.launch_arguments,
        existing,
    ))
}

pub fn discard_prefix(prefix: &Path) {
    if prefix.components().count() < 3 {
        return;
    }
    let _ = std::fs::remove_dir_all(prefix);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallStop {
    Cancelled,
    Download,
    Failed,
}

pub fn fetch_installer(
    client: &StoreClient,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<PathBuf, InstallStop> {
    if cancel.load(Ordering::SeqCst) {
        return Err(InstallStop::Cancelled);
    }
    let temp = installer_dir(client);
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).map_err(|_| InstallStop::Download)?;
    let archive = temp.join(client.file_name);
    if let Err(stop) = download(client.url, &archive, cancel, &mut progress) {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(stop);
    }
    if cancel.load(Ordering::SeqCst) {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(InstallStop::Cancelled);
    }
    Ok(archive)
}

pub fn discard_installer(client: &StoreClient) {
    let _ = std::fs::remove_dir_all(installer_dir(client));
}

pub fn launch_installer(
    client: &StoreClient,
    prefix: &Path,
    proton: &Path,
    umu: &Path,
    installer: &Path,
    refresh: bool,
    cancel: &AtomicBool,
    pgid: &Mutex<Option<i32>>,
) -> Result<(), InstallStop> {
    if cancel.load(Ordering::SeqCst) {
        discard_installer(client);
        return Err(InstallStop::Cancelled);
    }
    let plan = install_plan(client, prefix, proton, umu, installer, refresh);
    let spawned = match spawn(&plan) {
        Ok(spawned) => spawned,
        Err(_) => {
            discard_installer(client);
            return Err(InstallStop::Failed);
        }
    };
    if let Ok(mut slot) = pgid.lock() {
        *slot = spawned.pgid;
    }
    if cancel.load(Ordering::SeqCst) {
        stop_process_group(spawned.pgid, None);
    }
    let mut child = spawned.child;
    let _ = child.wait();
    discard_installer(client);
    if cancel.load(Ordering::SeqCst) {
        Err(InstallStop::Cancelled)
    } else {
        Ok(())
    }
}

fn installer_dir(client: &StoreClient) -> PathBuf {
    paths::installers_dir().join(client.id)
}

fn install_plan(
    client: &StoreClient,
    prefix: &Path,
    proton: &Path,
    umu: &Path,
    installer: &Path,
    refresh: bool,
) -> CommandPlan {
    let mut env = vec![
        ("WINEPREFIX".into(), prefix.to_string_lossy().into_owned()),
        ("PROTONPATH".into(), proton.to_string_lossy().into_owned()),
        (
            "PROTON_EAC_RUNTIME".into(),
            paths::eac_dir().to_string_lossy().into_owned(),
        ),
        (
            "PROTON_BATTLEYE_RUNTIME".into(),
            paths::be_dir().to_string_lossy().into_owned(),
        ),
        ("UMU_USE_STEAM".into(), "1".into()),
        ("UMU_CONTAINER_NSENTER".into(), "1".into()),
    ];
    if !refresh {
        env.push(("UMU_RUNTIME_UPDATE".into(), "0".into()));
    }
    if client.wayland_off {
        env.push(("PROTON_ENABLE_WAYLAND".into(), "0".into()));
    }
    if client.writecopy {
        env.push(("WINE_SIMULATE_WRITECOPY".into(), "1".into()));
    }
    let mut argv = vec![umu.to_string_lossy().into_owned()];
    match client.kind {
        InstallKind::Msi => {
            argv.push("msiexec".into());
            argv.push("/i".into());
            argv.push(installer.to_string_lossy().into_owned());
            argv.push("/passive".into());
        }
        InstallKind::Exe(args) => {
            argv.push(installer.to_string_lossy().into_owned());
            argv.extend(args.iter().map(|arg| (*arg).to_string()));
        }
    }
    CommandPlan {
        env,
        argv,
        pre_launch: None,
        cwd: None,
        tracks_session: true,
        log_path: None,
    }
}

fn download(
    url: &str,
    dest: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<(), InstallStop> {
    let response = ureq::get(url)
        .timeout(Duration::from_secs(180))
        .set("User-Agent", "arcana")
        .call()
        .map_err(|_| InstallStop::Download)?;
    let total = response
        .header("Content-Length")
        .and_then(|value| value.parse().ok());
    let mut reader = response.into_reader();
    let mut file = std::fs::File::create(dest).map_err(|_| InstallStop::Download)?;
    let mut buf = [0u8; 64 * 1024];
    let mut received = 0u64;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(InstallStop::Cancelled);
        }
        let read = reader.read(&mut buf).map_err(|_| InstallStop::Download)?;
        if read == 0 {
            break;
        }
        file.write_all(&buf[..read])
            .map_err(|_| InstallStop::Download)?;
        received += read as u64;
        progress(received, total);
    }
    Ok(())
}

fn version_key(name: &str) -> Vec<u32> {
    name.split(|ch: char| !ch.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect()
}

fn settle_ea(prefix: &Path) {
    let base = prefix.join("drive_c/Program Files/Electronic Arts/EA Desktop");
    let target = base.join("EA Desktop");
    let entries = match std::fs::read_dir(&base) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    let mut versions = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name == "EA Desktop" || !entry.path().is_dir() {
            continue;
        }
        if name.chars().next().is_some_and(|ch| ch.is_ascii_digit()) {
            versions.push(name.to_string());
        }
    }
    versions.sort_by(|left, right| version_key(left).cmp(&version_key(right)));
    let Some(latest) = versions.last() else {
        return;
    };
    let inner = base.join(latest).join("EA Desktop");
    if !inner.is_dir() {
        return;
    }
    let _ = copy_tree(&inner, &target);
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &dest)?;
        } else {
            std::fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::{new_client_game, new_steam_game, steam_taken};
    use std::collections::HashSet;

    #[test]
    fn refuses_a_steam_app_and_a_store_client_already_present() {
        let steam = new_steam_game("Dota 2", "570", &HashSet::new());
        assert!(steam_taken(&[steam.clone()], "570"));
        assert!(!steam_taken(&[steam], "730"));

        let client = client_id("battle").unwrap();
        let prefix = PathBuf::from("/home/player/Games/Arcana/battlenet");
        let game = new_client_game(
            client.title,
            client.title,
            &client_exe(&prefix, client),
            &prefix,
            client.launch_arguments,
            &HashSet::new(),
        );
        assert!(client_taken(&[game], client));
        assert!(!client_taken(&[], client));
        assert!(client_id("battle").unwrap().opens_window);
        assert!(client_id("amazon").unwrap().opens_window);
        assert!(client_id("epic").unwrap().opens_window);
        assert!(!client_id("ea").unwrap().opens_window);
        assert!(!client_id("gog").unwrap().opens_window);
        assert!(!client_id("ubisoft").unwrap().opens_window);
        let rockstar = client_id("rockstar").unwrap();
        assert!(rockstar.opens_window);
        assert_eq!(
            rockstar.exe,
            "drive_c/Program Files/Rockstar Games/Launcher/Launcher.exe"
        );
        let wargaming = client_id("wargaming").unwrap();
        assert!(wargaming.opens_window);
        assert_eq!(
            wargaming.exe,
            "drive_c/ProgramData/Wargaming.net/GameCenter/wgc.exe"
        );
        let ids: Vec<_> = clients().iter().map(|client| client.id).collect();
        assert_eq!(
            ids,
            vec![
                "amazon",
                "battle",
                "ea",
                "epic",
                "gog",
                "rockstar",
                "ubisoft",
                "wargaming",
            ]
        );
        assert_eq!(
            installer_dir(client),
            paths::data_dir().join("installers").join("battle")
        );
    }

    #[test]
    fn missing_client_exe_adds_nothing_and_drops_the_prefix() {
        let root = std::env::temp_dir().join(format!("arcana-client-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let prefix = root.join("Games").join("Arcana").join("battlenet");
        std::fs::create_dir_all(&prefix).unwrap();
        std::fs::write(prefix.join("partial"), b"x").unwrap();
        let client = client_id("battle").unwrap();
        assert!(adopt_client(client, "Battle.net", &prefix, &HashSet::new()).is_none());
        discard_prefix(&prefix);
        assert!(!prefix.exists());

        std::fs::create_dir_all(client_exe(&prefix, client).parent().unwrap()).unwrap();
        std::fs::write(client_exe(&prefix, client), b"exe").unwrap();
        let game = adopt_client(client, "Battle.net", &prefix, &HashSet::new()).unwrap();
        assert_eq!(game.path, client_exe(&prefix, client).to_string_lossy());
        assert_eq!(game.kind, crate::model::GameKind::Umu);
        assert!(game.proton.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
