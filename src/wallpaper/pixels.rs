use std::fs;
use std::io::Cursor;
use std::path::Path;

use super::fetch::{is_square_aspect, shot_thumb_path};
use super::{IconAccent, RawPixels, HERO_MAX_H, HERO_MAX_W, MIN_WIDTH};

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

fn decode_image_file(path: &Path) -> Option<image::DynamicImage> {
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

pub fn cap_hero_rgb(img: image::DynamicImage, max_w: u32, max_h: u32) -> RawPixels {
    let resized = if img.width() > max_w || img.height() > max_h {
        let (nw, nh) = fit_within(img.width(), img.height(), max_w, max_h);
        resize_dynamic_smooth(img, nw, nh)
    } else {
        img
    };
    let rgb = resized.into_rgb8();
    let (width, height) = (rgb.width(), rgb.height());
    RawPixels {
        bytes: rgb.into_raw(),
        width,
        height,
        rgba: false,
    }
}

pub fn prepare_stage_hero_rgb(img: image::DynamicImage) -> RawPixels {
    let (w, h) = (img.width(), img.height());
    if w > HERO_MAX_W || h > HERO_MAX_H {
        return cap_hero_rgb(img, HERO_MAX_W, HERO_MAX_H);
    }
    if w >= MIN_WIDTH && h >= 600 && h < 1080 {
        let scale_h = 1240.0 / (h as f32);
        let scale_w = (HERO_MAX_W as f32) / (w as f32);
        let scale = scale_h.min(scale_w).min(2.0);
        if scale > 1.05 {
            let nw = ((w as f32) * scale).round() as u32;
            let nh = ((h as f32) * scale).round() as u32;
            let rgb = img
                .resize_exact(nw, nh, image::imageops::FilterType::CatmullRom)
                .into_rgb8();
            let (width, height) = (rgb.width(), rgb.height());
            return RawPixels {
                bytes: rgb.into_raw(),
                width,
                height,
                rgba: false,
            };
        }
    }
    let rgb = img.into_rgb8();
    let (width, height) = (rgb.width(), rgb.height());
    RawPixels {
        bytes: rgb.into_raw(),
        width,
        height,
        rgba: false,
    }
}

fn cover_ceiling_dims(w: u32, h: u32, viewport_w: u32, viewport_h: u32) -> (u32, u32) {
    let ceil_w = (((viewport_w.max(640) as f32) * 1.15).round() as u32).clamp(640, HERO_MAX_W);
    let ceil_h = (((viewport_h.max(360) as f32) * 1.15).round() as u32).clamp(360, HERO_MAX_H);
    let excess = ((w as f32) / (ceil_w as f32)).min((h as f32) / (ceil_h as f32));
    let (cw, ch) = if excess > 1.02 {
        (
            (((w as f32) / excess).round() as u32).max(1),
            (((h as f32) / excess).round() as u32).max(1),
        )
    } else {
        (w, h)
    };
    fit_within(cw, ch, HERO_MAX_W, HERO_MAX_H)
}

pub fn prepare_stage_hero_rgb_for_viewport(
    img: image::DynamicImage,
    viewport_w: u32,
    viewport_h: u32,
) -> RawPixels {
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return RawPixels {
            bytes: Vec::new(),
            width: 0,
            height: 0,
            rgba: false,
        };
    }
    let (target_w, target_h) = cover_ceiling_dims(w, h, viewport_w, viewport_h);
    if target_w < w || target_h < h {
        let rgb = resize_dynamic_smooth(img, target_w, target_h).into_rgb8();
        let (width, height) = (rgb.width(), rgb.height());
        return RawPixels {
            bytes: rgb.into_raw(),
            width,
            height,
            rgba: false,
        };
    }
    let ceil_h = (((viewport_h.max(360) as f32) * 1.15).round() as u32).clamp(360, HERO_MAX_H);
    if w >= MIN_WIDTH && h >= 600 && h < 1080 && h < ceil_h {
        let desired_h = ceil_h.min(1240);
        let scale_h = (desired_h as f32) / (h as f32);
        let scale_w = (HERO_MAX_W as f32) / (w as f32);
        let scale = scale_h.min(scale_w).min(2.0);
        if scale > 1.05 {
            let nw = ((w as f32) * scale).round() as u32;
            let nh = ((h as f32) * scale).round() as u32;
            let rgb = img
                .resize_exact(nw, nh, image::imageops::FilterType::CatmullRom)
                .into_rgb8();
            let (width, height) = (rgb.width(), rgb.height());
            return RawPixels {
                bytes: rgb.into_raw(),
                width,
                height,
                rgba: false,
            };
        }
    }
    let rgb = img.into_rgb8();
    let (width, height) = (rgb.width(), rgb.height());
    RawPixels {
        bytes: rgb.into_raw(),
        width,
        height,
        rgba: false,
    }
}

pub fn scale_hero_raw_for_viewport(raw: &RawPixels, viewport_w: u32, viewport_h: u32) -> RawPixels {
    if raw.rgba || raw.width == 0 || raw.height == 0 {
        return raw.clone();
    }
    let (target_w, target_h) = cover_ceiling_dims(raw.width, raw.height, viewport_w, viewport_h);
    if target_w >= raw.width && target_h >= raw.height {
        return raw.clone();
    }
    let Some(src) = image::RgbImage::from_raw(raw.width, raw.height, raw.bytes.clone()) else {
        return raw.clone();
    };
    let resized = resize_rgb_smooth(&src, target_w, target_h);
    let (width, height) = (resized.width(), resized.height());
    RawPixels {
        bytes: resized.into_raw(),
        width,
        height,
        rgba: false,
    }
}

pub fn load_hero_rgb(path: &str) -> Option<RawPixels> {
    if path.is_empty() {
        return None;
    }
    let img = decode_image_file(Path::new(path))?;
    Some(prepare_stage_hero_rgb(img))
}

pub fn load_hero_rgb_for_viewport(
    path: &str,
    viewport_w: u32,
    viewport_h: u32,
) -> Option<RawPixels> {
    if path.is_empty() {
        return None;
    }
    let img = decode_image_file(Path::new(path))?;
    Some(prepare_stage_hero_rgb_for_viewport(
        img, viewport_w, viewport_h,
    ))
}

pub fn trim_logo_rgba(src_rgba: &[u8], w: u32, h: u32) -> Option<RawPixels> {
    if w == 0 || h == 0 || src_rgba.len() != (w as usize) * (h as usize) * 4 {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
    for y in 0..h {
        let row = (y * w) as usize;
        for x in 0..w {
            if src_rgba[(row + x as usize) * 4 + 3] > 4 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    if x0 == 0 && y0 == 0 && x1 == w && y1 == h {
        return Some(RawPixels {
            bytes: src_rgba.to_vec(),
            width: w,
            height: h,
            rgba: true,
        });
    }
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut out = vec![0u8; (cw as usize) * (ch as usize) * 4];
    let row_bytes = (cw as usize) * 4;
    for y in 0..ch {
        let src_start = (((y0 + y) * w + x0) as usize) * 4;
        let dst_start = (y as usize) * row_bytes;
        out[dst_start..dst_start + row_bytes]
            .copy_from_slice(&src_rgba[src_start..src_start + row_bytes]);
    }
    Some(RawPixels {
        bytes: out,
        width: cw,
        height: ch,
        rgba: true,
    })
}

pub fn load_trimmed_logo_rgba(path: &str) -> Option<RawPixels> {
    load_trimmed_logo_rgba_scaled(path, 840, 336)
}

pub fn load_trimmed_logo_rgba_scaled(path: &str, max_w: u32, max_h: u32) -> Option<RawPixels> {
    if path.is_empty() {
        return None;
    }
    let rgba = decode_image_file(Path::new(path))?.into_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    let trimmed = trim_logo_rgba(rgba.as_raw(), w, h)?;
    Some(scale_logo_raw(trimmed, max_w, max_h))
}

pub fn scale_logo_raw(raw: RawPixels, max_w: u32, max_h: u32) -> RawPixels {
    let max_w = max_w.max(1);
    let max_h = max_h.max(1);
    if !raw.rgba || raw.width == 0 || raw.height == 0 {
        return raw;
    }
    let Some(mut src_img) = image::RgbaImage::from_raw(raw.width, raw.height, raw.bytes) else {
        return RawPixels {
            bytes: Vec::new(),
            width: 0,
            height: 0,
            rgba: true,
        };
    };
    if src_img.width() <= max_w && src_img.height() <= max_h {
        bleed_transparent_rgb_1px(&mut src_img);
        let (width, height) = (src_img.width(), src_img.height());
        return RawPixels {
            bytes: src_img.into_raw(),
            width,
            height,
            rgba: true,
        };
    }
    let (nw, nh) = fit_within(src_img.width(), src_img.height(), max_w, max_h);
    let resized = resize_rgba_smooth(&src_img, nw, nh);
    let (width, height) = (resized.width(), resized.height());
    RawPixels {
        bytes: resized.into_raw(),
        width,
        height,
        rgba: true,
    }
}

pub(super) fn fit_within(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let w = w.max(1) as u64;
    let h = h.max(1) as u64;
    let mw = max_w.max(1) as u64;
    let mh = max_h.max(1) as u64;
    if w <= mw && h <= mh {
        return (w as u32, h as u32);
    }
    if w * mh >= h * mw {
        let nw = mw;
        let nh = ((h * mw + w / 2) / w).max(1);
        (nw as u32, nh as u32)
    } else {
        let nh = mh;
        let nw = ((w * mh + h / 2) / h).max(1);
        (nw as u32, nh as u32)
    }
}

pub(super) fn bleed_transparent_rgb_1px(rgba: &mut image::RgbaImage) {
    let (w, h) = (rgba.width(), rgba.height());
    if w == 0 || h == 0 {
        return;
    }
    let src = rgba.as_raw().clone();
    let dst = rgba.as_mut();
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) as usize) * 4;
            if src[idx + 3] > 0 {
                continue;
            }
            let (mut sr, mut sg, mut sb, mut sw) = (0u32, 0u32, 0u32, 0u32);
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(h - 1);
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(w - 1);
            for ny in y0..=y1 {
                for nx in x0..=x1 {
                    let nidx = ((ny * w + nx) as usize) * 4;
                    let na = src[nidx + 3] as u32;
                    if na > 0 {
                        sr += src[nidx] as u32 * na;
                        sg += src[nidx + 1] as u32 * na;
                        sb += src[nidx + 2] as u32 * na;
                        sw += na;
                    }
                }
            }
            if sw > 0 {
                dst[idx] = ((sr + sw / 2) / sw).min(255) as u8;
                dst[idx + 1] = ((sg + sw / 2) / sw).min(255) as u8;
                dst[idx + 2] = ((sb + sw / 2) / sw).min(255) as u8;
            }
        }
    }
}

pub(super) fn resize_rgba_smooth(
    src: &image::RgbaImage,
    dst_w: u32,
    dst_h: u32,
) -> image::RgbaImage {
    let dst_w = dst_w.max(1);
    let dst_h = dst_h.max(1);
    if src.width() == dst_w && src.height() == dst_h {
        let mut out = src.clone();
        bleed_transparent_rgb_1px(&mut out);
        return out;
    }
    let mut cur = src.clone();
    for px in cur.chunks_exact_mut(4) {
        let a = px[3] as u32;
        px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
        px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
        px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
    }
    while cur.width() > dst_w.saturating_mul(2) || cur.height() > dst_h.saturating_mul(2) {
        let nw = (cur.width() / 2).max(dst_w);
        let nh = (cur.height() / 2).max(dst_h);
        cur = image::imageops::resize(&cur, nw, nh, image::imageops::FilterType::Triangle);
    }
    let mut out = if cur.width() != dst_w || cur.height() != dst_h {
        image::imageops::resize(&cur, dst_w, dst_h, image::imageops::FilterType::CatmullRom)
    } else {
        cur
    };
    for px in out.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            px[0] = ((px[0] as u32 * 255 + a / 2) / a).min(255) as u8;
            px[1] = ((px[1] as u32 * 255 + a / 2) / a).min(255) as u8;
            px[2] = ((px[2] as u32 * 255 + a / 2) / a).min(255) as u8;
        }
    }
    bleed_transparent_rgb_1px(&mut out);
    out
}

fn resize_rgb_smooth(src: &image::RgbImage, dst_w: u32, dst_h: u32) -> image::RgbImage {
    let dst_w = dst_w.max(1);
    let dst_h = dst_h.max(1);
    if src.width() == dst_w && src.height() == dst_h {
        return src.clone();
    }
    let mut cur = src.clone();
    while cur.width() > dst_w.saturating_mul(2) || cur.height() > dst_h.saturating_mul(2) {
        let nw = (cur.width() / 2).max(dst_w);
        let nh = (cur.height() / 2).max(dst_h);
        cur = image::imageops::resize(&cur, nw, nh, image::imageops::FilterType::Triangle);
    }
    if cur.width() != dst_w || cur.height() != dst_h {
        image::imageops::resize(&cur, dst_w, dst_h, image::imageops::FilterType::CatmullRom)
    } else {
        cur
    }
}

pub(super) fn resize_dynamic_smooth(
    img: image::DynamicImage,
    dst_w: u32,
    dst_h: u32,
) -> image::DynamicImage {
    if img.color().has_alpha() {
        image::DynamicImage::ImageRgba8(resize_rgba_smooth(&img.into_rgba8(), dst_w, dst_h))
    } else {
        image::DynamicImage::ImageRgb8(resize_rgb_smooth(&img.into_rgb8(), dst_w, dst_h))
    }
}

pub fn blur_hero_rgb(hero: &RawPixels) -> RawPixels {
    let channels = if hero.rgba { 4usize } else { 3usize };
    let sw = hero.width as usize;
    let sh = hero.height as usize;
    if sw == 0 || sh == 0 || hero.bytes.len() < sw.saturating_mul(sh).saturating_mul(channels) {
        return RawPixels {
            bytes: Vec::new(),
            width: 0,
            height: 0,
            rgba: false,
        };
    }

    let bw = sw.min(320).max(1);
    let bh = ((sh * bw + sw / 2) / sw).max(1);
    let mut cur = vec![0u8; bw * bh * 3];

    for by in 0..bh {
        let y0 = (by * sh) / bh;
        let y1 = (((by + 1) * sh) / bh).max(y0 + 1).min(sh);
        let sy_step = ((y1 - y0) / 4).max(1);
        for bx in 0..bw {
            let x0 = (bx * sw) / bw;
            let x1 = (((bx + 1) * sw) / bw).max(x0 + 1).min(sw);
            let sx_step = ((x1 - x0) / 4).max(1);
            let (mut r, mut g, mut b, mut count) = (0u32, 0u32, 0u32, 0u32);
            let mut sy = y0;
            while sy < y1 {
                let mut sx = x0;
                while sx < x1 {
                    let idx = (sy * sw + sx) * channels;
                    r += hero.bytes[idx] as u32;
                    g += hero.bytes[idx + 1] as u32;
                    b += hero.bytes[idx + 2] as u32;
                    count += 1;
                    sx += sx_step;
                }
                sy += sy_step;
            }
            let out_idx = (by * bw + bx) * 3;
            if count > 0 {
                cur[out_idx] = (r / count) as u8;
                cur[out_idx + 1] = (g / count) as u8;
                cur[out_idx + 2] = (b / count) as u8;
            }
        }
    }

    let radius = (bw / 50).clamp(2, 7);
    let diam = (radius * 2 + 1) as u32;
    let mut tmp = vec![0u8; bw * bh * 3];

    for _ in 0..3 {
        // Horizontal box blur
        for y in 0..bh {
            let row = y * bw;
            let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
            for ix in 0..=(radius * 2) {
                let cx = ix.saturating_sub(radius).min(bw - 1);
                let p = (row + cx) * 3;
                sr += cur[p] as u32;
                sg += cur[p + 1] as u32;
                sb += cur[p + 2] as u32;
            }
            for x in 0..bw {
                let out_p = (row + x) * 3;
                tmp[out_p] = ((sr + diam / 2) / diam) as u8;
                tmp[out_p + 1] = ((sg + diam / 2) / diam) as u8;
                tmp[out_p + 2] = ((sb + diam / 2) / diam) as u8;
                let left_x = x.saturating_sub(radius);
                let right_x = (x + radius + 1).min(bw - 1);
                let lp = (row + left_x) * 3;
                let rp = (row + right_x) * 3;
                sr = sr + cur[rp] as u32 - cur[lp] as u32;
                sg = sg + cur[rp + 1] as u32 - cur[lp + 1] as u32;
                sb = sb + cur[rp + 2] as u32 - cur[lp + 2] as u32;
            }
        }
        // Vertical box blur
        for x in 0..bw {
            let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
            for iy in 0..=(radius * 2) {
                let cy = iy.saturating_sub(radius).min(bh - 1);
                let p = (cy * bw + x) * 3;
                sr += tmp[p] as u32;
                sg += tmp[p + 1] as u32;
                sb += tmp[p + 2] as u32;
            }
            for y in 0..bh {
                let out_p = (y * bw + x) * 3;
                cur[out_p] = ((sr + diam / 2) / diam) as u8;
                cur[out_p + 1] = ((sg + diam / 2) / diam) as u8;
                cur[out_p + 2] = ((sb + diam / 2) / diam) as u8;
                let top_y = y.saturating_sub(radius);
                let bot_y = (y + radius + 1).min(bh - 1);
                let tp = (top_y * bw + x) * 3;
                let bp = (bot_y * bw + x) * 3;
                sr = sr + tmp[bp] as u32 - tmp[tp] as u32;
                sg = sg + tmp[bp + 1] as u32 - tmp[tp + 1] as u32;
                sb = sb + tmp[bp + 2] as u32 - tmp[tp + 2] as u32;
            }
        }
    }

    RawPixels {
        bytes: cur,
        width: bw as u32,
        height: bh as u32,
        rgba: false,
    }
}

pub fn load_inlaid_shot_rgba(full_path: &str) -> Option<RawPixels> {
    load_inlaid_shot_rgba_scaled(full_path, 624)
}

pub fn load_inlaid_shot_rgba_scaled(full_path: &str, max_w: u32) -> Option<RawPixels> {
    if full_path.is_empty() {
        return None;
    }
    let max_w = max_w.clamp(128, 1280);
    let full = Path::new(full_path);
    let thumb = shot_thumb_path(full);
    let img = if max_w > 640 && full.is_file() {
        decode_image_file(full).or_else(|| decode_image_file(&thumb))?
    } else {
        decode_image_file(&thumb).or_else(|| decode_image_file(full))?
    };
    let rgba = img.into_rgba8();
    let (bytes, width, height) =
        inlay_screenshot_rgba_scaled(rgba.as_raw(), rgba.width(), rgba.height(), max_w)?;
    Some(RawPixels {
        bytes,
        width,
        height,
        rgba: true,
    })
}

pub fn square_cover_thumb(img: image::DynamicImage, max_edge: u32) -> RawPixels {
    let (w, h) = (img.width(), img.height());
    let canvas_edge = max_edge.max(1);

    if img.color().has_alpha() && is_square_aspect(w, h) {
        let rgba = img.to_rgba8();
        if has_cutout_transparency(&rgba) {
            if let Some((x0, y0, cw, ch)) = alpha_bounds(&rgba, 8) {
                let cropped = image::imageops::crop_imm(&rgba, x0, y0, cw, ch).to_image();
                let inner_box = ((canvas_edge * 80) / 100).max(1);
                let max_dim = cw.max(ch).max(1);
                let fit_box = inner_box.min(max_dim.saturating_mul(3) / 2).max(1);
                let nw = ((cw as u64 * fit_box as u64 + (max_dim / 2) as u64) / max_dim as u64)
                    .max(1) as u32;
                let nh = ((ch as u64 * fit_box as u64 + (max_dim / 2) as u64) / max_dim as u64)
                    .max(1) as u32;
                let fitted = if (nw, nh) != (cw, ch) {
                    resize_rgba_smooth(&cropped, nw, nh)
                } else {
                    let mut clean = cropped;
                    bleed_transparent_rgb_1px(&mut clean);
                    clean
                };
                let mut canvas = image::RgbaImage::new(canvas_edge, canvas_edge);
                let ox = ((canvas_edge - nw) / 2) as i64;
                let oy = ((canvas_edge - nh) / 2) as i64;
                image::imageops::replace(&mut canvas, &fitted, ox, oy);
                bleed_transparent_rgb_1px(&mut canvas);
                return RawPixels {
                    bytes: canvas.into_raw(),
                    width: canvas_edge,
                    height: canvas_edge,
                    rgba: true,
                };
            }
        }
    }

    let side = w.min(h).max(1);
    let cropped = if w != h {
        img.crop_imm((w - side) / 2, (h - side) / 2, side, side)
    } else {
        img
    };
    let scaled = if side > canvas_edge {
        resize_dynamic_smooth(cropped, canvas_edge, canvas_edge)
    } else {
        cropped
    };
    if scaled.color().has_alpha() {
        let rgba = scaled.into_rgba8();
        let (width, height) = (rgba.width(), rgba.height());
        let any_transparent = rgba.as_raw().chunks_exact(4).any(|px| px[3] < 255);
        if any_transparent {
            RawPixels {
                bytes: rgba.into_raw(),
                width,
                height,
                rgba: true,
            }
        } else {
            let rgb = image::DynamicImage::ImageRgba8(rgba).into_rgb8();
            RawPixels {
                bytes: rgb.into_raw(),
                width,
                height,
                rgba: false,
            }
        }
    } else {
        let rgb = scaled.into_rgb8();
        let (width, height) = (rgb.width(), rgb.height());
        RawPixels {
            bytes: rgb.into_raw(),
            width,
            height,
            rgba: false,
        }
    }
}

fn has_cutout_transparency(rgba: &image::RgbaImage) -> bool {
    let (w, h) = (rgba.width(), rgba.height());
    if w < 16 || h < 16 {
        return false;
    }
    let wf = w as f32;
    let hf = h as f32;
    let rad = (w.min(h) as f32 * 0.14).max(2.0);
    let raw = rgba.as_raw();
    let mut ring_total = 0u32;
    let mut ring_clear = 0u32;
    let mut area_total = 0u32;
    let mut area_clear = 0u32;

    for y in 0..h {
        let py = y as f32 + 0.5;
        let dy = (rad - py).max(0.0).max(py - (hf - rad));
        for x in 0..w {
            let px = x as f32 + 0.5;
            let dx = (rad - px).max(0.0).max(px - (wf - rad));
            let inside_dist = if dx > 0.0 || dy > 0.0 {
                rad - (dx * dx + dy * dy).sqrt()
            } else {
                px.min(wf - px).min(py).min(hf - py)
            };
            if inside_dist < 2.0 {
                continue;
            }
            let alpha = raw[((y * w + x) as usize) * 4 + 3];
            area_total += 1;
            if alpha < 200 {
                area_clear += 1;
            }
            if inside_dist <= 6.0 {
                ring_total += 1;
                if alpha < 200 {
                    ring_clear += 1;
                }
            }
        }
    }

    (ring_total > 0 && ring_clear * 100 >= ring_total * 6)
        || (area_total > 0 && area_clear * 100 >= area_total * 8)
}

fn alpha_bounds(rgba: &image::RgbaImage, min_alpha: u8) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = (rgba.width(), rgba.height());
    let raw = rgba.as_raw();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
    for y in 0..h {
        let row = (y * w) as usize;
        for x in 0..w {
            if raw[(row + x as usize) * 4 + 3] > min_alpha {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    (x0 < x1 && y0 < y1).then_some((x0, y0, x1 - x0, y1 - y0))
}

pub fn load_cover_thumb_rgba(path: &str) -> Option<RawPixels> {
    load_cover_thumb_rgba_scaled(path, 256)
}

pub fn load_cover_thumb_rgba_scaled(path: &str, target_edge: u32) -> Option<RawPixels> {
    if path.is_empty() {
        return None;
    }
    let img = decode_image_file(Path::new(path))?;
    Some(square_cover_thumb(img, target_edge.clamp(96, 512)))
}

pub fn extract_icon_accent(raw: &RawPixels) -> Option<IconAccent> {
    let channels = if raw.rgba { 4usize } else { 3usize };
    let expected = (raw.width as usize)
        .checked_mul(raw.height as usize)?
        .checked_mul(channels)?;
    if raw.width == 0 || raw.height == 0 || raw.bytes.len() < expected {
        return None;
    }

    let step = (raw.width.min(raw.height) / 64).max(1);
    let mut opaque_count = 0usize;
    let mut chromatic_count = 0usize;
    let mut bucket_w = [0.0f32; 24];
    let mut bucket_r = [0.0f32; 24];
    let mut bucket_g = [0.0f32; 24];
    let mut bucket_b = [0.0f32; 24];

    let mut y = 0u32;
    while y < raw.height {
        let mut x = 0u32;
        while x < raw.width {
            let idx = ((y * raw.width + x) as usize) * channels;
            let a = if raw.rgba { raw.bytes[idx + 3] } else { 255 };
            if a >= 128 {
                opaque_count += 1;
                let r = raw.bytes[idx] as f32 / 255.0;
                let g = raw.bytes[idx + 1] as f32 / 255.0;
                let b = raw.bytes[idx + 2] as f32 / 255.0;
                let max = r.max(g).max(b);
                let min = r.min(g).min(b);
                let delta = max - min;
                let s = if max <= 1e-5 { 0.0 } else { delta / max };
                let v = max;

                if v >= 0.16 && s >= 0.22 && !(v > 0.92 && s < 0.28) {
                    chromatic_count += 1;
                    let mut hue = if delta <= 1e-5 {
                        0.0
                    } else if (max - r).abs() <= 1e-5 {
                        60.0 * (((g - b) / delta).rem_euclid(6.0))
                    } else if (max - g).abs() <= 1e-5 {
                        60.0 * (((b - r) / delta) + 2.0)
                    } else {
                        60.0 * (((r - g) / delta) + 4.0)
                    };
                    if hue < 0.0 {
                        hue += 360.0;
                    }
                    let bucket = ((hue / 15.0).floor() as usize) % 24;
                    let weight = s * v.sqrt();
                    bucket_w[bucket] += weight;
                    bucket_r[bucket] += r * weight;
                    bucket_g[bucket] += g * weight;
                    bucket_b[bucket] += b * weight;
                }
            }
            x += step;
        }
        y += step;
    }

    if opaque_count == 0 || chromatic_count * 100 < opaque_count * 4 {
        return None;
    }

    let mut best_bucket = 0usize;
    let mut best_score = -1.0f32;
    for b in 0..24 {
        let prev = (b + 23) % 24;
        let next = (b + 1) % 24;
        let score = bucket_w[b] + 0.5 * (bucket_w[prev] + bucket_w[next]);
        if score > best_score {
            best_score = score;
            best_bucket = b;
        }
    }
    if best_score <= 0.0 {
        return None;
    }

    let neighbors = [(best_bucket + 23) % 24, best_bucket, (best_bucket + 1) % 24];
    let mut total_w = 0.0f32;
    let mut sum_r = 0.0f32;
    let mut sum_g = 0.0f32;
    let mut sum_b = 0.0f32;
    for nb in neighbors {
        total_w += bucket_w[nb];
        sum_r += bucket_r[nb];
        sum_g += bucket_g[nb];
        sum_b += bucket_b[nb];
    }
    if total_w <= 1e-5 {
        return None;
    }

    let (h, s, l) = rgb_to_hsl(sum_r / total_w, sum_g / total_w, sum_b / total_w);
    let tuned_s = s.clamp(0.42, 0.88);
    let tuned_l = l.clamp(0.36, 0.68);
    let bg = hsl_to_rgb_u8(h, tuned_s, tuned_l);
    let hover_bg = hsl_to_rgb_u8(h, tuned_s, (tuned_l + 0.065).min(0.78));
    let dark_text = relative_luminance(bg) > 0.36;

    Some(IconAccent {
        bg,
        hover_bg,
        dark_text,
    })
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = 0.5 * (max + min);
    let delta = max - min;
    if delta <= 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = delta / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5);
    let mut h = if (max - r).abs() <= 1e-5 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= 1e-5 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    if h < 0.0 {
        h += 360.0;
    }
    (h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

fn hsl_to_rgb_u8(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h_prime = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (h_prime.rem_euclid(2.0) - 1.0).abs());
    let (r1, g1, b1) = if h_prime < 1.0 {
        (c, x, 0.0)
    } else if h_prime < 2.0 {
        (x, c, 0.0)
    } else if h_prime < 3.0 {
        (0.0, c, x)
    } else if h_prime < 4.0 {
        (0.0, x, c)
    } else if h_prime < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let m = l - 0.5 * c;
    [
        ((r1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((g1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((b1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn relative_luminance(rgb: [u8; 3]) -> f32 {
    let lin = |v: u8| {
        let c = v as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])
}

pub fn inlay_screenshot_rgba(
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
) -> Option<(Vec<u8>, u32, u32)> {
    inlay_screenshot_rgba_scaled(src_rgba, src_w, src_h, 624)
}

pub fn inlay_screenshot_rgba_scaled(
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    max_w: u32,
) -> Option<(Vec<u8>, u32, u32)> {
    let (sw, sh) = (src_w as usize, src_h as usize);
    if sw < 4 || sh < 4 || src_rgba.len() != sw * sh * 4 {
        return None;
    }

    let (cx0, cy0, cw, ch) = if sw * 9 > sh * 16 {
        let w16 = (sh * 16 / 9).max(4).min(sw);
        ((sw - w16) / 2, 0, w16, sh)
    } else {
        let h9 = (sw * 9 / 16).max(4).min(sh);
        (0, (sh - h9) / 2, sw, h9)
    };

    let mut cropped = image::RgbImage::new(cw as u32, ch as u32);
    let cropped_raw = cropped.as_mut();
    for y in 0..ch {
        let src_row = (cy0 + y) * sw;
        let dst_row = y * cw * 3;
        for x in 0..cw {
            let s = (src_row + cx0 + x) * 4;
            let d = dst_row + x * 3;
            cropped_raw[d] = src_rgba[s];
            cropped_raw[d + 1] = src_rgba[s + 1];
            cropped_raw[d + 2] = src_rgba[s + 2];
        }
    }

    let cap_w = max_w.clamp(64, 1280) as usize;
    let fitted = if cw > cap_w {
        let nw = cap_w as u32;
        let nh = ((cap_w * 9 + 8) / 16).max(4) as u32;
        resize_rgb_smooth(&cropped, nw, nh)
    } else {
        cropped
    };
    let (w, h) = (fitted.width() as usize, fitted.height() as usize);
    let fitted_raw = fitted.as_raw();
    let mut rgb = Vec::with_capacity(w * h);
    for px in fitted_raw.chunks_exact(3) {
        rgb.push([px[0], px[1], px[2]]);
    }

    let max_r = (h as f32 * 0.036).clamp(2.0, 14.0);
    let pass1 = variable_blur_pass(&rgb, w, h, max_r);
    let blurred = variable_blur_pass(&pass1, w, h, max_r);

    let rad = (w as f32 * (12.0 / 312.0)).clamp(3.0, 32.0);
    let (wf, hf) = (w as f32, h as f32);
    let denom = (h.saturating_sub(1).max(1)) as f32;
    let mut out = vec![0u8; w * h * 4];

    for y in 0..h {
        let t = y as f32 / denom;
        let u = ((t - 0.22) / (0.96 - 0.22)).clamp(0.0, 1.0);
        let smooth = u * u * (3.0 - 2.0 * u);
        let v_alpha = (1.0 - smooth).powf(1.30);
        let py = y as f32 + 0.5;
        let dy = (rad - py).max(0.0).max(py - (hf - rad));
        let rim_fade = (1.0 - (t / 0.42)).clamp(0.0, 1.0);

        for x in 0..w {
            let px = x as f32 + 0.5;
            let dx = (rad - px).max(0.0).max(px - (wf - rad));
            let dist = if dx > 0.0 || dy > 0.0 {
                (dx * dx + dy * dy).sqrt() - rad
            } else {
                -(px.min(wf - px).min(py).min(hf - py))
            };
            let corner_cov = (0.5 - dist).clamp(0.0, 1.0);
            let alpha = (v_alpha * corner_cov * 255.0).round() as u8;
            let mut c = blurred[y * w + x];

            if rim_fade > 0.0 && dist > -1.4 && dist < 0.4 {
                let k = 0.11 * rim_fade * (1.0 - (dist + 0.5).abs().min(1.0));
                c[0] = (c[0] as f32 + (239.0 - c[0] as f32) * k).round() as u8;
                c[1] = (c[1] as f32 + (233.0 - c[1] as f32) * k).round() as u8;
                c[2] = (c[2] as f32 + (222.0 - c[2] as f32) * k).round() as u8;
            }

            let o = (y * w + x) * 4;
            out[o] = c[0];
            out[o + 1] = c[1];
            out[o + 2] = c[2];
            out[o + 3] = alpha;
        }
    }

    Some((out, w as u32, h as u32))
}

fn variable_blur_pass(src: &[[u8; 3]], w: usize, h: usize, max_r: f32) -> Vec<[u8; 3]> {
    let stride = w + 1;
    let mut sat = vec![[0u32; 3]; stride * (h + 1)];
    for y in 0..h {
        let mut row_sum = [0u32; 3];
        for x in 0..w {
            let p = src[y * w + x];
            row_sum[0] += p[0] as u32;
            row_sum[1] += p[1] as u32;
            row_sum[2] += p[2] as u32;
            let above = sat[y * stride + x + 1];
            let dst = &mut sat[(y + 1) * stride + x + 1];
            dst[0] = above[0] + row_sum[0];
            dst[1] = above[1] + row_sum[1];
            dst[2] = above[2] + row_sum[2];
        }
    }

    let denom = (h.saturating_sub(1).max(1)) as f32;
    let mut out = vec![[0u8; 3]; w * h];
    for y in 0..h {
        let t = y as f32 / denom;
        let u = ((t - 0.26) / 0.74).clamp(0.0, 1.0);
        let rf = max_r * u * u;
        if rf <= 0.02 {
            out[y * w..(y + 1) * w].copy_from_slice(&src[y * w..(y + 1) * w]);
            continue;
        }
        let r0 = rf.floor() as usize;
        let frac = rf - r0 as f32;
        for x in 0..w {
            let a0 = sat_box_avg(&sat, stride, w, h, x, y, r0);
            let mixed = if frac > 0.01 {
                let a1 = sat_box_avg(&sat, stride, w, h, x, y, r0 + 1);
                [
                    a0[0] + (a1[0] - a0[0]) * frac,
                    a0[1] + (a1[1] - a0[1]) * frac,
                    a0[2] + (a1[2] - a0[2]) * frac,
                ]
            } else {
                a0
            };
            out[y * w + x] = [
                mixed[0].round() as u8,
                mixed[1].round() as u8,
                mixed[2].round() as u8,
            ];
        }
    }
    out
}

fn sat_box_avg(
    sat: &[[u32; 3]],
    stride: usize,
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    r: usize,
) -> [f32; 3] {
    let x0 = x.saturating_sub(r);
    let y0 = y.saturating_sub(r);
    let x1 = (x + r + 1).min(w);
    let y1 = (y + r + 1).min(h);
    let br = sat[y1 * stride + x1];
    let tr = sat[y0 * stride + x1];
    let bl = sat[y1 * stride + x0];
    let tl = sat[y0 * stride + x0];
    let inv = 1.0 / ((x1 - x0) * (y1 - y0)) as f32;
    [
        (br[0] + tl[0] - tr[0] - bl[0]) as f32 * inv,
        (br[1] + tl[1] - tr[1] - bl[1]) as f32 * inv,
        (br[2] + tl[2] - tr[2] - bl[2]) as f32 * inv,
    ]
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
