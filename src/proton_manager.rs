use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::model::Game;
use crate::proton::compatibility_dirs;
use crate::SYSTEM_PROTON;

pub struct Variant {
    pub id: &'static str,
    pub title: &'static str,
    pub api: &'static str,
}

#[derive(Clone)]
pub struct ReleaseRow {
    pub name: String,
    pub tag: String,
    pub url: String,
    pub installed: bool,
    pub prerelease: bool,
}

pub fn variants() -> &'static [Variant] {
    &[
        Variant {
            id: "cachyos",
            title: "Proton-CachyOS",
            api: "https://api.github.com/repos/CachyOS/proton-cachyos/releases",
        },
        Variant {
            id: "ge",
            title: "GE-Proton",
            api: "https://api.github.com/repos/GloriousEggroll/proton-ge-custom/releases",
        },
        Variant {
            id: "dw",
            title: "DW-Proton",
            api: "https://dawn.wine/api/v1/repos/dawn-winery/dwproton/releases",
        },
        Variant {
            id: "wineland",
            title: "Proton-Wineland",
            api: "https://api.github.com/repos/nanomatters/proton-cachyos/releases",
        },
    ]
}

pub fn list_releases(variant: &Variant) -> Result<Vec<ReleaseRow>, String> {
    let body = ureq::get(variant.api)
        .set("User-Agent", "Arcana")
        .set("Accept", "application/json")
        .call()
        .map_err(|error| format!("{error}"))?
        .into_string()
        .map_err(|error| format!("{error}"))?;
    let value: serde_json::Value =
        serde_json::from_str(&body).map_err(|error| format!("{error}"))?;
    let releases = value.as_array().ok_or("réponse inattendue")?;
    let installed = installed_names();
    let mut rows = Vec::new();
    for release in releases {
        let tag = release
            .get("tag_name")
            .and_then(|tag| tag.as_str())
            .unwrap_or("")
            .to_string();
        if tag.is_empty() || !tag_matches(variant.id, &tag) {
            continue;
        }
        let Some(url) = archive_url(variant.id, release) else {
            continue;
        };
        let name = folder_name(variant.id, &tag);
        let installed_here = installed
            .iter()
            .any(|item| release_installed(item, &name, &tag));
        let prerelease = release
            .get("prerelease")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
            || release
                .get("draft")
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
        rows.push(ReleaseRow {
            installed: installed_here,
            name,
            tag,
            url,
            prerelease,
        });
    }
    Ok(rows)
}

fn tag_matches(id: &str, tag: &str) -> bool {
    match id {
        "cachyos" => tag.starts_with("cachyos-"),
        "ge" => tag.starts_with("GE-Proton") && ge_is_new_enough(tag),
        "dw" => tag.starts_with("dwproton-"),
        "wineland" => tag.to_lowercase().contains("wineland"),
        _ => false,
    }
}

fn ge_is_new_enough(tag: &str) -> bool {
    let rest = tag.trim_start_matches("GE-Proton");
    let mut parts = rest.split('-');
    let major = parts.next().unwrap_or("0").parse::<u32>().unwrap_or(0);
    let minor = parts.next().unwrap_or("0").parse::<u32>().unwrap_or(0);
    (major, minor) >= (9, 1)
}

fn folder_name(id: &str, tag: &str) -> String {
    match id {
        "cachyos" => format!("Proton-CachyOS-{}", tag.trim_start_matches("cachyos-")),
        "ge" => tag.to_string(),
        "dw" => format!("DW-Proton-{}", tag.trim_start_matches("dwproton-")),
        "wineland" => {
            let rest = tag
                .trim_start_matches("cachyos-wineland-")
                .trim_start_matches("wineland-");
            format!("Proton-Wineland-{rest}")
        }
        _ => tag.to_string(),
    }
}

fn archive_url(id: &str, release: &serde_json::Value) -> Option<String> {
    let assets = release.get("assets")?.as_array()?;
    let tag = release
        .get("tag_name")
        .and_then(|tag| tag.as_str())
        .unwrap_or("");
    let mut best: Option<(i32, String)> = None;
    for asset in assets {
        let name = asset
            .get("name")
            .and_then(|name| name.as_str())
            .unwrap_or("");
        let url = asset
            .get("browser_download_url")
            .and_then(|url| url.as_str())
            .unwrap_or("");
        let Some(score) = asset_score(id, tag, name) else {
            continue;
        };
        if url.is_empty() {
            continue;
        }
        if best.as_ref().is_none_or(|(current, _)| score > *current) {
            best = Some((score, url.to_string()));
        }
    }
    best.map(|(_, url)| url)
}

fn foreign_arch(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("aarch64") || lower.contains("arm64") || lower.contains("armv")
}

fn asset_score(id: &str, tag: &str, name: &str) -> Option<i32> {
    if name.is_empty() || foreign_arch(name) {
        return None;
    }
    let archive = name.ends_with(".tar.gz") || name.ends_with(".tar.xz");
    if !archive {
        return None;
    }
    if id == "ge" {
        return Some(if name == format!("{tag}.tar.gz") {
            3
        } else if name == format!("{tag}.tar.xz") {
            2
        } else {
            1
        });
    }
    Some(if name.ends_with("x86_64.tar.xz") {
        3
    } else if name.ends_with("x86_64_v3.tar.xz") {
        1
    } else if name.to_ascii_lowercase().contains("x86_64") {
        2
    } else {
        return None;
    })
}

fn release_installed(folder: &str, name: &str, tag: &str) -> bool {
    if foreign_arch(folder) {
        return false;
    }
    folder.eq_ignore_ascii_case(name) || folder.eq_ignore_ascii_case(tag)
}

pub fn installed_names() -> Vec<String> {
    let mut names = Vec::new();
    for dir in compatibility_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.path().join("proton").is_file() {
                if let Some(name) = entry.file_name().to_str() {
                    names.push(name.to_string());
                }
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

pub enum InstallEvent {
    Download { received: u64, total: Option<u64> },
    Extract,
}

pub fn install_release(
    url: &str,
    name: &str,
    cancel: &AtomicBool,
    mut report: impl FnMut(InstallEvent),
) -> Result<(), String> {
    let dest = install_dir()?;
    std::fs::create_dir_all(&dest).map_err(|error| error.to_string())?;
    let tmp = std::env::temp_dir().join(format!("arcana-{name}.tar"));
    download(url, &tmp, cancel, |received, total| {
        report(InstallEvent::Download { received, total });
    })?;
    if cancel.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(&tmp);
        return Err("annulé".into());
    }
    report(InstallEvent::Extract);
    let status = std::process::Command::new("tar")
        .args(["-xf", &tmp.to_string_lossy(), "-C", &dest.to_string_lossy()])
        .status()
        .map_err(|error| format!("tar : {error}"))?;
    let _ = std::fs::remove_file(&tmp);
    if !status.success() {
        return Err("extraction impossible".into());
    }
    Ok(())
}

pub(crate) fn download(
    url: &str,
    dest: &Path,
    cancel: &AtomicBool,
    mut tick: impl FnMut(u64, Option<u64>),
) -> Result<(), String> {
    let response = ureq::get(url)
        .set("User-Agent", "Arcana")
        .call()
        .map_err(|error| format!("{error}"))?;
    let total = response
        .header("Content-Length")
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|total| *total > 0);
    let mut reader = response.into_reader();
    let mut file = std::fs::File::create(dest).map_err(|error| error.to_string())?;
    let mut received = 0u64;
    let mut last_mark = u64::MAX;
    let mut buf = [0u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("annulé".into());
        }
        let read = std::io::Read::read(&mut reader, &mut buf).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        std::io::Write::write_all(&mut file, &buf[..read]).map_err(|error| error.to_string())?;
        received += read as u64;
        let mark = progress_mark(received, total);
        if mark != last_mark {
            last_mark = mark;
            tick(received, total);
        }
    }
    tick(received, total);
    Ok(())
}

fn progress_mark(received: u64, total: Option<u64>) -> u64 {
    match total {
        Some(total) if total > 0 => received.saturating_mul(100) / total,
        _ => received / (1024 * 1024),
    }
}

fn install_dir() -> Result<PathBuf, String> {
    compatibility_dirs()
        .into_iter()
        .next()
        .ok_or_else(|| "dossier Proton introuvable".into())
}

pub fn refuse_delete(name: &str, default_proton: &str, games: &[Game]) -> Option<&'static str> {
    if name == SYSTEM_PROTON {
        return Some("system");
    }
    if name == default_proton {
        return Some("default");
    }
    if games.iter().any(|game| game.proton == name) {
        return Some("game");
    }
    None
}

pub fn delete_installed(name: &str, tag: &str) -> Result<(), String> {
    let mut removed = false;
    for dir in compatibility_dirs() {
        for candidate in [name, tag] {
            if candidate.is_empty() {
                continue;
            }
            let path = dir.join(candidate);
            if path.is_dir() {
                std::fs::remove_dir_all(&path).map_err(|error| error.to_string())?;
                removed = true;
            }
        }
    }
    if removed {
        Ok(())
    } else {
        Err("version introuvable".into())
    }
}

pub fn cancel_flag() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AliasPlan {
    UseExisting,
    Download,
    Missing,
}

pub enum AliasStop {
    Missing,
    Cancelled,
}

pub fn find_installed_alias(name: &str) -> Option<PathBuf> {
    if let Ok(root) = install_dir() {
        let primary = root.join(name);
        if primary.is_dir() {
            return Some(primary);
        }
    }
    for dir in compatibility_dirs() {
        let candidate = dir.join(name);
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

pub fn normalize_version(raw: &str) -> String {
    let mut text = raw.trim();
    if let Some(rest) = text.strip_prefix('v') {
        text = rest;
    }
    text.replace("GE-Proton", "")
        .replace("cachyos-wineland-", "")
        .replace("wineland-", "")
        .replace("cachyos-", "")
        .replace("dwproton-", "")
        .replace("DW-Proton-", "")
        .trim_end_matches('+')
        .trim_matches('-')
        .to_string()
}

pub fn same_version(installed: &str, tag: &str) -> bool {
    normalize_version(installed) == normalize_version(tag)
}

pub fn read_proton_version(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("version")).ok()?;
    let (_, version) = text.trim().split_once(char::is_whitespace)?;
    let version = version.trim();
    if version.is_empty() {
        None
    } else {
        Some(version.to_string())
    }
}

pub fn compatibilitytool_vdf(display_name: &str) -> String {
    format!(
        "\"compatibilitytools\"\n{{\n  \"compat_tools\"\n  {{\n    \"{display_name}\"\n    {{\n      \"install_path\" \".\"\n      \"display_name\" \"{display_name}\"\n      \"from_oslist\"  \"windows\"\n      \"to_oslist\"    \"linux\"\n    }}\n  }}\n}}\n"
    )
}

pub(crate) fn alias_plan(
    refresh: bool,
    primary_exists: bool,
    installed: Option<&str>,
    latest: Option<&str>,
    found: bool,
) -> AliasPlan {
    let present = primary_exists || found;
    if !refresh && present {
        return AliasPlan::UseExisting;
    }
    if latest.is_none() {
        return if present {
            AliasPlan::UseExisting
        } else {
            AliasPlan::Missing
        };
    }
    if refresh && primary_exists {
        if let (Some(installed), Some(latest)) = (installed, latest) {
            if same_version(installed, latest) {
                return AliasPlan::UseExisting;
            }
        }
    }
    AliasPlan::Download
}

pub fn ensure_alias(
    name: &str,
    refresh: bool,
    cancel: &AtomicBool,
    report: impl FnMut(InstallEvent),
) -> Result<PathBuf, AliasStop> {
    let Some(alias) = crate::proton::alias_by_name(name) else {
        return Err(AliasStop::Missing);
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(AliasStop::Cancelled);
    }
    let found = find_installed_alias(alias.name);
    if !refresh && found.is_some() {
        return found.ok_or(AliasStop::Missing);
    }
    let root = install_dir().map_err(|_| AliasStop::Missing)?;
    let primary = root.join(alias.name);
    let primary_exists = primary.is_dir();
    let installed = if primary_exists {
        read_proton_version(&primary)
    } else {
        None
    };
    let latest = latest_alias_release(alias.id);
    let latest_tag = latest.as_ref().map(|row| row.tag.as_str());
    match alias_plan(
        refresh,
        primary_exists,
        installed.as_deref(),
        latest_tag,
        found.is_some(),
    ) {
        AliasPlan::UseExisting => found.ok_or(AliasStop::Missing),
        AliasPlan::Missing => Err(AliasStop::Missing),
        AliasPlan::Download => {
            let Some(row) = latest else {
                return found.ok_or(AliasStop::Missing);
            };
            match install_alias(&row.url, alias.id, alias.name, cancel, report) {
                Ok(()) => Ok(primary),
                Err(error) if error == "annulé" => Err(AliasStop::Cancelled),
                Err(_) => found.ok_or(AliasStop::Missing),
            }
        }
    }
}

pub(crate) fn first_stable(rows: &[ReleaseRow]) -> Option<&ReleaseRow> {
    rows.iter().find(|row| !row.prerelease)
}

fn latest_alias_release(id: &str) -> Option<ReleaseRow> {
    let variant = variants().iter().find(|variant| variant.id == id)?;
    let rows = list_releases(variant).ok()?;
    let tag = first_stable(&rows)?.tag.clone();
    rows.into_iter().find(|row| row.tag == tag)
}

fn install_alias(
    url: &str,
    id: &str,
    name: &str,
    cancel: &AtomicBool,
    mut report: impl FnMut(InstallEvent),
) -> Result<(), String> {
    let root = install_dir()?;
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let staging = root.join(format!("__arcana_tmp_{id}"));
    if staging.exists() {
        std::fs::remove_dir_all(&staging).map_err(|error| error.to_string())?;
    }
    std::fs::create_dir_all(&staging).map_err(|error| error.to_string())?;
    let archive = std::env::temp_dir().join(format!("arcana-alias-{id}.tar"));
    let downloaded = download(url, &archive, cancel, |received, total| {
        report(InstallEvent::Download { received, total });
    });
    if let Err(error) = downloaded {
        let _ = std::fs::remove_dir_all(&staging);
        let _ = std::fs::remove_file(&archive);
        return Err(error);
    }
    if cancel.load(Ordering::Relaxed) {
        let _ = std::fs::remove_dir_all(&staging);
        let _ = std::fs::remove_file(&archive);
        return Err("annulé".into());
    }
    report(InstallEvent::Extract);
    let extracted = extract_alias(&archive, &staging);
    let _ = std::fs::remove_file(&archive);
    let extracted = match extracted {
        Ok(path) => path,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(error);
        }
    };
    if let Err(error) = std::fs::write(
        extracted.join("compatibilitytool.vdf"),
        compatibilitytool_vdf(name),
    ) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error.to_string());
    }
    let dest = root.join(name);
    let backup = root.join(format!("__arcana_old_{id}"));
    if dest.exists() {
        let _ = std::fs::remove_dir_all(&backup);
        if let Err(error) = std::fs::rename(&dest, &backup) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(error.to_string());
        }
    }
    if let Err(error) = std::fs::rename(&extracted, &dest) {
        let _ = std::fs::rename(&backup, &dest);
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error.to_string());
    }
    let _ = std::fs::remove_dir_all(&backup);
    let _ = std::fs::remove_dir_all(&staging);
    Ok(())
}

fn extract_alias(archive: &Path, staging: &Path) -> Result<PathBuf, String> {
    let status = std::process::Command::new("tar")
        .args([
            "-xf",
            &archive.to_string_lossy(),
            "-C",
            &staging.to_string_lossy(),
        ])
        .status()
        .map_err(|error| format!("tar : {error}"))?;
    if !status.success() {
        return Err("extraction impossible".into());
    }
    let mut dirs = Vec::new();
    for entry in std::fs::read_dir(staging).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        if entry.path().is_dir() {
            dirs.push(entry.path());
        }
    }
    if let Some(found) = dirs.iter().find(|dir| dir.join("proton").is_file()) {
        return Ok(found.clone());
    }
    if dirs.len() == 1 {
        return Ok(dirs.remove(0));
    }
    Err("archive inattendue".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_skips_aarch64_and_prefers_the_plain_x86_build() {
        let ge = serde_json::json!({
            "tag_name": "GE-Proton11-14",
            "assets": [
                {"name": "GE-Proton11-14-aarch64.tar.xz", "browser_download_url": "https://example/arm"},
                {"name": "GE-Proton11-14.tar.gz", "browser_download_url": "https://example/x86"}
            ]
        });
        assert_eq!(
            archive_url("ge", &ge).as_deref(),
            Some("https://example/x86")
        );
        let cachy = serde_json::json!({
            "tag_name": "cachyos-10.0-1",
            "assets": [
                {"name": "proton-cachyos-aarch64.tar.xz", "browser_download_url": "https://example/arm"},
                {"name": "proton-cachyos-x86_64_v3.tar.xz", "browser_download_url": "https://example/v3"},
                {"name": "proton-cachyos-x86_64.tar.xz", "browser_download_url": "https://example/x86"}
            ]
        });
        assert_eq!(
            archive_url("cachyos", &cachy).as_deref(),
            Some("https://example/x86")
        );
        assert!(release_installed(
            "GE-Proton11-14",
            "GE-Proton11-14",
            "GE-Proton11-14"
        ));
        assert!(!release_installed(
            "GE-Proton11-14-aarch64",
            "GE-Proton11-14",
            "GE-Proton11-14"
        ));
    }

    #[test]
    fn progress_steps_by_percent_or_megabyte() {
        assert_eq!(progress_mark(50, Some(200)), 25);
        assert_eq!(progress_mark(3 * 1024 * 1024, None), 3);
    }

    #[test]
    fn display_names_follow_faugus() {
        assert_eq!(
            folder_name("cachyos", "cachyos-10.0-1"),
            "Proton-CachyOS-10.0-1"
        );
        assert_eq!(folder_name("ge", "GE-Proton9-20"), "GE-Proton9-20");
        assert!(!ge_is_new_enough("GE-Proton8-1"));
        assert!(ge_is_new_enough("GE-Proton9-1"));
    }

    #[test]
    fn refuses_a_proton_assigned_to_a_game() {
        let game = crate::model::Game {
            id: "demo".into(),
            title: "Demo".into(),
            kind: crate::model::GameKind::Umu,
            path: "demo.exe".into(),
            prefix: "/tmp/demo".into(),
            proton: "GE-Proton9-20".into(),
            umu_game_id: String::new(),
            launch_arguments: String::new(),
            game_arguments: String::new(),
            pre_launch: String::new(),
            gamemode: false,
            mangohud: false,
            gamescope: false,
            hidden: false,
            favorite: false,
            categories: Vec::new(),
            cover: String::new(),
            banner: String::new(),
            icon: String::new(),
            logo: String::new(),
            cover_mode: Default::default(),
            banner_mode: Default::default(),
            logo_mode: Default::default(),
            genres: Vec::new(),
            release_year: String::new(),
            screenshots: Vec::new(),
            trailers: Vec::new(),
            trailers_checked: false,
            playtime_seconds: 0,
            last_session_seconds: 0,
            last_played: String::new(),
            runtime: String::new(),
        };
        assert_eq!(
            refuse_delete("GE-Proton9-20", "Proton-CachyOS Latest", &[game]),
            Some("game")
        );
        assert_eq!(refuse_delete(crate::SYSTEM_PROTON, "", &[]), Some("system"));
    }

    #[test]
    fn latest_alias_keeps_an_existing_copy_when_the_check_fails() {
        assert_eq!(normalize_version("cachyos-10.0-1"), "10.0-1");
        assert_eq!(normalize_version("GE-Proton10-1"), "10-1");
        assert_eq!(normalize_version("cachyos-wineland-9"), "9");
        assert_eq!(normalize_version("dwproton-10"), "10");
        assert_eq!(normalize_version("vGE-Proton10-1+"), "10-1");
        let root = std::env::temp_dir().join(format!("arcana-ver-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("version"), "1700000000 GE-Proton10-1\n").unwrap();
        let installed = read_proton_version(&root).unwrap();
        assert!(same_version(&installed, "GE-Proton10-1"));
        assert_eq!(
            alias_plan(true, true, Some(&installed), Some("GE-Proton10-1"), true),
            AliasPlan::UseExisting
        );
        assert_eq!(
            alias_plan(true, true, Some(&installed), None, true),
            AliasPlan::UseExisting
        );
        assert_eq!(
            alias_plan(false, false, None, None, false),
            AliasPlan::Missing
        );
        assert_eq!(
            alias_plan(true, true, Some("10-1"), Some("GE-Proton10-2"), true),
            AliasPlan::Download
        );
        let vdf = compatibilitytool_vdf("Proton-CachyOS Latest");
        assert!(vdf.contains("\"display_name\" \"Proton-CachyOS Latest\""));
        assert!(vdf.contains("\"install_path\" \".\""));
        let rows = vec![
            ReleaseRow {
                name: "Proton-CachyOS-11.0-nightly".into(),
                tag: "cachyos-11.0-nightly".into(),
                url: "https://example/nightly".into(),
                installed: false,
                prerelease: true,
            },
            ReleaseRow {
                name: "Proton-CachyOS-11.0-20261015-slr".into(),
                tag: "cachyos-11.0-20261015-slr".into(),
                url: "https://example/stable".into(),
                installed: false,
                prerelease: false,
            },
        ];
        assert_eq!(
            first_stable(&rows).unwrap().tag,
            "cachyos-11.0-20261015-slr"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
