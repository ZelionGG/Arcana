//! Disposable, lossless RGB copies for the shelf. Full-screen previews and originals
//! never use this cache. All file access runs on artwork workers.
use arcana::wallpaper::{load_hero_rgb_for_viewport, RawPixels, HERO_MAX_H, HERO_MAX_W};
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const LIMIT: u64 = 256 * 1024 * 1024;

pub(crate) fn warm_limit((w, h): (u32, u32)) -> usize {
    (LIMIT / (u64::from(w) * u64::from(h) * 4).max(1)).clamp(2, 24) as usize
}

fn directory() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| arcana::paths::home_dir().join(".cache"))
        .join("arcana/banners-v1")
}

fn key(path: &str, width: u32, height: u32) -> Option<u64> {
    let m = fs::metadata(path).ok()?;
    let mut hash = DefaultHasher::new();
    (
        path,
        width,
        height,
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    )
        .hash(&mut hash);
    Some(hash.finish())
}

fn read(path: &Path) -> Option<RawPixels> {
    let mut file = fs::File::open(path).ok()?;
    let mut word = || {
        let mut bytes = [0; 4];
        file.read_exact(&mut bytes).ok()?;
        Some(u32::from_le_bytes(bytes))
    };
    let (width, height, checksum) = (word()?, word()?, word()?);
    if !(1..=HERO_MAX_W).contains(&width) || !(1..=HERO_MAX_H).contains(&height) {
        return None;
    }
    let len = (width * height * 3) as usize;
    if file.metadata().ok()?.len() != len as u64 + 12 {
        return None;
    }
    let mut bytes = vec![0; len];
    file.read_exact(&mut bytes).ok()?;
    (crc32fast::hash(&bytes) == checksum).then_some(RawPixels {
        width,
        height,
        bytes,
        rgba: false,
    })
}

fn store(dir: &Path, path: &Path, image: &RawPixels) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    for word in [image.width, image.height, crc32fast::hash(&image.bytes)] {
        tmp.write_all(&word.to_le_bytes())?;
    }
    tmp.write_all(&image.bytes)?;
    tmp.persist(path)?;
    trim(dir, LIMIT)
}

fn trim(dir: &Path, budget: u64) -> io::Result<()> {
    let mut entries = Vec::new();
    let mut total = 0;
    for entry in fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "rgb")
            || !path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            total += meta.len();
            entries.push((meta.modified()?, path, meta.len()));
        }
    }
    entries.sort_unstable();
    for (_, path, size) in entries {
        if total <= budget {
            break;
        }
        if fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
    Ok(())
}

pub(crate) fn load(path: &str, width: u32, height: u32) -> Option<RawPixels> {
    cached(&directory(), path, width, height, false)
}

pub(crate) fn warm(path: &str, width: u32, height: u32) {
    cached(&directory(), path, width, height, true);
}

fn cached(dir: &Path, path: &str, width: u32, height: u32, warm: bool) -> Option<RawPixels> {
    let id = key(path, width, height)?;
    let file = dir.join(format!("{id:016x}.rgb"));
    // The foreground and speculative workers can meet on the same banner.
    // Serialize the miss, then read the result instead of decoding twice.
    static LOCKS: [Mutex<()>; 64] = [const { Mutex::new(()) }; 64];
    let _guard = LOCKS[id as usize % LOCKS.len()].lock().ok()?;
    if warm && file.is_file() {
        return None;
    }
    if let Some(image) = read(&file) {
        return Some(image);
    }
    let image = load_hero_rgb_for_viewport(path, width, height)?;
    if key(path, width, height) == Some(id) {
        let _ = store(dir, &file, &image);
    }
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn warm_copy_is_lossless_and_rebuilt_after_corruption_or_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("cache");
        let source = tmp.path().join("a.png");
        let p = source.to_str().unwrap();
        image::RgbImage::new(64, 36).save(p).unwrap();
        let id = key(p, 1440, 800).unwrap();
        assert_ne!(Some(id), key(p, 1920, 1080));
        cached(&dir, p, 1440, 800, true);
        let file = dir.join(format!("{id:016x}.rgb"));
        let original = load_hero_rgb_for_viewport(p, 1440, 800).unwrap();
        assert_eq!(read(&file).unwrap().bytes, original.bytes);
        let mut bytes = fs::read(&file).unwrap();
        bytes[12] ^= 1;
        fs::write(&file, bytes).unwrap();
        assert!(read(&file).is_none());
        assert_eq!(
            cached(&dir, p, 1440, 800, false).unwrap().bytes,
            original.bytes
        );
        assert!(read(&file).is_some());
        image::RgbImage::from_pixel(120, 72, image::Rgb([255, 0, 0]))
            .save(p)
            .unwrap();
        assert_ne!(Some(id), key(p, 1440, 800));
        assert_eq!(cached(&dir, p, 1440, 800, false).unwrap().bytes[0], 255);
        assert!(cached(&source, p, 1440, 800, false).is_some());
        fs::remove_file(p).unwrap();
        assert!(cached(&dir, p, 1440, 800, false).is_none());
    }

    #[test]
    fn trimming_only_removes_generated_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        for name in ["0000000000000000.rgb", "other.rgb"] {
            fs::write(dir.join(name), [0; 32]).unwrap();
        }
        trim(dir, 16).unwrap();
        assert!(!dir.join("0000000000000000.rgb").exists());
        assert!(dir.join("other.rgb").exists());
    }
}
