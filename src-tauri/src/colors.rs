use crate::models::CardColors;
use crate::tools::shared_browser_client;
use image::imageops::FilterType;
use std::time::Duration;

const MAX_THUMBNAIL_BYTES: u64 = 8 * 1024 * 1024;

/// Extract a rich 2-color cinematic gradient palette from a remote thumbnail URL.
/// Fetches bytes in Rust (bypassing browser/WebView2 CORS restrictions) and decodes JPEG/PNG/WebP.
pub async fn extract_card_colors_from_url(url: &str) -> Option<CardColors> {
    let resp = shared_browser_client()
        .get(url)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    if resp.content_length().is_some_and(|len| len > MAX_THUMBNAIL_BYTES) {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_THUMBNAIL_BYTES {
        return None;
    }

    tokio::task::spawn_blocking(move || extract_card_colors_from_bytes(&bytes))
        .await
        .ok()
        .flatten()
}

pub fn extract_card_colors_from_bytes(bytes: &[u8]) -> Option<CardColors> {
    let img = image::load_from_memory(bytes).ok()?;
    // 32x18 (576 px) preserves identical 12-bucket hue accuracy at >2x lower decode/resize cost
    let small = img.resize_exact(32, 18, FilterType::Triangle).to_rgb8();
    Some(extract_palette_from_rgb_pixels(small.as_raw()))
}

#[derive(Default, Clone, Copy)]
struct HueBucket {
    r_sum: f64,
    g_sum: f64,
    b_sum: f64,
    weight_sum: f64,
}

fn extract_palette_from_rgb_pixels(raw_rgb: &[u8]) -> CardColors {
    // 12 hue buckets (30 deg each) + overall fallback
    const BUCKETS: usize = 12;
    let mut buckets = [HueBucket::default(); BUCKETS];
    let mut all_r = 0.0;
    let mut all_g = 0.0;
    let mut all_b = 0.0;
    let mut all_count = 0.0;

    for chunk in raw_rgb.chunks_exact(3) {
        let r = chunk[0] as f64;
        let g = chunk[1] as f64;
        let b = chunk[2] as f64;

        all_r += r;
        all_g += g;
        all_b += b;
        all_count += 1.0;

        let (h, s, l) = rgb_to_hsl(r, g, b);
        // Ignore near-black and near-white highlights so true colors stand out
        if l < 0.07 || l > 0.93 || s < 0.12 {
            continue;
        }
        // Favor vivid midtones
        let midtone_weight = 1.0 - ((l - 0.5).abs() * 1.4).min(0.85);
        let weight = (s.powf(1.25) * midtone_weight).max(0.05);
        let idx = (((h % 360.0) / 30.0).floor() as usize).min(BUCKETS - 1);
        buckets[idx].r_sum += r * weight;
        buckets[idx].g_sum += g * weight;
        buckets[idx].b_sum += b * weight;
        buckets[idx].weight_sum += weight;
    }

    // Find primary vibrant hue bucket
    let primary_idx = buckets
        .iter()
        .enumerate()
        .max_by(|a, b| {
            a.1.weight_sum
                .partial_cmp(&b.1.weight_sum)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .filter(|(_, b)| b.weight_sum > 0.25)
        .map(|(i, _)| i);

    let (primary_rgb, secondary_rgb) = match primary_idx {
        Some(p_idx) => {
            let pb = buckets[p_idx];
            let p_rgb = (
                pb.r_sum / pb.weight_sum,
                pb.g_sum / pb.weight_sum,
                pb.b_sum / pb.weight_sum,
            );

            // Pick a distinct secondary color bucket at least 2 buckets (~60 deg) away
            let secondary_idx = buckets
                .iter()
                .enumerate()
                .filter(|(i, b)| {
                    let dist = cyclic_distance(*i, p_idx, BUCKETS);
                    dist >= 2 && b.weight_sum > pb.weight_sum * 0.12
                })
                .max_by(|a, b| {
                    a.1.weight_sum
                        .partial_cmp(&b.1.weight_sum)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|(i, _)| i);

            let s_rgb = match secondary_idx {
                Some(s_idx) => {
                    let sb = buckets[s_idx];
                    (
                        sb.r_sum / sb.weight_sum,
                        sb.g_sum / sb.weight_sum,
                        sb.b_sum / sb.weight_sum,
                    )
                }
                None => {
                    // Single-hue thumbnail: create a harmonious shifted deeper companion tone
                    let (h, s, l) = rgb_to_hsl(p_rgb.0, p_rgb.1, p_rgb.2);
                    hsl_to_rgb((h + 24.0) % 360.0, (s * 0.85).min(1.0), (l * 0.72).max(0.08))
                }
            };

            (p_rgb, s_rgb)
        }
        None => {
            // Grayscale / neutral thumbnail
            let avg = if all_count > 0.0 {
                (all_r / all_count, all_g / all_count, all_b / all_count)
            } else {
                (140.0, 120.0, 95.0)
            };
            (avg, (avg.0 * 0.7, avg.1 * 0.72, avg.2 * 0.78))
        }
    };

    // Map into rich cinematic dark-card gradient tones (matching Figma KINO readability + vividness)
    let (h1, s1, _) = rgb_to_hsl(primary_rgb.0, primary_rgb.1, primary_rgb.2);
    let (h2, s2, _) = rgb_to_hsl(secondary_rgb.0, secondary_rgb.1, secondary_rgb.2);

    let sat1 = if s1 < 0.08 { s1 } else { s1.clamp(0.45, 0.76) };
    let sat2 = if s2 < 0.08 { s2 } else { s2.clamp(0.42, 0.72) };

    let (er, eg, eb) = hsl_to_rgb(h1, sat1, 0.20);
    let (sr, sg, sb) = hsl_to_rgb(h2, sat2, 0.12);
    let (gr, gg, gb) = hsl_to_rgb(h1, sat1, 0.28);

    CardColors {
        bg_start: format!("rgb({}, {}, {})", sr.round() as u8, sg.round() as u8, sb.round() as u8),
        bg_end: format!("rgb({}, {}, {})", er.round() as u8, eg.round() as u8, eb.round() as u8),
        glow: format!("rgba({}, {}, {}, 0.46)", gr.round() as u8, gg.round() as u8, gb.round() as u8),
    }
}

fn cyclic_distance(a: usize, b: usize, n: usize) -> usize {
    let diff = a.abs_diff(b);
    diff.min(n - diff)
}

fn rgb_to_hsl(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let rf = (r / 255.0).clamp(0.0, 1.0);
    let gf = (g / 255.0).clamp(0.0, 1.0);
    let bf = (b / 255.0).clamp(0.0, 1.0);

    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) / 2.0;

    if (max - min).abs() < f64::EPSILON {
        return (0.0, 0.0, l);
    }

    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };

    let mut h = if (max - rf).abs() < f64::EPSILON {
        (gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }
    } else if (max - gf).abs() < f64::EPSILON {
        (bf - rf) / d + 2.0
    } else {
        (rf - gf) / d + 4.0
    };
    h *= 60.0;
    (h, s, l)
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (f64, f64, f64) {
    if s <= 0.0 {
        let v = l * 255.0;
        return (v, v, v);
    }
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h_prime = (h % 360.0) / 60.0;
    let x = c * (1.0 - ((h_prime % 2.0) - 1.0).abs());
    let (r1, g1, b1) = match h_prime as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    ((r1 + m) * 255.0, (g1 + m) * 255.0, (b1 + m) * 255.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_distinct_two_color_blend() {
        // Half bright cyan-blue, half warm gold-orange
        let mut pixels = Vec::with_capacity(48 * 27 * 3);
        for i in 0..(48 * 27) {
            if i < (48 * 27) * 6 / 10 {
                pixels.extend_from_slice(&[30, 180, 235]); // cyan-blue
            } else {
                pixels.extend_from_slice(&[240, 165, 30]); // warm gold
            }
        }
        let palette = extract_palette_from_rgb_pixels(&pixels);
        assert_ne!(palette.bg_start, palette.bg_end);
        assert!(palette.bg_end.starts_with("rgb("));
        assert!(palette.glow.starts_with("rgba("));
    }

    #[test]
    fn red_and_blue_thumbnails_produce_different_palettes() {
        let red_pixels: Vec<u8> = [230u8, 40, 40].repeat(400);
        let blue_pixels: Vec<u8> = [35u8, 120, 235].repeat(400);
        let p_red = extract_palette_from_rgb_pixels(&red_pixels);
        let p_blue = extract_palette_from_rgb_pixels(&blue_pixels);
        assert_ne!(p_red.bg_end, p_blue.bg_end);
        assert_ne!(p_red.glow, p_blue.glow);
    }
}
