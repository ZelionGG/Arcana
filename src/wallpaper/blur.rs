use super::RawPixels;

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
            if let (Some(red), Some(green), Some(blue)) = (
                (sr + sw / 2).checked_div(sw),
                (sg + sw / 2).checked_div(sw),
                (sb + sw / 2).checked_div(sw),
            ) {
                dst[idx] = red.min(255) as u8;
                dst[idx + 1] = green.min(255) as u8;
                dst[idx + 2] = blue.min(255) as u8;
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
    let (chunks, _) = cur.as_chunks_mut::<4>();
    for px in chunks {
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
    let (chunks, _) = out.as_chunks_mut::<4>();
    for px in chunks {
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

pub(super) fn resize_rgb_smooth(src: &image::RgbImage, dst_w: u32, dst_h: u32) -> image::RgbImage {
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

    let bw = sw.clamp(1, 320);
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
            if let (Some(red), Some(green), Some(blue)) = (
                r.checked_div(count),
                g.checked_div(count),
                b.checked_div(count),
            ) {
                cur[out_idx] = red as u8;
                cur[out_idx + 1] = green as u8;
                cur[out_idx + 2] = blue as u8;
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

pub(super) fn variable_blur_pass(src: &[[u8; 3]], w: usize, h: usize, max_r: f32) -> Vec<[u8; 3]> {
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
