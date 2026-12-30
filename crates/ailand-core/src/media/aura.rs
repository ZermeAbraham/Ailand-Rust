//! Dominant color, 3-tone harmonic album-aura palette, and 16x12 soft-blurred aura wash.

use crate::theme::ColorRgba;

use super::MediaArtwork;

/// Extracts a vibrant dominant accent color from premultiplied BGRA pixels.
pub fn extract_dominant_color(pbgra: &[u8]) -> Option<ColorRgba> {
    let mut sum_r = 0.0f64;
    let mut sum_g = 0.0f64;
    let mut sum_b = 0.0f64;
    let mut sum_w = 0.0f64;

    for px in pbgra.as_chunks::<4>().0 {
        let a = px[3] as f32 / 255.0;
        if a < 0.25 {
            continue;
        }
        let b = (px[0] as f32 / 255.0 / a).clamp(0.0, 1.0);
        let g = (px[1] as f32 / 255.0 / a).clamp(0.0, 1.0);
        let r = (px[2] as f32 / 255.0 / a).clamp(0.0, 1.0);

        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let chroma = max_c - min_c;
        if max_c < 0.16 || min_c > 0.90 {
            continue;
        }
        let sat = if max_c > 0.001 { chroma / max_c } else { 0.0 };
        if sat < 0.20 {
            continue;
        }
        let weight = (sat * sat * (0.4 + 0.6 * max_c)) as f64;
        sum_r += r as f64 * weight;
        sum_g += g as f64 * weight;
        sum_b += b as f64 * weight;
        sum_w += weight;
    }

    if sum_w <= 0.01 {
        return None;
    }
    Some(lift_vibrant(
        (sum_r / sum_w) as f32,
        (sum_g / sum_w) as f32,
        (sum_b / sum_w) as f32,
    ))
}

fn lift_vibrant(mut r: f32, mut g: f32, mut b: f32) -> ColorRgba {
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if luma < 0.50 && luma > 0.01 {
        let boost = (0.52 / luma).min(1.85);
        r = (r * boost).clamp(0.0, 1.0);
        g = (g * boost).clamp(0.0, 1.0);
        b = (b * boost).clamp(0.0, 1.0);
    }
    ColorRgba::new(r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0), 1.0)
}

fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    let d = max_c - min_c;
    let h = if d <= 1e-5 {
        0.0
    } else if (max_c - r).abs() < 1e-5 {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if (max_c - g).abs() < 1e-5 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    let s = if max_c <= 1e-5 { 0.0 } else { d / max_c };
    (h, s, max_c)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let hh = h.rem_euclid(1.0) * 6.0;
    let sector = hh.floor() as i32;
    let f = hh - sector as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    match sector.rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

fn hue_shift_rgb(c: ColorRgba, delta_turns: f32, sat_mul: f32, val_mul: f32) -> ColorRgba {
    let (h, s, v) = rgb_to_hsv(c.r, c.g, c.b);
    let (r, g, b) = hsv_to_rgb(
        h + delta_turns,
        (s * sat_mul).clamp(0.0, 1.0),
        (v * val_mul).clamp(0.0, 1.0),
    );
    ColorRgba::new(r, g, b, 1.0)
}

fn circular_bin_dist(a: usize, b: usize, bins: usize) -> usize {
    let d = a.abs_diff(b);
    d.min(bins - d)
}

/// Extracts 3 harmonic aura colors (primary, secondary, tertiary) from PBGRA artwork pixels.
pub fn extract_aura_palette(pbgra: &[u8]) -> Option<[ColorRgba; 3]> {
    const BINS: usize = 12;
    let mut sum_r = [0.0f64; BINS];
    let mut sum_g = [0.0f64; BINS];
    let mut sum_b = [0.0f64; BINS];
    let mut sum_w = [0.0f64; BINS];

    for px in pbgra.as_chunks::<4>().0 {
        let a = px[3] as f32 / 255.0;
        if a < 0.25 {
            continue;
        }
        let b = (px[0] as f32 / 255.0 / a).clamp(0.0, 1.0);
        let g = (px[1] as f32 / 255.0 / a).clamp(0.0, 1.0);
        let r = (px[2] as f32 / 255.0 / a).clamp(0.0, 1.0);
        let (h, sat, max_c) = rgb_to_hsv(r, g, b);
        let min_c = r.min(g).min(b);
        if max_c < 0.16 || min_c > 0.90 || sat < 0.20 {
            continue;
        }
        let bin = ((h * BINS as f32) as usize).min(BINS - 1);
        let weight = (sat * sat * (0.4 + 0.6 * max_c)) as f64;
        sum_r[bin] += r as f64 * weight;
        sum_g[bin] += g as f64 * weight;
        sum_b[bin] += b as f64 * weight;
        sum_w[bin] += weight;
    }

    let mut primary_bin = 0usize;
    let mut primary_w = 0.0f64;
    for (i, &w) in sum_w.iter().enumerate() {
        if w > primary_w {
            primary_w = w;
            primary_bin = i;
        }
    }

    let bin_color = |i: usize| -> ColorRgba {
        let w = sum_w[i].max(1e-6);
        lift_vibrant(
            (sum_r[i] / w) as f32,
            (sum_g[i] / w) as f32,
            (sum_b[i] / w) as f32,
        )
    };

    let primary = if primary_w > 0.01 {
        bin_color(primary_bin)
    } else {
        extract_dominant_color(pbgra)?
    };

    let mut sec_bin: Option<usize> = None;
    let mut sec_w = 0.0f64;
    if primary_w > 0.01 {
        for (i, &w) in sum_w.iter().enumerate() {
            if circular_bin_dist(i, primary_bin, BINS) >= 2 && w >= primary_w * 0.12 && w > sec_w {
                sec_w = w;
                sec_bin = Some(i);
            }
        }
    }
    let secondary = sec_bin
        .map(bin_color)
        .unwrap_or_else(|| hue_shift_rgb(primary, 0.11, 0.92, 0.92));

    let mut ter_bin: Option<usize> = None;
    let mut ter_w = 0.0f64;
    if primary_w > 0.01 {
        for (i, &w) in sum_w.iter().enumerate() {
            let far_from_primary = circular_bin_dist(i, primary_bin, BINS) >= 2;
            let far_from_sec = sec_bin.is_none_or(|sb| circular_bin_dist(i, sb, BINS) >= 1);
            if far_from_primary && far_from_sec && w >= primary_w * 0.08 && w > ter_w {
                ter_w = w;
                ter_bin = Some(i);
            }
        }
    }
    let tertiary = ter_bin
        .map(bin_color)
        .unwrap_or_else(|| hue_shift_rgb(primary, -0.10, 0.88, 0.86));

    Some([primary, secondary, tertiary])
}

/// Builds a tiny 16x12 saturated, soft-blurred PBGRA wash texture (~768 bytes) for Album Aura.
pub fn build_aura_wash(pbgra: &[u8], src_w: u32, src_h: u32, id: u64) -> Option<MediaArtwork> {
    const WASH_W: usize = 16;
    const WASH_H: usize = 12;

    if src_w == 0 || src_h == 0 || pbgra.len() < (src_w as usize * src_h as usize * 4) {
        return None;
    }
    let sw = src_w as usize;
    let sh = src_h as usize;

    let mut buf = [[0.0f32; 3]; WASH_W * WASH_H];
    for wy in 0..WASH_H {
        let y0 = wy * sh / WASH_H;
        let y1 = ((wy + 1) * sh / WASH_H).max(y0 + 1).min(sh);
        for wx in 0..WASH_W {
            let x0 = wx * sw / WASH_W;
            let x1 = ((wx + 1) * sw / WASH_W).max(x0 + 1).min(sw);
            let (mut sr, mut sg, mut sb, mut count) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let idx = (sy * sw + sx) * 4;
                    let a = pbgra[idx + 3] as f32 / 255.0;
                    if a < 0.01 {
                        continue;
                    }
                    sb += (pbgra[idx] as f32 / 255.0 / a).clamp(0.0, 1.0);
                    sg += (pbgra[idx + 1] as f32 / 255.0 / a).clamp(0.0, 1.0);
                    sr += (pbgra[idx + 2] as f32 / 255.0 / a).clamp(0.0, 1.0);
                    count += 1.0;
                }
            }
            let (mut r, mut g, mut b) = if count > 0.0 {
                (sr / count, sg / count, sb / count)
            } else {
                (0.06, 0.05, 0.08)
            };
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            r = ((luma + (r - luma) * 1.38) * 0.72).clamp(0.0, 1.0);
            g = ((luma + (g - luma) * 1.38) * 0.72).clamp(0.0, 1.0);
            b = ((luma + (b - luma) * 1.38) * 0.72).clamp(0.0, 1.0);
            buf[wy * WASH_W + wx] = [r, g, b];
        }
    }

    let mut tmp = [[0.0f32; 3]; WASH_W * WASH_H];
    for _ in 0..2 {
        for y in 0..WASH_H {
            for x in 0..WASH_W {
                let (mut ar, mut ag, mut ab) = (0.0f32, 0.0f32, 0.0f32);
                for dy in -1i32..=1 {
                    let ny = (y as i32 + dy).clamp(0, WASH_H as i32 - 1) as usize;
                    for dx in -1i32..=1 {
                        let nx = (x as i32 + dx).clamp(0, WASH_W as i32 - 1) as usize;
                        let px = buf[ny * WASH_W + nx];
                        ar += px[0];
                        ag += px[1];
                        ab += px[2];
                    }
                }
                tmp[y * WASH_W + x] = [ar / 9.0, ag / 9.0, ab / 9.0];
            }
        }
        buf = tmp;
    }

    let mut out = Vec::with_capacity(WASH_W * WASH_H * 4);
    for px in buf {
        out.push((px[2].clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push((px[1].clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push((px[0].clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(255);
    }

    Some(MediaArtwork {
        id,
        width: WASH_W as u32,
        height: WASH_H as u32,
        pbgra: out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_dominant_vibrant_color_ignoring_grey() {
        let pbgra = [128, 128, 128, 255, 20, 20, 20, 255, 140, 80, 240, 255, 140, 80, 240, 255];
        let col = extract_dominant_color(&pbgra).expect("should find vibrant color");
        assert!(col.r > col.g && col.r > col.b);
    }

    #[test]
    fn extracts_harmonic_aura_palette_and_builds_wash() {
        let dim = 16usize;
        let mut pbgra = vec![0u8; dim * dim * 4];
        for y in 0..dim {
            for x in 0..dim {
                let idx = (y * dim + x) * 4;
                if x < dim / 2 {
                    pbgra[idx] = 90;
                    pbgra[idx + 1] = 35;
                    pbgra[idx + 2] = 235;
                } else {
                    pbgra[idx] = 240;
                    pbgra[idx + 1] = 175;
                    pbgra[idx + 2] = 30;
                }
                pbgra[idx + 3] = 255;
            }
        }
        assert_eq!(extract_aura_palette(&pbgra).unwrap().len(), 3);
        let wash = build_aura_wash(&pbgra, dim as u32, dim as u32, 42).unwrap();
        assert_eq!((wash.width, wash.height, wash.id), (16, 12, 42));
    }
}
