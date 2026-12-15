use std::process::Command;
pub(crate) fn isolated() -> bool {
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    if std::env::var("ARCANA_CASE").as_deref() == Ok(name) {
        return true;
    }
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let mut child = Command::new(std::env::current_exe().unwrap());
    for key in [
        "HOME",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
        "XDG_RUNTIME_DIR",
        "TMPDIR",
    ] {
        child.env(key, root);
    }
    let status = child
        .env("ARCANA_CASE", name)
        .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
        .arg(name)
        .arg("--exact")
        .status()
        .unwrap();

    assert!(status.success());
    false
}
