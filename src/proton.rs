use std::path::{Path, PathBuf};

use crate::SYSTEM_PROTON;

pub struct ProtonAlias {
    pub id: &'static str,
    pub name: &'static str,
}

pub fn proton_aliases() -> &'static [ProtonAlias] {
    &[
        ProtonAlias {
            id: "cachyos",
            name: "Proton-CachyOS Latest",
        },
        ProtonAlias {
            id: "ge",
            name: "Proton-GE Latest",
        },
        ProtonAlias {
            id: "dw",
            name: "DW-Proton Latest",
        },
        ProtonAlias {
            id: "wineland",
            name: "Proton-Wineland Latest",
        },
    ]
}

pub fn alias_by_name(name: &str) -> Option<&'static ProtonAlias> {
    proton_aliases().iter().find(|alias| alias.name == name)
}

pub fn alias_by_id(id: &str) -> Option<&'static ProtonAlias> {
    proton_aliases().iter().find(|alias| alias.id == id)
}

pub fn proton_name(game_proton: &str, default_proton: &str) -> String {
    let name = if game_proton.trim().is_empty() {
        default_proton
    } else {
        game_proton
    };
    if name.trim().is_empty() {
        proton_aliases()[0].name.to_string()
    } else {
        name.to_string()
    }
}

pub fn compatibility_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home = crate::paths::home_dir();
    dirs.push(home.join(".local/share/Steam/compatibilitytools.d"));
    dirs.push(
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam/compatibilitytools.d"),
    );
    dirs
}

pub fn system_proton() -> Option<PathBuf> {
    let roots =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    for root in roots.split(':') {
        if root.is_empty() {
            continue;
        }
        let candidate = Path::new(root).join("steam/compatibilitytools.d/proton-cachyos-slr");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

pub fn list_proton_names(dirs: &[PathBuf], system: Option<&Path>) -> Vec<String> {
    let mut names = Vec::new();
    if system.is_some() {
        names.push(SYSTEM_PROTON.to_string());
    }
    for dir in dirs {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    if !names.iter().any(|known| known == name) {
                        names.push(name.to_string());
                    }
                }
            }
        }
    }
    names.sort();
    for alias in proton_aliases().iter().rev() {
        if !names.iter().any(|name| name == alias.name) {
            names.insert(0, alias.name.to_string());
        }
    }
    names
}

pub fn resolve_proton(name: &str, dirs: &[PathBuf], system: Option<&Path>) -> Option<PathBuf> {
    if name == SYSTEM_PROTON {
        return system.map(Path::to_path_buf).filter(|path| path.is_dir());
    }
    for dir in dirs {
        let candidate = dir.join(name);
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_name_resolves_to_the_real_directory() {
        let root = std::env::temp_dir().join(format!("arcana-proton-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let tools = root.join("compatibilitytools.d");
        std::fs::create_dir_all(tools.join("Proton-CachyOS Latest")).unwrap();
        let system = root.join("proton-cachyos-slr");
        std::fs::create_dir_all(&system).unwrap();

        let resolved = resolve_proton(
            "Proton-CachyOS Latest",
            std::slice::from_ref(&tools),
            Some(&system),
        );
        assert_eq!(resolved, Some(tools.join("Proton-CachyOS Latest")));
        assert_eq!(
            resolve_proton(SYSTEM_PROTON, std::slice::from_ref(&tools), Some(&system)),
            Some(system.clone())
        );

        let names = list_proton_names(&[tools], Some(&system));
        assert!(names.contains(&SYSTEM_PROTON.to_string()));
        for alias in proton_aliases() {
            assert!(names.contains(&alias.name.to_string()));
        }
        assert!(alias_by_name("GE-Proton10-1").is_none());
        assert_eq!(proton_name("", ""), proton_aliases()[0].name);
        assert_eq!(
            proton_name("GE-Proton10-1", "Proton-GE Latest"),
            "GE-Proton10-1"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
