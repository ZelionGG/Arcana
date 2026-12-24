use crate::{app_state::open_external, now_unix, paths, MainWindow};
use semver::Version;
use serde::{Deserialize, Serialize};
use slint::ComponentHandle;
use std::{fs, path::Path, time::Duration};

#[derive(Default, Deserialize, Serialize)]
struct Cache {
    attempted: u64,
    latest: Option<String>,
}

impl Cache {
    fn due(&self, now: u64) -> bool {
        self.attempted == 0 || now < self.attempted || now - self.attempted >= 86400
    }
}

fn stable(tag: &str) -> Option<Version> {
    let v = Version::parse(tag.strip_prefix('v')?).ok()?;
    (v.pre.is_empty() && v.build.is_empty()).then_some(v)
}

fn fetch_latest() -> Option<String> {
    ureq::get("https://api.github.com/repos/ZelionGG/Arcana/releases/latest")
        .set("User-Agent", "Arcana")
        .timeout(Duration::from_secs(10))
        .call()
        .ok()?
        .into_string()
        .ok()
}

fn release_tag(body: &str) -> Option<String> {
    let release: serde_json::Value = serde_json::from_str(body).ok()?;
    if release["prerelease"] != false || release["draft"] != false {
        return None;
    }
    let tag = release["tag_name"].as_str()?;
    stable(tag)?;
    Some(tag.to_owned())
}

struct CheckResult {
    offer: Option<Version>,
    verified: bool,
}

fn refresh(
    path: &Path,
    now: u64,
    manual: bool,
    installed: &Version,
    fetch: impl FnOnce() -> Option<String>,
) -> CheckResult {
    let mut cache: Cache = fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut verified = false;
    if manual || cache.due(now) {
        cache.attempted = now;
        if let Some(tag) = fetch().and_then(|body| release_tag(&body)) {
            cache.latest = Some(tag);
            verified = true;
        }
        if let Ok(bytes) = serde_json::to_vec(&cache) {
            let _ = fs::write(path, bytes);
        }
    }
    CheckResult {
        offer: cache
            .latest
            .as_deref()
            .and_then(stable)
            .filter(|v| v > installed),
        verified,
    }
}

fn check(ui: &MainWindow, manual: bool) {
    if ui.get_update_busy() {
        return;
    }
    ui.set_update_busy(true);
    ui.set_update_failed(false);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let path = paths::data_dir().join("update-check.json");
        let installed = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        let result = refresh(&path, now_unix(), manual, &installed, fetch_latest);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_update_checked(result.verified);
            ui.set_update_version(
                result
                    .offer
                    .map(|v| v.to_string())
                    .unwrap_or_default()
                    .into(),
            );
            ui.set_update_failed(manual && !result.verified);
            ui.set_update_busy(false);
        });
    });
}

fn remember_version(path: &Path, version: &str) {
    if let Err(error) = fs::write(path, version) {
        eprintln!("arcana: could not save the changelog version: {error}");
    }
}

fn pending_for(path: &Path, installed: &Version, existing_profile: bool) -> bool {
    let previous = match fs::read_to_string(path) {
        Ok(value) => Version::parse(value.trim()).ok(),
        // The last release without a marker was 0.2.0.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && existing_profile => {
            Some(Version::new(0, 2, 0))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            eprintln!("arcana: could not read the changelog version: {err}");
            return false;
        }
    };
    if let Some(previous) = previous {
        return installed > &previous;
    }
    remember_version(path, &installed.to_string());
    false
}

pub(crate) fn changelog_pending(existing_profile: bool) -> bool {
    pending_for(
        &paths::data_dir().join("changelog-version"),
        &Version::parse(env!("CARGO_PKG_VERSION")).unwrap(),
        existing_profile,
    )
}

pub(crate) fn show_pending_changelog(ui: &MainWindow, state: &crate::app_state::AppState) {
    if !state.ui().changelog_pending
        || state.ui().onboarding.active
        || !ui.window().is_visible()
        || ui.get_mode() != crate::AppMode::Shelf
    {
        return;
    }
    if ui.invoke_open_installed_notes() {
        state.ui_mut().changelog_pending = false;
        remember_version(
            &paths::data_dir().join("changelog-version"),
            env!("CARGO_PKG_VERSION"),
        );
    }
}

fn open_release(version: &str) {
    let tag = format!("v{version}");
    if stable(&tag).is_some() {
        open_external(&format!(
            "https://github.com/ZelionGG/Arcana/releases/tag/{tag}"
        ));
    }
}

pub(crate) fn attach(ui: &MainWindow, automatic: bool) {
    let weak = ui.as_weak();
    ui.on_check_update(move || {
        if let Some(ui) = weak.upgrade() {
            check(&ui, true);
        }
    });
    let weak = ui.as_weak();
    ui.on_open_history(|| open_external("https://github.com/ZelionGG/Arcana/releases"));
    ui.on_open_release(|version| open_release(&version));
    ui.on_open_update(move || {
        if let Some(ui) = weak.upgrade() {
            open_release(&ui.get_update_version());
        }
    });
    if automatic {
        check(ui, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changelog_distinguishes_fresh_legacy_and_returning_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("changelog-version");
        let current = Version::new(0, 2, 0);
        let next = Version::new(0, 2, 1);
        assert!(!pending_for(&marker, &current, true));
        assert!(pending_for(&marker, &next, true));
        assert!(!marker.exists());
        assert!(!pending_for(&marker, &next, false));
        assert!(!pending_for(&marker, &next, true));
        assert!(!pending_for(&marker, &current, true));
        assert!(!pending_for(&marker, &next, true));
        assert!(pending_for(&marker, &Version::new(0, 10, 0), true));
    }

    #[test]
    fn only_a_published_stable_release_can_be_offered() {
        let stable = r#"{"tag_name":"v1.2.3","draft":false,"prerelease":false}"#;
        assert_eq!(release_tag(stable).as_deref(), Some("v1.2.3"));
        assert!(release_tag(&stable.replace("false", "true")).is_none());
        assert!(release_tag(&stable.replace("v1.2.3", "v2.0.0-rc.1")).is_none());
        assert!(release_tag(r#"{"message":"Not Found","status":"404"}"#).is_none());
        assert!(release_tag("offline").is_none());
    }

    fn release(tag: &str) -> Option<String> {
        Some(format!(
            r#"{{"tag_name":"{tag}","draft":false,"prerelease":false}}"#
        ))
    }

    #[test]
    fn cached_offer_survives_failure_and_restart_until_a_valid_response() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("update-check.json");
        let installed = Version::new(1, 0, 0);
        let check = |now, manual, fetch: fn() -> Option<String>| {
            refresh(&path, now, manual, &installed, fetch)
        };
        let first = check(100, false, || release("v1.1.0"));
        assert!(first.verified);
        assert_eq!(first.offer, Some(Version::new(1, 1, 0)));
        for result in [
            check(200, true, || None),
            check(86599, false, || panic!("too early")),
            check(86600, false, || None),
            check(86601, true, || Some("invalid".into())),
        ] {
            assert!(!result.verified);
            assert_eq!(result.offer, first.offer);
        }
        let recovered = check(86602, true, || release("v1.2.0"));
        assert!(recovered.verified);
        assert_eq!(recovered.offer, Some(Version::new(1, 2, 0)));
        for tag in ["v1.0.0", "v0.9.0"] {
            let current = refresh(&path, 86603, true, &installed, || release(tag));
            assert!(current.verified && current.offer.is_none());
            let cached = check(86604, false, || panic!("too early"));
            assert!(!cached.verified && cached.offer.is_none());
        }
    }

    #[test]
    fn first_failure_has_no_offer() {
        let dir = tempfile::tempdir().unwrap();
        let result = refresh(
            &dir.path().join("update-check.json"),
            100,
            true,
            &Version::new(1, 0, 0),
            || None,
        );
        assert!(!result.verified && result.offer.is_none());
    }

    #[test]
    fn stable_tags_and_daily_check() {
        assert!(stable("v0.10.0").unwrap() > stable("v0.9.9").unwrap());
        for tag in ["v0.2.0-beta.1", "latest", "v1.0", "v1.0.0/other"] {
            assert!(stable(tag).is_none());
        }
        let cache = Cache {
            attempted: 100,
            latest: None,
        };
        assert!(!cache.due(86499));
        assert!(cache.due(86500));
        assert!(cache.due(99));
    }
}
