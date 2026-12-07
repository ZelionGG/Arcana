use super::{IconAccent, RawPixels};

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
