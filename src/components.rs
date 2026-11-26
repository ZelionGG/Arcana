use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::paths;
use crate::proton_manager;

pub enum ComponentStop {
    Cancelled,
}

pub enum ComponentEvent {
    Download {
        label: &'static str,
        received: u64,
        total: Option<u64>,
    },
    Extract {
        label: &'static str,
    },
}

enum Step {
    Cancelled,
    Failed,
}

pub fn ensure_components(
    refresh: bool,
    runtimes: bool,
    cancel: &AtomicBool,
    mut report: impl FnMut(ComponentEvent),
) -> Result<Option<PathBuf>, ComponentStop> {
    if cancel.load(Ordering::Relaxed) {
        return Err(ComponentStop::Cancelled);
    }
    let bundled = paths::umu_bin();
    let runtimes_ready = paths::eac_dir().is_dir() && paths::be_dir().is_dir();
    if refresh || !bundled.is_file() {
        if let Err(Step::Cancelled) = refresh_umu(cancel, &mut report) {
            return Err(ComponentStop::Cancelled);
        }
    }
    if runtimes && (refresh || !runtimes_ready) {
        if let Err(Step::Cancelled) = refresh_runtimes(cancel, &mut report) {
            return Err(ComponentStop::Cancelled);
        }
    }
    if paths::umu_bin().is_file() {
        Ok(Some(paths::umu_bin()))
    } else {
        Ok(paths::which("umu-run"))
    }
}

fn refresh_umu(cancel: &AtomicBool, report: &mut impl FnMut(ComponentEvent)) -> Result<(), Step> {
    let tag = latest_umu_tag()?;
    let bin = paths::umu_bin();
    if bin.is_file() && version_is(&paths::umu_version_file(), &tag) {
        return Ok(());
    }
    if let Some(parent) = bin.parent() {
        std::fs::create_dir_all(parent).map_err(|_| Step::Failed)?;
    }
    let archive = std::env::temp_dir().join("arcana-umu-run");
    let url = format!("https://github.com/Faugus/umu-launcher/releases/download/{tag}/umu-run");
    if let Err(error) = proton_manager::download(&url, &archive, cancel, |received, total| {
        report(ComponentEvent::Download {
            label: "umu-run",
            received,
            total,
        });
    }) {
        let _ = std::fs::remove_file(&archive);
        return map_download(error);
    }
    if cancel.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(&archive);
        return Err(Step::Cancelled);
    }
    if std::fs::rename(&archive, &bin).is_err() {
        let copied = std::fs::copy(&archive, &bin);
        let _ = std::fs::remove_file(&archive);
        if copied.is_err() {
            return Err(Step::Failed);
        }
    }
    make_executable(&bin);
    let _ = std::fs::write(paths::umu_version_file(), format!("{tag}\n"));
    Ok(())
}

fn refresh_runtimes(
    cancel: &AtomicBool,
    report: &mut impl FnMut(ComponentEvent),
) -> Result<(), Step> {
    let tag = latest_component_tag()?;
    if paths::eac_dir().is_dir()
        && paths::be_dir().is_dir()
        && version_is(&paths::components_version_file(), &tag)
    {
        return Ok(());
    }
    let be = std::env::temp_dir().join("arcana-be.tar.gz");
    let eac = std::env::temp_dir().join("arcana-eac.tar.gz");
    let be_url = format!("https://github.com/Faugus/components/releases/download/{tag}/be.tar.gz");
    let eac_url =
        format!("https://github.com/Faugus/components/releases/download/{tag}/eac.tar.gz");
    if let Err(error) = proton_manager::download(&be_url, &be, cancel, |received, total| {
        report(ComponentEvent::Download {
            label: "BattlEye",
            received,
            total,
        });
    }) {
        let _ = std::fs::remove_file(&be);
        return map_download(error);
    }
    if let Err(error) = proton_manager::download(&eac_url, &eac, cancel, |received, total| {
        report(ComponentEvent::Download {
            label: "Easy Anti-Cheat",
            received,
            total,
        });
    }) {
        let _ = std::fs::remove_file(&be);
        let _ = std::fs::remove_file(&eac);
        return map_download(error);
    }
    if cancel.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(&be);
        let _ = std::fs::remove_file(&eac);
        return Err(Step::Cancelled);
    }
    report(ComponentEvent::Extract {
        label: "Easy Anti-Cheat",
    });
    let dest = paths::components_dir();
    let staging = paths::data_dir().join("components-new");
    if staging.exists() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    if std::fs::create_dir_all(&staging).is_err() {
        let _ = std::fs::remove_file(&be);
        let _ = std::fs::remove_file(&eac);
        return Err(Step::Failed);
    }
    let unpacked = unpack(&be, &staging).and_then(|_| unpack(&eac, &staging));
    let _ = std::fs::remove_file(&be);
    let _ = std::fs::remove_file(&eac);
    if unpacked.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(Step::Failed);
    }
    let _ = std::fs::write(staging.join("version.txt"), format!("{tag}\n"));
    let backup = paths::data_dir().join("components-old");
    if backup.exists() {
        let _ = std::fs::remove_dir_all(&backup);
    }
    let saved = if dest.exists() {
        std::fs::rename(&dest, &backup).is_ok()
    } else {
        false
    };
    if std::fs::rename(&staging, &dest).is_err() {
        if saved {
            let _ = std::fs::rename(&backup, &dest);
        }
        let _ = std::fs::remove_dir_all(&staging);
        return Err(Step::Failed);
    }
    if saved {
        let _ = std::fs::remove_dir_all(&backup);
    }
    Ok(())
}

fn map_download(error: String) -> Result<(), Step> {
    if error == "annulé" {
        Err(Step::Cancelled)
    } else {
        Err(Step::Failed)
    }
}

fn version_is(path: &Path, tag: &str) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .is_some_and(|text| text.trim() == tag)
}

fn latest_umu_tag() -> Result<String, Step> {
    let value = github_json("https://api.github.com/repos/Faugus/umu-launcher/releases")?;
    value
        .as_array()
        .and_then(|releases| releases.first())
        .and_then(|release| release.get("tag_name"))
        .and_then(|tag| tag.as_str())
        .filter(|tag| !tag.is_empty())
        .map(str::to_string)
        .ok_or(Step::Failed)
}

fn latest_component_tag() -> Result<String, Step> {
    let value = github_json("https://api.github.com/repos/Faugus/components/releases/latest")?;
    value
        .get("tag_name")
        .and_then(|tag| tag.as_str())
        .filter(|tag| !tag.is_empty())
        .map(str::to_string)
        .ok_or(Step::Failed)
}

fn github_json(url: &str) -> Result<serde_json::Value, Step> {
    let body = ureq::get(url)
        .set("User-Agent", "Arcana")
        .set("Accept", "application/json")
        .call()
        .map_err(|_| Step::Failed)?
        .into_string()
        .map_err(|_| Step::Failed)?;
    serde_json::from_str(&body).map_err(|_| Step::Failed)
}

fn unpack(archive: &Path, dest: &Path) -> Result<(), ()> {
    let status = std::process::Command::new("tar")
        .args([
            "-xf",
            &archive.to_string_lossy(),
            "-C",
            &dest.to_string_lossy(),
        ])
        .status()
        .map_err(|_| ())?;
    if status.success() {
        Ok(())
    } else {
        Err(())
    }
}

fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path) {
            let mut perms = meta.permissions();
            perms.set_mode(perms.mode() | 0o755);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}
