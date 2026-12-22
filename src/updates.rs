use crate::{app_state::open_external, now_unix, paths, MainWindow};
use semver::Version;
use serde::{Deserialize, Serialize};
use slint::ComponentHandle;
use std::{fs, time::Duration};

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

fn latest() -> Option<String> {
    let body = ureq::get("https://api.github.com/repos/ZelionGG/Arcana/releases/latest")
        .set("User-Agent", "Arcana")
        .timeout(Duration::from_secs(10))
        .call()
        .ok()?
        .into_string()
        .ok()?;
    release_tag(&body)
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

fn display(ui: &MainWindow, cache: &Cache) {
    let installed = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
    let version = cache.latest.as_deref().and_then(stable);
    ui.set_update_checked(version.is_some());
    ui.set_update_version(
        version
            .filter(|v| v > &installed)
            .map(|v| v.to_string())
            .unwrap_or_default()
            .into(),
    );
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
        let mut cache: Cache = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let now = now_unix();
        let mut failed = false;
        if manual || cache.due(now) {
            cache.attempted = now;
            cache.latest = latest();
            failed = cache.latest.is_none();
            if let Ok(bytes) = serde_json::to_vec(&cache) {
                let _ = fs::write(path, bytes);
            }
        }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            display(&ui, &cache);
            ui.set_update_busy(false);
            ui.set_update_failed(manual && failed);
        });
    });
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
    fn only_a_published_stable_release_can_be_offered() {
        let stable = r#"{"tag_name":"v1.2.3","draft":false,"prerelease":false}"#;
        assert_eq!(release_tag(stable).as_deref(), Some("v1.2.3"));
        assert!(release_tag(&stable.replace("false", "true")).is_none());
        assert!(release_tag(&stable.replace("v1.2.3", "v2.0.0-rc.1")).is_none());
        assert!(release_tag(r#"{"message":"Not Found","status":"404"}"#).is_none());
        assert!(release_tag("offline").is_none());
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
