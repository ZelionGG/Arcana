use std::path::Path;

pub use super::accent::extract_icon_accent;
pub use super::blur::blur_hero_rgb;
pub(super) use super::blur::{
    bleed_transparent_rgb_1px, resize_dynamic_smooth, resize_rgb_smooth, resize_rgba_smooth,
    variable_blur_pass,
};
pub use super::decode::{decode_best_icon_bytes, image_size};
pub(super) use super::decode::{decode_image_file, tile_dimensions};
use super::shape::{is_square_aspect, shot_thumb_path};
use super::{RawPixels, HERO_MAX_H, HERO_MAX_W, MIN_WIDTH};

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
    if w >= MIN_WIDTH && (600..1080).contains(&h) {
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
    if w >= MIN_WIDTH && (600..1080).contains(&h) && h < ceil_h {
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

pub fn load_capped_hero_rgb(path: &str, max_w: u32, max_h: u32) -> Option<RawPixels> {
    let img = decode_image_file(Path::new(path))?;
    Some(cap_hero_rgb(img, max_w, max_h))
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
        let (pixels, _) = rgba.as_raw().as_chunks::<4>();
        let any_transparent = pixels.iter().any(|px| px[3] < 255);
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
    let (pixels, _) = fitted_raw.as_chunks::<3>();
    for px in pixels {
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
