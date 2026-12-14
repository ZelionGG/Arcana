use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use crate::components::{self, ComponentEvent, ComponentStop};
use crate::model::{AppSettings, Game, GameKind};
use crate::proton::{
    alias_by_name, compatibility_dirs, proton_name as resolve_proton_name, resolve_proton,
    system_proton,
};
use crate::proton_manager::{self, AliasStop, InstallEvent};

pub struct Prepare {
    pub refresh: bool,
    pub runtimes: bool,
    pub proton: bool,
}

pub struct Prepared {
    pub proton: PathBuf,
    pub umu: PathBuf,
}

pub enum GamePrepare {
    Direct,
    LinuxRuntime,
    Proton(String),
}

pub fn game_prepare(game: &Game, settings: &AppSettings) -> GamePrepare {
    if game.kind == GameKind::Steam || game.kind == GameKind::Epic || game.linux_direct() {
        GamePrepare::Direct
    } else if game.kind == GameKind::Native {
        GamePrepare::LinuxRuntime
    } else {
        GamePrepare::Proton(resolve_proton_name(&game.proton, &settings.default_proton))
    }
}

pub fn prepare_for_game(
    game: &Game,
    settings: &AppSettings,
    cancel: &AtomicBool,
    report: impl FnMut(FetchEvent),
) -> Result<(Option<Prepared>, String), (PrepareStop, String)> {
    match game_prepare(game, settings) {
        GamePrepare::Direct => Ok((None, String::new())),
        GamePrepare::LinuxRuntime => prepare(
            "",
            Prepare {
                refresh: settings.umu_auto_update,
                runtimes: false,
                proton: false,
            },
            cancel,
            report,
        )
        .map(|prepared| (Some(prepared), String::new()))
        .map_err(|stop| (stop, String::new())),
        GamePrepare::Proton(name) => prepare(
            &name,
            Prepare {
                refresh: settings.umu_auto_update,
                runtimes: true,
                proton: true,
            },
            cancel,
            report,
        )
        .map(|prepared| (Some(prepared), name.clone()))
        .map_err(|stop| (stop, name)),
    }
}

pub enum PrepareStop {
    ProtonMissing,
    UmuMissing,
    Cancelled,
}

pub enum FetchEvent {
    Download {
        label: String,
        received: u64,
        total: Option<u64>,
    },
    Extract {
        label: String,
    },
}

pub fn prepare(
    proton_name: &str,
    options: Prepare,
    cancel: &AtomicBool,
    mut report: impl FnMut(FetchEvent),
) -> Result<Prepared, PrepareStop> {
    let umu =
        match components::ensure_components(options.refresh, options.runtimes, cancel, |event| {
            report(match event {
                ComponentEvent::Download {
                    label,
                    received,
                    total,
                } => FetchEvent::Download {
                    label: label.to_string(),
                    received,
                    total,
                },
                ComponentEvent::Extract { label } => FetchEvent::Extract {
                    label: label.to_string(),
                },
            });
        }) {
            Ok(Some(path)) => path,
            Ok(None) => return Err(PrepareStop::UmuMissing),
            Err(ComponentStop::Cancelled) => return Err(PrepareStop::Cancelled),
        };
    let proton = if !options.proton {
        PathBuf::new()
    } else if alias_by_name(proton_name).is_some() {
        let label = proton_name.to_string();
        match proton_manager::ensure_alias(proton_name, options.refresh, cancel, |event| {
            report(match event {
                InstallEvent::Download { received, total } => FetchEvent::Download {
                    label: label.clone(),
                    received,
                    total,
                },
                InstallEvent::Extract => FetchEvent::Extract {
                    label: label.clone(),
                },
            });
        }) {
            Ok(path) => path,
            Err(AliasStop::Missing) => return Err(PrepareStop::ProtonMissing),
            Err(AliasStop::Cancelled) => return Err(PrepareStop::Cancelled),
        }
    } else {
        resolve_proton(
            proton_name,
            &compatibility_dirs(),
            system_proton().as_deref(),
        )
        .ok_or(PrepareStop::ProtonMissing)?
    };
    Ok(Prepared { proton, umu })
}
