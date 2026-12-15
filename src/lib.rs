pub mod backup;
pub mod components;
pub mod epic;
pub mod gpu;
pub mod hidden_pin;
pub mod i18n;
pub mod import;
pub mod launch;
pub mod lnk;
pub mod model;
pub mod paths;
pub mod proton;
pub mod proton_manager;
pub mod runtime;
pub mod session;
pub mod steam_library;
pub mod stores;
pub mod wallpaper;

pub const DEFAULT_PROTON: &str = "Proton-CachyOS Latest";
pub const SYSTEM_PROTON: &str = "Proton-CachyOS (System)";

#[cfg(test)]
mod test_home;
