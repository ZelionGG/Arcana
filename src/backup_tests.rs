use super::*;
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

use crate::test_home::isolated;
fn fake_tar(body: &str) {
    let exe = paths::home_dir().join("tar");
    fs::write(&exe, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(exe, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn compression_error_keeps_previous_archive() {
    if !isolated() {
        return;
    }
    let dest = paths::home_dir().join("library.tgz");
    fs::write(&dest, b"previous").unwrap();
    fake_tar("echo broken > \"$2\"; exit 1");
    assert!(write_backup(&dest).is_err());
    assert_eq!(fs::read(&dest).unwrap(), b"previous");
    assert_eq!(fs::read_dir(paths::home_dir()).unwrap().count(), 3);
}

#[test]
fn compression_uses_frozen_files_and_releases_the_lock() {
    if !isolated() {
        return;
    }
    let root = paths::home_dir();
    let dest = root.join("backup.tgz");
    write_backup(&dest).unwrap();
    let unpack = tempfile::tempdir().unwrap();
    let extract = || {
        assert!(Command::new("/usr/bin/tar")
            .arg("-xzf")
            .arg(&dest)
            .arg("-C")
            .arg(unpack.path())
            .status()
            .unwrap()
            .success())
    };
    extract();
    assert!(import::load_library(&unpack.path().join("library.json"))
        .unwrap()
        .games
        .is_empty());
    assert!(!unpack.path().join("artwork").exists());
    fs::create_dir_all(paths::artwork_dir()).unwrap();
    fs::write(paths::library_path(), br#"{"games":[]}"#).unwrap();
    fs::write(paths::artwork_dir().join("logo"), "before").unwrap();
    fs::write(paths::settings_path(), "{}").unwrap();
    fake_tar(
        r#"flock -n "$HOME/arcana/.arcana.lock" true || exit 2
echo after > "$HOME/arcana/artwork/logo"
echo '{"default_prefix":"after"}' > "$HOME/arcana/settings.json"
exec /usr/bin/tar "$@""#,
    );
    write_backup(&dest).unwrap();
    extract();
    assert_eq!(
        fs::read_to_string(unpack.path().join("artwork/logo")).unwrap(),
        "before"
    );
    assert_eq!(
        fs::read_to_string(unpack.path().join("settings.json")).unwrap(),
        "{}"
    );
    let previous = fs::read(&dest).unwrap();
    let job = artwork_job().unwrap();
    assert!(write_backup(&dest).is_err());
    drop(job);
    std::os::unix::fs::symlink("missing", paths::artwork_dir().join("broken")).unwrap();
    assert!(write_backup(&dest).is_err());
    assert_eq!(fs::read(dest).unwrap(), previous);
    assert_eq!(fs::read_dir(root).unwrap().count(), 4);
}

#[test]
fn unavailable_source_keeps_last_backup() {
    if !isolated() {
        return;
    }
    let dest = paths::home_dir().join("previous.tgz");
    fs::write(&dest, "last").unwrap();
    fs::create_dir_all(paths::settings_path()).unwrap();
    fs::write(paths::library_path(), br#"{"games":[]}"#).unwrap();
    assert!(write_backup(&dest).is_err());
    fs::remove_dir(paths::settings_path()).unwrap();
    fs::remove_file(paths::library_path()).unwrap();
    std::os::unix::fs::symlink("missing", paths::library_path()).unwrap();
    assert!(write_backup(&dest).is_err());
    fs::remove_file(paths::library_path()).unwrap();
    fs::create_dir_all(paths::artwork_dir()).unwrap();
    fs::write(paths::artwork_dir().join("logo"), "existing").unwrap();
    assert!(write_backup(&dest).is_err());
    assert_eq!(fs::read_to_string(dest).unwrap(), "last");
    assert_eq!(fs::read_dir(paths::home_dir()).unwrap().count(), 2);
}

fn archive_from(dir: &Path) -> PathBuf {
    let archive = paths::home_dir().join("input.tar.gz");
    assert!(Command::new("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(dir)
        .arg(".")
        .status()
        .unwrap()
        .success());
    archive
}

#[test]
fn invalid_archives_never_replace_live_data() {
    if !isolated() {
        return;
    }
    let input = tempfile::tempdir().unwrap();
    let dir = input.path();
    fs::create_dir_all(paths::artwork_dir()).unwrap();
    let logo = paths::artwork_dir().join("logo");
    fs::write(&logo, b"old").unwrap();
    fs::write(paths::library_path(), br#"{"games":[],"version":7}"#).unwrap();
    fs::write(paths::settings_path(), br#"{"default_prefix":"old"}"#).unwrap();
    let reject = || {
        assert!(restore_backup(&archive_from(dir)).is_err());
        assert_eq!(
            import::load_library(&paths::library_path())
                .unwrap()
                .version,
            7
        );
        assert_eq!(
            import::load_settings(&paths::settings_path())
                .unwrap()
                .default_prefix,
            "old"
        );
        assert_eq!(fs::read(&logo).unwrap(), b"old");
    };
    fs::write(dir.join("settings.json"), "{}").unwrap();
    fs::create_dir(dir.join("artwork")).unwrap();
    let library = dir.join("library.json");
    fs::write(&library, br#"{"games":[]}"#).unwrap();
    reject();
    fs::write(dir.join(MARKER), "arcana").unwrap();
    fs::write(&library, "{").unwrap();
    reject();
    fs::write(&library, br#"{"games":42}"#).unwrap();
    reject();
    fs::write(&library, br#"{"games":[]}"#).unwrap();
    fs::write(dir.join("settings.json"), br#"{"hidden_pin_fails":"x"}"#).unwrap();
    reject();
    fs::write(dir.join("settings.json"), "{}").unwrap();
    std::os::unix::fs::symlink("missing", dir.join("artwork/logo")).unwrap();
    reject();
}

#[test]
fn active_artwork_prevents_restore() {
    if !isolated() {
        return;
    }
    let archive = paths::home_dir().join("backup.tgz");
    fs::create_dir_all(paths::artwork_dir()).unwrap();
    fs::write(paths::library_path(), br#"{"games":[]}"#).unwrap();
    fs::write(paths::settings_path(), "{}").unwrap();
    write_backup(&archive).unwrap();
    let job = artwork_job().unwrap();
    assert!(restore_backup(&archive).is_err());
    drop(job);
    restore_backup(&archive).unwrap();
}

#[test]
fn round_trip_replaces_all_three_resources_and_respects_sessions() {
    if !isolated() {
        return;
    }
    let archive = paths::home_dir().join("backup.tgz");
    fs::create_dir_all(paths::artwork_dir()).unwrap();
    let logo = paths::artwork_dir().join("logo");
    fs::write(&logo, b"saved").unwrap();
    fs::write(paths::library_path(), br#"{"games":[],"version":8}"#).unwrap();
    fs::write(paths::settings_path(), br#"{"default_prefix":"saved"}"#).unwrap();
    write_backup(&archive).unwrap();
    fs::write(paths::library_path(), br#"{"games":[]}"#).unwrap();
    fs::write(paths::settings_path(), "{}").unwrap();
    fs::write(&logo, b"live").unwrap();
    let extra = paths::artwork_dir().join("extra");
    fs::write(&extra, b"x").unwrap();
    let session = active_session().unwrap();
    assert!(restore_backup(&archive).is_err());
    assert_eq!(fs::read(&logo).unwrap(), b"live");
    drop(session);
    restore_backup(&archive).unwrap();
    assert_eq!(
        import::load_library(&paths::library_path())
            .unwrap()
            .version,
        8
    );
    assert_eq!(
        import::load_settings(&paths::settings_path())
            .unwrap()
            .default_prefix,
        "saved"
    );
    assert_eq!(fs::read(&logo).unwrap(), b"saved");
    assert!(!extra.exists());
}

#[test]
fn invalid_artwork_destination_rolls_back_both_json_files() {
    if !isolated() {
        return;
    }
    let archive = paths::home_dir().join("backup.tgz");
    fs::create_dir_all(paths::artwork_dir()).unwrap();
    fs::write(paths::library_path(), br#"{"games":[],"version":8}"#).unwrap();
    fs::write(paths::settings_path(), "{}").unwrap();
    write_backup(&archive).unwrap();
    fs::write(paths::library_path(), br#"{"games":[]}"#).unwrap();
    fs::write(paths::settings_path(), br#"{"default_prefix":"old"}"#).unwrap();
    fs::remove_dir(paths::artwork_dir()).unwrap();
    fs::write(paths::artwork_dir(), "sentinel").unwrap();
    assert!(restore_backup(&archive).is_err());
    assert_eq!(
        import::load_library(&paths::library_path())
            .unwrap()
            .version,
        1
    );
    assert_eq!(
        import::load_settings(&paths::settings_path())
            .unwrap()
            .default_prefix,
        "old"
    );
    assert_eq!(
        fs::read_to_string(paths::artwork_dir()).unwrap(),
        "sentinel"
    );
}

#[test]
fn interrupted_restore_rolls_back_before_opening_library() {
    if !isolated() {
        return;
    }
    let data = paths::data_dir();
    let pending = data.join(".restore-pending");
    let old = pending.join("old");
    fs::create_dir_all(&old).unwrap();
    fs::write(pending.join(MARKER), b"arcana").unwrap();
    fs::write(old.join("library.json"), br#"{"games":[],"version":7}"#).unwrap();
    fs::write(paths::library_path(), br#"{"games":[],"version":8}"#).unwrap();
    fs::write(old.join("settings.json"), br#"{"default_prefix":"old"}"#).unwrap();
    fs::write(pending.join("settings.json"), "{}").unwrap();
    fs::create_dir(pending.join("artwork")).unwrap();
    fs::create_dir(paths::artwork_dir()).unwrap();
    fs::write(paths::artwork_dir().join("logo"), "old").unwrap();
    for _ in 0..2 {
        let loaded = import::load_or_import(
            &paths::library_path(),
            &paths::faugus_games_json(),
            &paths::artwork_dir(),
        )
        .unwrap();
        assert_eq!(loaded.version, 7);
        assert_eq!(
            import::load_settings(&paths::settings_path())
                .unwrap()
                .default_prefix,
            "old"
        );
        assert_eq!(
            fs::read_to_string(paths::artwork_dir().join("logo")).unwrap(),
            "old"
        );
        assert!(!pending.exists());
    }
}

#[test]
fn broken_live_link_is_not_replaced() {
    if !isolated() {
        return;
    }
    let archive = paths::home_dir().join("backup.tgz");
    fs::create_dir_all(paths::artwork_dir()).unwrap();
    fs::write(paths::library_path(), br#"{"games":[]}"#).unwrap();
    fs::write(paths::settings_path(), "{}").unwrap();
    write_backup(&archive).unwrap();
    fs::remove_file(paths::settings_path()).unwrap();
    std::os::unix::fs::symlink("missing", paths::settings_path()).unwrap();
    assert!(restore_backup(&archive).is_err());
    assert_eq!(
        fs::read_link(paths::settings_path()).unwrap(),
        Path::new("missing")
    );
}

#[test]
fn legacy_archive_requires_library_and_resets_missing_parts() {
    if !isolated() {
        return;
    }
    let input = tempfile::tempdir().unwrap();
    let dir = input.path();
    fs::write(dir.join(MARKER), "arcana").unwrap();
    fs::create_dir_all(paths::artwork_dir()).unwrap();
    fs::write(paths::artwork_dir().join("old"), "old").unwrap();
    fs::write(paths::library_path(), br#"{"games":[],"version":7}"#).unwrap();
    fs::write(paths::settings_path(), br#"{"default_prefix":"old"}"#).unwrap();
    assert!(restore_backup(&archive_from(dir)).is_err());
    assert_eq!(
        import::load_library(&paths::library_path())
            .unwrap()
            .version,
        7
    );
    fs::write(dir.join("library.json"), br#"{"games":[]}"#).unwrap();
    restore_backup(&archive_from(dir)).unwrap();
    assert_eq!(
        import::load_settings(&paths::settings_path()).unwrap(),
        crate::model::AppSettings::default()
    );
    assert_eq!(fs::read_dir(paths::artwork_dir()).unwrap().count(), 0);
}

#[test]
fn interrupted_category_save_recovers_both_files_without_touching_artwork() {
    let data = tempfile::tempdir().unwrap();
    let dir = data.path();
    let pending = dir.join(PENDING);
    let old = pending.join("old");
    fs::create_dir_all(&old).unwrap();
    fs::write(pending.join(MARKER), CATEGORY_MARKER).unwrap();
    fs::write(old.join("library.json"), "previous").unwrap();
    fs::write(dir.join("library.json"), "edited").unwrap();
    fs::write(old.join("settings.json"), "original").unwrap();
    fs::write(pending.join("settings.json"), "edited").unwrap();
    fs::create_dir(dir.join("artwork")).unwrap();
    fs::write(dir.join("artwork/logo"), "untouched").unwrap();
    for _ in 0..2 {
        let _lock = import::storage::lock_data(dir).unwrap();
        assert_eq!(fs::read(dir.join("library.json")).unwrap(), b"previous");
        assert_eq!(fs::read(dir.join("settings.json")).unwrap(), b"original");
        assert_eq!(fs::read(dir.join("artwork/logo")).unwrap(), b"untouched");
        assert!(!pending.exists());
    }
}

#[test]
fn failed_settings_replacement_rolls_back_the_installed_library() {
    let data = tempfile::tempdir().unwrap();
    let dir = data.path();
    fs::write(dir.join("library.json"), "previous").unwrap();
    fs::create_dir(dir.join("settings.json")).unwrap();
    let stage = tempfile::tempdir_in(dir).unwrap();
    fs::write(stage.path().join("library.json"), "edited").unwrap();
    fs::write(stage.path().join("settings.json"), "{}").unwrap();
    assert!(replace_categories(dir, stage.path()).is_err());
    assert_eq!(fs::read(dir.join("library.json")).unwrap(), b"previous");
    assert!(dir.join("settings.json").is_dir());
    assert!(!dir.join(PENDING).exists());
}
