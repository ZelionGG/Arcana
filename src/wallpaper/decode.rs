use std::fs;
use std::io::Cursor;
use std::path::Path;

pub fn image_size(bytes: &[u8]) -> Option<(u32, u32)> {
    png_size(bytes).or_else(|| jpeg_size(bytes))
}

pub(super) fn tile_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() >= 22 && &bytes[0..4] == &[0, 0, 1, 0] {
        return ico_best_dimensions(bytes);
    }
    image_size(bytes).or_else(|| {
        image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()
    })
}

fn ico_best_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 22 || &bytes[0..4] != &[0, 0, 1, 0] {
        return None;
    }
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    let dir_end = 6usize.checked_add(count.checked_mul(16)?)?;
    if count == 0 || dir_end > bytes.len() {
        return None;
    }
    let mut best: Option<(u64, u16, u32, u32)> = None;
    for i in 0..count {
        let entry = &bytes[6 + i * 16..6 + (i + 1) * 16];
        let mut w = if entry[0] == 0 {
            256u32
        } else {
            entry[0] as u32
        };
        let mut h = if entry[1] == 0 {
            256u32
        } else {
            entry[1] as u32
        };
        let raw_bpp = u16::from_le_bytes([entry[6], entry[7]]);
        let len = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let off = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        let Some(end) = off.checked_add(len) else {
            continue;
        };
        if len == 0 || end > bytes.len() {
            continue;
        }
        let payload = &bytes[off..end];
        if let Some((pw, ph)) = png_size(payload) {
            w = pw;
            h = ph;
        }
        let eff_bpp = if payload.starts_with(b"\x89PNG\r\n\x1a\n") || raw_bpp == 0 {
            32u16.max(raw_bpp)
        } else {
            raw_bpp
        };
        let cand = (w as u64 * h as u64, eff_bpp, w, h);
        if best.is_none_or(|prev| (cand.0, cand.1) > (prev.0, prev.1)) {
            best = Some(cand);
        }
    }
    best.map(|(_, _, w, h)| (w, h))
}

pub fn decode_best_icon_bytes(bytes: &[u8]) -> Option<image::DynamicImage> {
    if bytes.len() >= 22 && &bytes[0..4] == &[0, 0, 1, 0] {
        let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
        if let Some(dir_end) = 6usize.checked_add(count.checked_mul(16)?) {
            if count > 0 && dir_end <= bytes.len() {
                let mut candidates: Vec<(u64, u16, u8, usize)> = Vec::new();
                for i in 0..count {
                    let entry = &bytes[6 + i * 16..6 + (i + 1) * 16];
                    let mut w = if entry[0] == 0 {
                        256u32
                    } else {
                        entry[0] as u32
                    };
                    let mut h = if entry[1] == 0 {
                        256u32
                    } else {
                        entry[1] as u32
                    };
                    let raw_bpp = u16::from_le_bytes([entry[6], entry[7]]);
                    let len =
                        u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
                    let off =
                        u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
                    let Some(end) = off.checked_add(len) else {
                        continue;
                    };
                    if len == 0 || end > bytes.len() {
                        continue;
                    }
                    let payload = &bytes[off..end];
                    let is_png = payload.starts_with(b"\x89PNG\r\n\x1a\n");
                    if let Some((pw, ph)) = png_size(payload) {
                        w = pw;
                        h = ph;
                    }
                    let eff_bpp = if is_png || raw_bpp == 0 {
                        32u16.max(raw_bpp)
                    } else {
                        raw_bpp
                    };
                    candidates.push((w as u64 * h as u64, eff_bpp, u8::from(is_png), i));
                }
                candidates.sort_by(|a, b| b.cmp(a));
                for (_, _, _, idx) in candidates {
                    let entry = &bytes[6 + idx * 16..6 + (idx + 1) * 16];
                    let len =
                        u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
                    let off =
                        u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
                    let payload = &bytes[off..off + len];
                    if payload.starts_with(b"\x89PNG\r\n\x1a\n") {
                        if let Ok(img) =
                            image::load_from_memory_with_format(payload, image::ImageFormat::Png)
                        {
                            return Some(img);
                        }
                    } else {
                        let mut single = Vec::with_capacity(22 + payload.len());
                        single.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
                        single.extend_from_slice(&entry[0..12]);
                        single.extend_from_slice(&22u32.to_le_bytes());
                        single.extend_from_slice(payload);
                        if let Ok(img) =
                            image::load_from_memory_with_format(&single, image::ImageFormat::Ico)
                        {
                            return Some(img);
                        }
                    }
                }
            }
        }
    }
    image::load_from_memory(bytes).ok()
}

pub(super) fn decode_image_file(path: &Path) -> Option<image::DynamicImage> {
    if !path.is_file() {
        return None;
    }
    let reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    if reader.format() == Some(image::ImageFormat::Ico) {
        let bytes = fs::read(path).ok()?;
        return decode_best_icon_bytes(&bytes);
    }
    reader.decode().ok()
}

fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    Some((width, height))
}

fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut index = 2;
    while index + 8 < bytes.len() {
        if bytes[index] != 0xFF {
            index += 1;
            continue;
        }
        let marker = bytes[index + 1];
        if matches!(marker, 0xC0 | 0xC1 | 0xC2) {
            let height = u16::from_be_bytes([bytes[index + 5], bytes[index + 6]]) as u32;
            let width = u16::from_be_bytes([bytes[index + 7], bytes[index + 8]]) as u32;
            return Some((width, height));
        }
        if marker == 0xD8 || marker == 0xD9 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            index += 2;
            continue;
        }
        let length = u16::from_be_bytes([bytes[index + 2], bytes[index + 3]]) as usize;
        if length < 2 {
            return None;
        }
        index += 2 + length;
    }
    None
}
