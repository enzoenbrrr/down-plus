use crate::colors::extract_card_colors_from_url;
use crate::downloader::{probe_hls_manifest_size, probe_hls_via_ffprobe_with_referer};
use crate::models::{MediaMeta, ProbePartialEvent, ProbedMedia};
use crate::tools::shared_browser_client;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

/// Matches mirror URLs following the pattern:
/// `https://<5-6 char domain>.<tld>/<token>/b/<slug>/<numeric_id>`
/// Example: `https://edmovo.com/0ec8355/b/edmovo/16941897`
pub fn is_sharecloudy_mirror_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim();
    let without_scheme = if let Some(rest) = trimmed.strip_prefix("https://") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        rest
    } else {
        return false;
    };

    let without_query = without_scheme
        .split(['?', '#'])
        .next()
        .unwrap_or(without_scheme);

    let mut split = without_query.splitn(2, '/');
    let host_part = split.next().unwrap_or("");
    let path_part = split.next().unwrap_or("");

    let host_no_port = host_part.split(':').next().unwrap_or("");
    let host_clean = host_no_port
        .strip_prefix("www.")
        .unwrap_or(host_no_port)
        .to_lowercase();

    let Some((domain_stem, tld)) = host_clean.split_once('.') else {
        return false;
    };
    if tld.is_empty()
        || domain_stem.len() < 4
        || domain_stem.len() > 8
        || !domain_stem.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return false;
    }

    let segments: Vec<&str> = path_part.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() != 4 {
        return false;
    }

    let token = segments[0];
    let marker = segments[1];
    let slug = segments[2];
    let numeric_id = segments[3];

    marker == "b"
        && (4..=16).contains(&token.len())
        && token.chars().all(|c| c.is_ascii_alphanumeric())
        && (4..=10).contains(&slug.len())
        && slug.chars().all(|c| c.is_ascii_alphanumeric())
        && !numeric_id.is_empty()
        && numeric_id.len() <= 16
        && numeric_id.chars().all(|c| c.is_ascii_digit())
}

pub async fn extract_sharecloudy_media(
    app: Option<&AppHandle>,
    page_url: &str,
    ffmpeg_path: Option<&Path>,
) -> Result<ProbedMedia, String> {
    let client = shared_browser_client();

    let host_resp = client
        .get(page_url)
        .timeout(Duration::from_secs(18))
        .send()
        .await
        .map_err(|e| format!("Impossible d'accéder à la page : {e}"))?;

    if !host_resp.status().is_success() {
        return Err(format!(
            "La page a renvoyé une erreur HTTP {}.",
            host_resp.status().as_u16()
        ));
    }

    let host_html = host_resp
        .text()
        .await
        .map_err(|e| format!("Impossible de lire le contenu de la page : {e}"))?;

    // 1. Check for <iframe ... src="https://sharecloudy.com/iframe/...">
    let iframe_url = find_sharecloudy_iframe_src(&host_html).ok_or_else(|| {
        "Aucun lecteur Sharecloudy (iframe) détecté sur cette page.".to_string()
    })?;

    // 2. Parse host page metadata immediately and emit a progressive partial preview
    //    before fetching the iframe player or running ffprobe on the HLS stream.
    let origin = extract_origin(page_url);
    let parsed_meta = parse_host_metadata(&host_html, origin.as_deref());
    let referer = "https://sharecloudy.com/".to_string();

    if let Some(app_handle) = app {
        if parsed_meta.title.is_some()
            || parsed_meta.poster_url.is_some()
            || parsed_meta.duration_secs.is_some()
        {
            let _ = app_handle.emit(
                "probe-partial",
                &ProbePartialEvent {
                    url: page_url.to_string(),
                    title: parsed_meta.title.clone(),
                    thumbnail: parsed_meta.poster_url.clone(),
                    uploader: None,
                    duration_secs: parsed_meta.duration_secs,
                    release_year: parsed_meta.release_year.clone(),
                    extractor: Some("Sharecloudy".to_string()),
                    aspect_ratio: Some(0.66),
                    referer: Some(referer.clone()),
                },
            );
        }
    }

    // 3. Look for .m3u8 in the host page first, otherwise fetch the Sharecloudy iframe page
    let (m3u8_url, iframe_label) = match find_m3u8_url(&host_html) {
        Some(url) => (url, None),
        None => {
            let mut req = client.get(&iframe_url).timeout(Duration::from_secs(18));
            if let Some(ref orig) = origin {
                req = req.header("Referer", format!("{orig}/"));
            }
            let iframe_resp = req
                .send()
                .await
                .map_err(|e| format!("Impossible de charger le lecteur Sharecloudy : {e}"))?;
            if !iframe_resp.status().is_success() {
                return Err(format!(
                    "Le lecteur Sharecloudy a renvoyé une erreur HTTP {}.",
                    iframe_resp.status().as_u16()
                ));
            }
            let iframe_html = iframe_resp
                .text()
                .await
                .map_err(|e| format!("Impossible de lire le lecteur Sharecloudy : {e}"))?;

            let found_m3u8 = find_m3u8_url(&iframe_html).ok_or_else(|| {
                "Aucun flux .m3u8 trouvé dans la page Sharecloudy.".to_string()
            })?;
            let label = find_source_quality_label(&iframe_html);
            (found_m3u8, label)
        }
    };

    let title = parsed_meta
        .title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Film Sharecloudy".to_string());

    // 4. In parallel: extract 2-color card palette from poster, probe HLS resolution/FPS,
    //    and estimate real HLS download size from manifest bandwidth / segment HEAD sampling.
    let (card_colors, hls_probe, (m3u8_dur, m3u8_bytes)) = tokio::join!(
        async {
            match parsed_meta.poster_url.as_deref() {
                Some(poster) => extract_card_colors_from_url(poster).await,
                None => None,
            }
        },
        probe_hls_via_ffprobe_with_referer(ffmpeg_path, &m3u8_url, Some(&referer)),
        probe_hls_manifest_size(&m3u8_url, Some(&referer), parsed_meta.duration_secs)
    );

    let detected_quality = hls_probe
        .as_ref()
        .and_then(|p| p.quality.clone())
        .or(iframe_label);
    let detected_fps = hls_probe.as_ref().and_then(|p| p.fps.clone());
    let final_duration = parsed_meta
        .duration_secs
        .or_else(|| hls_probe.as_ref().and_then(|p| p.duration))
        .or(m3u8_dur);

    let mut fps_by_quality = HashMap::new();
    if let (Some(ref q), Some(ref f)) = (&detected_quality, &detected_fps) {
        fps_by_quality.insert(q.clone(), vec![f.clone()]);
    }

    let mut video_sizes = HashMap::new();
    let final_est_bytes = m3u8_bytes.or_else(|| {
        hls_probe.as_ref().and_then(|p| p.estimated_bytes)
    });
    if let Some(est_bytes) = final_est_bytes {
        video_sizes.insert("Max".to_string(), est_bytes);
        if let Some(ref q) = detected_quality {
            video_sizes.insert(q.clone(), est_bytes);
            if let Some(ref f) = detected_fps {
                video_sizes.insert(format!("{q}|{f}"), est_bytes);
            }
        }
    }
    let audio_sizes = crate::downloader::build_audio_size_estimates(final_duration, None);

    Ok(ProbedMedia {
        url: m3u8_url,
        title: title.clone(),
        thumbnail: parsed_meta.poster_url,
        meta: MediaMeta {
            uploader: None,
            view_count: None,
            like_count: None,
            duration_secs: final_duration,
            release_year: parsed_meta.release_year,
            genre: parsed_meta.genre,
            extractor: Some("Sharecloudy".to_string()),
            aspect_ratio: parsed_meta.aspect_ratio.or(Some(2.0 / 3.0)),
        },
        card_colors,
        available_qualities: detected_quality.clone().into_iter().collect(),
        available_fps: detected_fps.clone().into_iter().collect(),
        fps_by_quality,
        max_quality: detected_quality,
        max_fps: detected_fps,
        video_sizes,
        audio_sizes,
        referer: Some(referer),
        custom_filename: Some(title),
    })
}

/// Zero-allocation ASCII case-insensitive substring search (needle must be lowercase ASCII).
fn find_ascii_ci(haystack: &str, lower_needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = lower_needle.as_bytes();
    if n.is_empty() {
        return Some(0);
    }
    if n.len() > h.len() {
        return None;
    }
    let first = n[0];
    let limit = h.len() - n.len();
    for i in 0..=limit {
        if h[i].to_ascii_lowercase() == first
            && h[i..i + n.len()].eq_ignore_ascii_case(n)
        {
            return Some(i);
        }
    }
    None
}

pub fn find_sharecloudy_iframe_src(html: &str) -> Option<String> {
    let mut search_from = 0;

    while let Some(rel_idx) = find_ascii_ci(&html[search_from..], "<iframe") {
        let tag_start = search_from + rel_idx;
        let tag_end = match html[tag_start..].find('>') {
            Some(off) => tag_start + off + 1,
            None => break,
        };
        let tag = &html[tag_start..tag_end];
        if let Some(src) = extract_attr(tag, "src") {
            let prefix_https = "https://sharecloudy.com/iframe/";
            let prefix_http = "http://sharecloudy.com/iframe/";
            if src
                .get(..prefix_https.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(prefix_https))
                || src
                    .get(..prefix_http.len())
                    .is_some_and(|p| p.eq_ignore_ascii_case(prefix_http))
            {
                return Some(src);
            }
        }
        search_from = tag_end;
    }

    None
}

pub fn find_m3u8_url(text: &str) -> Option<String> {
    let normalized = text.replace(r"\/", "/");
    let bytes = normalized.as_bytes();
    let mut cursor = 0;

    while let Some(rel) = normalized[cursor..].find(".m3u8") {
        let ext_pos = cursor + rel;

        // Walk backward to find the start of the http:// or https:// URL
        let prefix_slice = &normalized[..ext_pos];
        let http_start = prefix_slice
            .rfind("https://")
            .or_else(|| prefix_slice.rfind("http://"));

        if let Some(start) = http_start {
            // Ensure there are no whitespace/quote/tag delimiters between start and .m3u8
            let between = &normalized[start..ext_pos];
            if !between
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')'))
            {
                // Walk forward past .m3u8 to include any query string (?token=...)
                let mut end = ext_pos + 5;
                while end < bytes.len() {
                    let ch = bytes[end] as char;
                    if ch.is_whitespace() || matches!(ch, '"' | '\'' | '<' | '>' | '\\' | ')' | '}') {
                        break;
                    }
                    end += 1;
                }
                let candidate = normalized[start..end].trim().to_string();
                if candidate.starts_with("http://") || candidate.starts_with("https://") {
                    return Some(candidate);
                }
            }
        }

        cursor = ext_pos + 5;
    }

    None
}

fn find_source_quality_label(html: &str) -> Option<String> {
    let idx = find_ascii_ci(html, "label:")?;
    let tail = &html[idx + 6..];
    let trimmed = tail.trim_start();
    let quote = trimmed.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let rest = &trimmed[1..];
    let end = rest.find(quote)?;
    let raw = rest[..end].trim().to_uppercase();
    match raw.as_str() {
        "4K" | "2160P" => Some("4K".to_string()),
        "2K" | "1440P" => Some("2K".to_string()),
        "HD" | "FHD" | "1080P" => Some("HD".to_string()),
        "720P" => Some("720p".to_string()),
        "480P" => Some("480p".to_string()),
        "360P" => Some("360p".to_string()),
        _ => None,
    }
}

#[derive(Debug, Default)]
struct ParsedHostMetadata {
    title: Option<String>,
    release_year: Option<String>,
    duration_secs: Option<f64>,
    genre: Option<String>,
    poster_url: Option<String>,
    aspect_ratio: Option<f64>,
}

fn parse_host_metadata(html: &str, origin: Option<&str>) -> ParsedHostMetadata {
    let mut meta = ParsedHostMetadata::default();

    // Narrow to the `fh__identite` block when present (matches user's selector path)
    let identite_slice = match find_class_start(html, "fh__identite") {
        Some(pos) => &html[pos..],
        None => html,
    };

    // Poster image: fh__identite > a > img[src]
    if let Some(a_rel) = find_tag_start(identite_slice, "a") {
        let after_a = &identite_slice[a_rel..];
        let a_end = after_a.find("</a>").unwrap_or(after_a.len().min(1200));
        let a_block = &after_a[..a_end];
        if let Some(img_rel) = find_tag_start(a_block, "img") {
            let img_tail = &a_block[img_rel..];
            if let Some(gt) = img_tail.find('>') {
                let img_tag = &img_tail[..=gt];
                if let Some(src) = extract_attr(img_tag, "src") {
                    meta.poster_url = Some(resolve_url(&src, origin));
                }
                let w = extract_attr(img_tag, "width").and_then(|s| s.parse::<f64>().ok());
                let h = extract_attr(img_tag, "height").and_then(|s| s.parse::<f64>().ok());
                if let (Some(w), Some(h)) = (w, h) {
                    if w > 0.0 && h > 0.0 {
                        meta.aspect_ratio = Some(w / h);
                    }
                }
            }
        }
    }

    // Text section: fh__identite > fh__texte
    let texte_slice = match find_class_start(identite_slice, "fh__texte") {
        Some(pos) => &identite_slice[pos..],
        None => identite_slice,
    };

    // Title: fh__texte > h1
    if let Some(h1_inner) = extract_first_tag_inner(texte_slice, "h1") {
        let clean = decode_html_entities(&strip_tags(&h1_inner)).trim().to_string();
        if !clean.is_empty() {
            meta.title = Some(clean);
        }
    }

    // Optional Genre: p.genres > a.genre
    if let Some(g_pos) = find_class_start(texte_slice, "genres") {
        let g_slice = &texte_slice[g_pos..];
        if let Some(p_end) = g_slice.find("</p>") {
            if let Some(a_inner) = extract_first_tag_inner(&g_slice[..p_end], "a") {
                let clean = decode_html_entities(&strip_tags(&a_inner)).trim().to_string();
                if !clean.is_empty() {
                    meta.genre = Some(clean);
                }
            }
        }
    }

    // Facts: fh__texte > p.faits > span:nth-child(1) (date), span:nth-child(2) (duration)
    if let Some(f_pos) = find_class_start(texte_slice, "faits") {
        let f_slice = &texte_slice[f_pos..];
        let p_end = f_slice.find("</p>").unwrap_or(f_slice.len().min(600));
        let spans = extract_all_tag_inners(&f_slice[..p_end], "span");

        if let Some(first) = spans.first() {
            let date_text = decode_html_entities(&strip_tags(first)).trim().to_string();
            if !date_text.is_empty() {
                meta.release_year = Some(date_text);
            }
        }
        if let Some(second) = spans.get(1) {
            let dur_text = decode_html_entities(&strip_tags(second)).trim().to_string();
            meta.duration_secs = parse_french_duration(&dur_text);
        }
    }

    meta
}

pub fn parse_french_duration(raw: &str) -> Option<f64> {
    let s = raw.trim().to_lowercase();
    if s.is_empty() {
        return None;
    }

    // Format "1 h 55", "1h 38m", "2h05", "1 h 05 min"
    if let Some(h_idx) = s.find('h') {
        let hours_str: String = s[..h_idx].chars().filter(|c| c.is_ascii_digit()).collect();
        let mins_str: String = s[h_idx + 1..]
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        let hours = hours_str.parse::<u64>().ok()?;
        let mins = if mins_str.is_empty() {
            0
        } else {
            mins_str.parse::<u64>().unwrap_or(0)
        };
        return Some(((hours * 60 + mins) * 60) as f64);
    }

    // Format "95 min" or "95m"
    if s.contains("min") || s.ends_with('m') {
        let mins_str: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
        let mins = mins_str.parse::<u64>().ok()?;
        return Some((mins * 60) as f64);
    }

    // Format "HH:MM:SS" or "MM:SS"
    let colon_parts: Vec<&str> = s.split(':').collect();
    if colon_parts.len() == 3 {
        let h = colon_parts[0].trim().parse::<u64>().ok()?;
        let m = colon_parts[1].trim().parse::<u64>().ok()?;
        let sec = colon_parts[2].trim().parse::<u64>().ok()?;
        return Some((h * 3600 + m * 60 + sec) as f64);
    } else if colon_parts.len() == 2 {
        let m = colon_parts[0].trim().parse::<u64>().ok()?;
        let sec = colon_parts[1].trim().parse::<u64>().ok()?;
        return Some((m * 60 + sec) as f64);
    }

    None
}

fn extract_origin(url: &str) -> Option<String> {
    let scheme_end = url.find("://")?;
    let after_scheme = &url[scheme_end + 3..];
    let host_end = after_scheme.find('/').unwrap_or(after_scheme.len());
    Some(url[..scheme_end + 3 + host_end].to_string())
}

fn resolve_url(raw: &str, origin: Option<&str>) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if trimmed.starts_with("//") {
        format!("https:{trimmed}")
    } else if trimmed.starts_with('/') {
        match origin {
            Some(orig) => format!("{orig}{trimmed}"),
            None => trimmed.to_string(),
        }
    } else {
        trimmed.to_string()
    }
}

fn find_class_start(html: &str, class_name: &str) -> Option<usize> {
    let needle = format!("class=\"{class_name}");
    if let Some(pos) = html.find(&needle) {
        return Some(pos);
    }
    let needle_mid = format!(" {class_name}\"");
    if let Some(pos) = html.find(&needle_mid) {
        return Some(pos);
    }
    let needle_space = format!(" {class_name} ");
    html.find(&needle_space)
}

fn find_tag_start(html: &str, tag: &str) -> Option<usize> {
    let open = format!("<{}", tag.to_ascii_lowercase());
    let bytes = html.as_bytes();
    let mut from = 0;
    while let Some(rel) = find_ascii_ci(&html[from..], &open) {
        let idx = from + rel;
        let next_byte = bytes.get(idx + open.len()).copied();
        if matches!(next_byte, Some(b' ' | b'>' | b'/' | b'\t' | b'\n' | b'\r')) {
            return Some(idx);
        }
        from = idx + open.len();
    }
    None
}

fn extract_first_tag_inner(html: &str, tag: &str) -> Option<String> {
    let start = find_tag_start(html, tag)?;
    let tail = &html[start..];
    let gt = tail.find('>')?;
    let inner_start = gt + 1;
    let close_tag = format!("</{}>", tag.to_ascii_lowercase());
    let close_rel = find_ascii_ci(&tail[inner_start..], &close_tag)?;
    Some(tail[inner_start..inner_start + close_rel].to_string())
}

fn extract_all_tag_inners(html: &str, tag: &str) -> Vec<String> {
    let mut results = Vec::new();
    let mut cursor = 0;
    let close_tag = format!("</{}>", tag.to_ascii_lowercase());
    while cursor < html.len() {
        let slice = &html[cursor..];
        let Some(rel_start) = find_tag_start(slice, tag) else {
            break;
        };
        let tail = &slice[rel_start..];
        let Some(gt) = tail.find('>') else {
            break;
        };
        let inner_start = gt + 1;
        let Some(close_rel) = find_ascii_ci(&tail[inner_start..], &close_tag) else {
            break;
        };
        results.push(tail[inner_start..inner_start + close_rel].to_string());
        cursor += rel_start + inner_start + close_rel + close_tag.len();
    }
    results
}

fn extract_attr(tag: &str, attr_name: &str) -> Option<String> {
    let needle = format!("{}=", attr_name.to_ascii_lowercase());
    let bytes = tag.as_bytes();
    let mut from = 0;
    while let Some(rel) = find_ascii_ci(&tag[from..], &needle) {
        let idx = from + rel;
        let valid_boundary = idx == 0
            || bytes[idx - 1].is_ascii_whitespace()
            || bytes[idx - 1] == b'<';
        if valid_boundary {
            let val_start = idx + needle.len();
            let rest = &tag[val_start..];
            let first = rest.chars().next()?;
            if first == '"' || first == '\'' {
                let inner = &rest[1..];
                let end = inner.find(first)?;
                return Some(decode_html_entities(&inner[..end]));
            } else {
                let end = rest
                    .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                    .unwrap_or(rest.len());
                return Some(decode_html_entities(&rest[..end]));
            }
        }
        from = idx + needle.len();
    }
    None
}

fn strip_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn decode_html_entities(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&rsquo;", "’")
        .replace("&lsquo;", "‘")
        .replace("&ndash;", "–")
        .replace("&mdash;", "—")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_variable_mirror_urls_and_rejects_others() {
        assert!(is_sharecloudy_mirror_url("https://edmovo.com/0ec8355/b/edmovo/16941897"));
        assert!(is_sharecloudy_mirror_url("https://abxyz.net/9af01bc/b/abxyz/482910"));
        assert!(is_sharecloudy_mirror_url("https://movix2.fr/12ab34c/b/movix2/999/?ref=1"));
        assert!(!is_sharecloudy_mirror_url("https://www.youtube.com/watch?v=jNQXAC9IVRw"));
        assert!(!is_sharecloudy_mirror_url("https://edmovo.com/0ec8355/a/edmovo/16941897"));
        assert!(!is_sharecloudy_mirror_url("https://edmovo.com/0ec8355/b/edmovo/notanumber"));
    }

    #[test]
    fn extracts_iframe_m3u8_and_host_metadata() {
        let host_html = r#"
        <body>
          <div class="fh fh--1 fh--acc-image lecture--literata fh--o2">
            <div class="fh__identite">
              <a class="grande-affiche" href="https://image.tmdb.org/t/p/w780/poster.jpg">
                <img src="https://image.tmdb.org/t/p/w500/poster.jpg" width="500" height="750" alt="">
              </a>
              <div class="fh__texte">
                <p class="genres"><a class="genre" href="/0ec8355/c/edmovo/6/0">Comédie</a></p>
                <h1 class="titre-lettres etroit">Ni vue, ni connue</h1>
                <p class="faits"><span>2026</span><span>1 h 55</span><span class="de">Un film de Marc Fitoussi</span></p>
              </div>
            </div>
            <iframe src="https://sharecloudy.com/iframe/5e728462" allowfullscreen></iframe>
          </div>
        </body>
        "#;

        assert_eq!(
            find_sharecloudy_iframe_src(host_html).as_deref(),
            Some("https://sharecloudy.com/iframe/5e728462")
        );

        let meta = parse_host_metadata(host_html, Some("https://edmovo.com"));
        assert_eq!(meta.title.as_deref(), Some("Ni vue, ni connue"));
        assert_eq!(meta.release_year.as_deref(), Some("2026"));
        assert_eq!(meta.duration_secs, Some(6900.0));
        assert_eq!(meta.genre.as_deref(), Some("Comédie"));
        assert_eq!(
            meta.poster_url.as_deref(),
            Some("https://image.tmdb.org/t/p/w500/poster.jpg")
        );
        assert!((meta.aspect_ratio.unwrap() - (500.0 / 750.0)).abs() < 0.001);

        let iframe_js = r#"sources: [{ file: "https://tapi265724.tapirov.com/files/aa/QXxXQZGkPjguB8nQZFqx81wAD1TajUxVoj7.m3u8", label: "HD" }]"#;
        assert_eq!(
            find_m3u8_url(iframe_js).as_deref(),
            Some("https://tapi265724.tapirov.com/files/aa/QXxXQZGkPjguB8nQZFqx81wAD1TajUxVoj7.m3u8")
        );
        assert_eq!(find_source_quality_label(iframe_js).as_deref(), Some("HD"));
    }

    #[test]
    fn parses_french_durations() {
        assert_eq!(parse_french_duration("1 h 55"), Some(6900.0));
        assert_eq!(parse_french_duration("1h 38m"), Some(5880.0));
        assert_eq!(parse_french_duration("2h05"), Some(7500.0));
        assert_eq!(parse_french_duration("95 min"), Some(5700.0));
    }
}
