use std::path::{Path, PathBuf};

pub fn list_prefix_shortcuts(prefix: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in ["drive_c/users", "drive_c/ProgramData"] {
        walk(&prefix.join(root), &mut found);
    }
    found
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, found);
        } else if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            found.push(path);
        }
    }
}

pub fn parse_lnk_target(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 76 || bytes[..4] != [0x4c, 0, 0, 0] {
        return None;
    }
    let flags = u32::from_le_bytes(bytes[20..24].try_into().ok()?);
    let mut offset = 76usize;
    if flags & 0x01 != 0 {
        if offset + 2 > bytes.len() {
            return None;
        }
        let size = u16::from_le_bytes(bytes[offset..offset + 2].try_into().ok()?) as usize;
        offset += 2 + size;
    }
    if flags & 0x02 == 0 || offset + 28 > bytes.len() {
        return None;
    }
    let header = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().ok()?);
    let info_flags = u32::from_le_bytes(bytes[offset + 8..offset + 12].try_into().ok()?);
    if info_flags & 0x01 == 0 {
        return None;
    }
    let local = u32::from_le_bytes(bytes[offset + 16..offset + 20].try_into().ok()?) as usize;
    let unicode = if header >= 0x24 && offset + 32 <= bytes.len() {
        u32::from_le_bytes(bytes[offset + 28..offset + 32].try_into().ok()?) as usize
    } else {
        0
    };
    if unicode > 0 {
        let start = offset + unicode;
        let (pairs, _) = bytes[start..].as_chunks::<2>();
        let units: Vec<u16> = pairs
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .take_while(|unit| *unit != 0)
            .collect();
        return String::from_utf16(&units).ok();
    }
    if local > 0 {
        let start = offset + local;
        let end = bytes[start..].iter().position(|byte| *byte == 0)? + start;
        return Some(bytes[start..end].iter().map(|byte| *byte as char).collect());
    }
    None
}

pub struct ResolvedShortcut {
    pub name: String,
    pub target: PathBuf,
}

pub fn newest_game_exe(prefix: &Path, before: &[PathBuf]) -> Option<ResolvedShortcut> {
    let fresh: Vec<_> = list_prefix_shortcuts(prefix)
        .into_iter()
        .filter(|path| !before.iter().any(|old| old == path))
        .collect();
    let mut best: Option<ResolvedShortcut> = None;
    for path in fresh {
        let name = path.file_stem()?.to_string_lossy().trim().to_string();
        if name.is_empty() || is_utility(&name) {
            continue;
        }
        let bytes = std::fs::read(&path).ok()?;
        let win = parse_lnk_target(&bytes)?;
        let unix = windows_to_prefix(&win, prefix)?;
        let resolved = resolve_case(&unix)?;
        if !resolved
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            continue;
        }
        let candidate = ResolvedShortcut {
            name: name.clone(),
            target: resolved,
        };
        if best
            .as_ref()
            .is_none_or(|current| name.to_lowercase() < current.name.to_lowercase())
        {
            best = Some(candidate);
        }
    }
    best
}

fn is_utility(name: &str) -> bool {
    let lower = name.to_lowercase();
    ["uninstall", "setup", "config", "readme"]
        .iter()
        .any(|word| lower.contains(word))
}

fn windows_to_prefix(win: &str, prefix: &Path) -> Option<PathBuf> {
    let win = win.trim().trim_matches('"');
    let mut chars = win.chars();
    let drive = chars.next()?.to_ascii_lowercase();
    if chars.next() != Some(':') {
        return None;
    }
    let rest = win[2..].replace('\\', "/");
    let rest = rest.trim_start_matches('/');
    if drive == 'c' {
        return Some(prefix.join("drive_c").join(rest));
    }
    let link = prefix.join("dosdevices").join(format!("{drive}:"));
    std::fs::read_link(&link)
        .ok()
        .map(|target| target.join(rest))
}

fn resolve_case(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    let parent = path.parent()?;
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    let entry = std::fs::read_dir(parent).ok()?.flatten().find(|entry| {
        entry.file_name().to_string_lossy().to_lowercase() == name && entry.path().is_file()
    })?;
    Some(entry.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_unicode_local_path() {
        let mut bytes = vec![0u8; 76];
        bytes[0] = 0x4c;
        bytes[20] = 0x02;
        for value in [64u32, 0x24, 1, 0, 0, 0, 0, 32] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let path = "C:\\Games\\Demo.exe";
        bytes.extend(
            path.encode_utf16()
                .flat_map(|unit| unit.to_le_bytes())
                .chain([0, 0]),
        );
        assert_eq!(parse_lnk_target(&bytes), Some(path.into()));
    }
}
