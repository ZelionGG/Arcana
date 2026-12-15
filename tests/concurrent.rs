use arcana::{import::*, model::Library};
use std::{fs, path::PathBuf, process::Command, time::Duration};

#[test]
fn native_child() {
    let Some(signal) = std::env::var_os("ARCANA_RENDEZVOUS") else {
        return;
    };
    let signal = PathBuf::from(signal);
    fs::write(&signal, b"ready").unwrap();
    let start = std::time::Instant::now();
    while signal.exists() {
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn launch_preserves_edits() {
    let root = std::env::temp_dir().join(format!("arcana-session-{}", std::process::id()));
    fs::create_dir(&root).unwrap();

    let path = root.join("arcana/library.json");
    let mut library = Library::empty();
    let mut game = new_linux_game(
        "Probe",
        &std::env::current_exe().unwrap(),
        "disable-runtime",
        "--exact native_child",
        &library.ids(),
    );
    library.games.push(game.clone());
    save_library(&path, &library).unwrap();
    let launch = |name: &str| {
        let signal = root.join(name);
        let mut cmd = arcana_command(&root);
        let mut child = cmd
            .env("ARCANA_RENDEZVOUS", &signal)
            .args(["--launch", "probe"])
            .spawn()
            .unwrap();

        let start = std::time::Instant::now();
        loop {
            if signal.exists() {
                break (child, signal);
            }
            assert!(
                child.try_wait().unwrap().is_none() && start.elapsed() < Duration::from_secs(20)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let finish = |(mut child, signal): (std::process::Child, PathBuf)| {
        fs::remove_file(signal).unwrap();
        assert!(child.wait().unwrap().success());
        load_library(&path).unwrap()
    };
    let first = launch("first");
    let second = launch("second");
    library.games[0].favorite = true;
    library.games[0].title = "Renamed".into();
    game.id = "added".into();
    library.games.push(game);
    save_library(&path, &library).unwrap();
    // Cross a whole second for the duration counter. The signals control exit order.
    std::thread::sleep(Duration::from_secs(1));
    let after = finish(first);
    let both = finish(second);
    assert!(both.games[0].favorite);
    assert_eq!(both.games[0].title, "Renamed");
    assert_eq!(both.games[1].id, "added");
    assert!(after.games[0].playtime_seconds >= 1);
    assert_eq!(
        both.games[0].playtime_seconds,
        after.games[0].last_session_seconds + both.games[0].last_session_seconds
    );
    let third = launch("third");
    library.games.remove(0);
    save_library(&path, &library).unwrap();
    assert_eq!(finish(third), library);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn second_launch_requests_the_existing_window() {
    let root = std::env::temp_dir().join(format!("arcana-window-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let data = root.join("arcana");
    fs::create_dir(&data).unwrap();
    let owner = fs::File::create_new(data.join(".ui.lock")).unwrap();
    owner.lock().unwrap();
    for hidden in [true, false] {
        let mut cmd = arcana_command(&root);
        cmd.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
        if hidden {
            cmd.arg("--hidden");
        }
        assert!(cmd.status().unwrap().success());
        assert_eq!(owner.metadata().unwrap().len() > 0, !hidden);
    }
    fs::remove_dir_all(root).unwrap();
}

fn arcana_command(root: &std::path::Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_arcana"));
    for key in [
        "HOME",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
        "XDG_RUNTIME_DIR",
        "TMPDIR",
    ] {
        cmd.env(key, root);
    }
    cmd
}
