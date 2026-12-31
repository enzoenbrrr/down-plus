use crate::colors::extract_card_colors_from_url;
use crate::downloader::{probe_hls_manifest_size, probe_hls_via_ffprobe_with_referer};
use crate::models::{MediaMeta, ProbeEpisodeMetaEvent, ProbePartialEvent, ProbedEpisode, ProbedMedia};
use crate::tools::shared_browser_client;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

/// Generation counter to cancel stale background episode-metadata probes when a new URL is probed.
static SERIES_PROBE_GEN: AtomicU64 = AtomicU64::new(0);

/// Matches direct Sharecloudy iframe URLs (`https://sharecloudy.com/iframe/<lecteur>`).
pub fn is_sharecloudy_iframe_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim();
    let prefix_https = "https://sharecloudy.com/iframe/";
    let prefix_http = "http://sharecloudy.com/iframe/";
    let rest = if trimmed
        .get(..prefix_https.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(prefix_https))
    {
        &trimmed[prefix_https.len()..]
    } else if trimmed
        .get(..prefix_http.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(prefix_http))
    {
        &trimmed[prefix_http.len()..]
    } else {
        return false;
    };
    !rest.trim_matches('/').is_empty()
}

/// Matches mirror URLs following the pattern:
/// `https://<4-8 char domain>.<tld>/<token>/<b|s>/<slug>/<numeric_id>[/<season>]`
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
    if segments.len() != 4 && segments.len() != 5 {
        return false;
    }

    let token = segments[0];
    let marker = segments[1];
    let slug = segments[2];
    let numeric_id = segments[3];
    let extra_season_ok = segments
        .get(4)
        .is_none_or(|s| !s.is_empty() && s.len() <= 6 && s.chars().all(|c| c.is_ascii_digit()));

    (marker == "b" || marker == "s")
        && (4..=16).contains(&token.len())
        && token.chars().all(|c| c.is_ascii_alphanumeric())
        && (4..=10).contains(&slug.len())
        && slug.chars().all(|c| c.is_ascii_alphanumeric())
        && !numeric_id.is_empty()
        && numeric_id.len() <= 16
        && numeric_id.chars().all(|c| c.is_ascii_digit())
        && extra_season_ok
}

/// Fetches a Sharecloudy iframe URL (`https://sharecloudy.com/iframe/<lecteur>`)
/// and extracts its `.m3u8` stream URL plus optional source quality label.
pub async fn resolve_sharecloudy_iframe_stream(
    iframe_url: &str,
    referer: Option<&str>,
) -> Result<(String, Option<String>), String> {
    let client = shared_browser_client();
    let mut req = client.get(iframe_url).timeout(Duration::from_secs(18));
    if let Some(ref_hdr) = referer.filter(|s| !s.trim().is_empty()) {
        req = req.header("Referer", ref_hdr);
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

    let found_m3u8 = find_m3u8_url(&iframe_html)
        .ok_or_else(|| "Aucun flux .m3u8 trouvé dans la page Sharecloudy.".to_string())?;
    let label = find_source_quality_label(&iframe_html);
    Ok((found_m3u8, label))
}

pub async fn extract_sharecloudy_media(
    app: Option<&AppHandle>,
    page_url: &str,
    ffmpeg_path: Option<&Path>,
) -> Result<ProbedMedia, String> {
    let referer = "https://sharecloudy.com/".to_string();

    // Direct Sharecloudy iframe URL (e.g. pasted directly or single episode link)
    if is_sharecloudy_iframe_url(page_url) {
        let (m3u8_url, iframe_label) = resolve_sharecloudy_iframe_stream(page_url, Some(&referer)).await?;
        let (hls_probe, (m3u8_dur, m3u8_bytes)) = tokio::join!(
            probe_hls_via_ffprobe_with_referer(ffmpeg_path, &m3u8_url, Some(&referer)),
            probe_hls_manifest_size(&m3u8_url, Some(&referer), None)
        );
        let detected_quality = hls_probe
            .as_ref()
            .and_then(|p| p.quality.clone())
            .or(iframe_label);
        let detected_fps = hls_probe.as_ref().and_then(|p| p.fps.clone());
        let final_duration = hls_probe.as_ref().and_then(|p| p.duration).or(m3u8_dur);

        let mut fps_by_quality = HashMap::new();
        if let (Some(ref q), Some(ref f)) = (&detected_quality, &detected_fps) {
            fps_by_quality.insert(q.clone(), vec![f.clone()]);
        }
        let mut video_sizes = HashMap::new();
        if let Some(est_bytes) = m3u8_bytes.or_else(|| hls_probe.as_ref().and_then(|p| p.estimated_bytes)) {
            video_sizes.insert("Max".to_string(), est_bytes);
            if let Some(ref q) = detected_quality {
                video_sizes.insert(q.clone(), est_bytes);
                if let Some(ref f) = detected_fps {
                    video_sizes.insert(format!("{q}|{f}"), est_bytes);
                }
            }
        }
        let audio_sizes = crate::downloader::build_audio_size_estimates(final_duration, None);

        return Ok(ProbedMedia {
            url: m3u8_url,
            title: "Vidéo Sharecloudy".to_string(),
            thumbnail: None,
            meta: MediaMeta {
                uploader: None,
                view_count: None,
                like_count: None,
                duration_secs: final_duration,
                release_year: None,
                genre: None,
                extractor: Some("Sharecloudy".to_string()),
                aspect_ratio: Some(16.0 / 9.0),
            },
            card_colors: None,
            available_qualities: detected_quality.clone().into_iter().collect(),
            available_fps: detected_fps.clone().into_iter().collect(),
            fps_by_quality,
            max_quality: detected_quality,
            max_fps: detected_fps,
            video_sizes,
            audio_sizes,
            referer: Some(referer),
            custom_filename: None,
            episodes: Vec::new(),
            coflix: None,
            playlist: None,
        });
    }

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

    // 1. Parse host page metadata immediately and emit a progressive partial preview
    //    before fetching any iframe player or running ffprobe on HLS streams.
    let origin = extract_origin(page_url);
    let parsed_meta = parse_host_metadata(&host_html, origin.as_deref());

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
                    aspect_ratio: parsed_meta.aspect_ratio.or(Some(0.66)),
                    referer: Some(referer.clone()),
                },
            );
        }
    }

    // 2. Check for series episodes via elements having class `ep__b` (with data-episode & data-lecteur).
    //    If non-empty -> series mode; if empty -> standard single-movie flow unchanged.
    let mut episodes = find_sharecloudy_episodes(&host_html);
    if !episodes.is_empty() {
        let title = parsed_meta
            .title
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Série Sharecloudy".to_string());

        let first_iframe = episodes[0].iframe_url.clone();
        let iframe_referer = origin.as_deref().map(|o| format!("{o}/"));

        // In parallel: extract 2-color card palette from poster and probe the first episode's
        // Sharecloudy iframe so quality/FPS/duration/size reflect the episode's real stream specs.
        let (card_colors, first_probe) = tokio::join!(
            async {
                match parsed_meta.poster_url.as_deref() {
                    Some(poster) => extract_card_colors_from_url(poster).await,
                    None => None,
                }
            },
            async {
                let (m3u8_url, iframe_label) =
                    resolve_sharecloudy_iframe_stream(&first_iframe, iframe_referer.as_deref())
                        .await
                        .ok()?;
                let (hls_probe, (m3u8_dur, m3u8_bytes)) = tokio::join!(
                    probe_hls_via_ffprobe_with_referer(ffmpeg_path, &m3u8_url, Some(&referer)),
                    probe_hls_manifest_size(&m3u8_url, Some(&referer), None)
                );
                Some((m3u8_url, iframe_label, hls_probe, m3u8_dur, m3u8_bytes))
            }
        );

        let mut detected_quality = None;
        let mut detected_fps = None;
        let mut final_duration = parsed_meta.duration_secs;
        let mut fps_by_quality = HashMap::new();
        let mut video_sizes = HashMap::new();

        episodes[0].meta_probed = true;
        if let Some((m3u8_url, iframe_label, hls_probe, m3u8_dur, m3u8_bytes)) = first_probe {
            let ep0_dur = m3u8_dur.or_else(|| hls_probe.as_ref().and_then(|p| p.duration));
            let ep0_bytes =
                m3u8_bytes.or_else(|| hls_probe.as_ref().and_then(|p| p.estimated_bytes));
            episodes[0].stream_url = Some(m3u8_url);
            episodes[0].duration_secs = ep0_dur;
            episodes[0].estimated_bytes = ep0_bytes;

            detected_quality = hls_probe
                .as_ref()
                .and_then(|p| p.quality.clone())
                .or(iframe_label);
            detected_fps = hls_probe.as_ref().and_then(|p| p.fps.clone());
            final_duration = final_duration.or(ep0_dur);

            if let (Some(ref q), Some(ref f)) = (&detected_quality, &detected_fps) {
                fps_by_quality.insert(q.clone(), vec![f.clone()]);
            }
            if let Some(est_bytes) = ep0_bytes {
                video_sizes.insert("Max".to_string(), est_bytes);
                if let Some(ref q) = detected_quality {
                    video_sizes.insert(q.clone(), est_bytes);
                    if let Some(ref f) = detected_fps {
                        video_sizes.insert(format!("{q}|{f}"), est_bytes);
                    }
                }
            }
        }

        // Probe the remaining episodes' independent duration & size progressively in the
        // background (4 concurrent lightweight HTTP manifest probes) so the episode list
        // renders immediately and each row fills in live as soon as its manifest resolves.
        if let Some(app_handle) = app {
            if episodes.len() > 1 {
                let probe_gen = SERIES_PROBE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
                let bg_app = app_handle.clone();
                let bg_page_url = page_url.to_string();
                let bg_iframe_ref = iframe_referer.clone();
                let bg_hls_ref = referer.clone();
                let remaining: Vec<(String, String)> = episodes[1..]
                    .iter()
                    .map(|ep| (ep.lecteur_id.clone(), ep.iframe_url.clone()))
                    .collect();

                tokio::spawn(async move {
                    let sem = Arc::new(tokio::sync::Semaphore::new(4));
                    let mut handles = Vec::with_capacity(remaining.len());

                    for (lecteur_id, iframe_url) in remaining {
                        if SERIES_PROBE_GEN.load(Ordering::SeqCst) != probe_gen {
                            break;
                        }
                        let Ok(permit) = Arc::clone(&sem).acquire_owned().await else {
                            break;
                        };
                        if SERIES_PROBE_GEN.load(Ordering::SeqCst) != probe_gen {
                            drop(permit);
                            break;
                        }

                        let app_c = bg_app.clone();
                        let page_url_c = bg_page_url.clone();
                        let iframe_ref_c = bg_iframe_ref.clone();
                        let hls_ref_c = bg_hls_ref.clone();

                        handles.push(tokio::spawn(async move {
                            let _permit = permit;
                            if SERIES_PROBE_GEN.load(Ordering::SeqCst) != probe_gen {
                                return;
                            }
                            let (dur, bytes, stream_url) = match resolve_sharecloudy_iframe_stream(
                                &iframe_url,
                                iframe_ref_c.as_deref(),
                            )
                            .await
                            {
                                Ok((m3u8_url, _)) => {
                                    if SERIES_PROBE_GEN.load(Ordering::SeqCst) != probe_gen {
                                        return;
                                    }
                                    let (d, b) = probe_hls_manifest_size(
                                        &m3u8_url,
                                        Some(&hls_ref_c),
                                        None,
                                    )
                                    .await;
                                    (d, b, Some(m3u8_url))
                                }
                                Err(_) => (None, None, None),
                            };

                            if SERIES_PROBE_GEN.load(Ordering::SeqCst) == probe_gen {
                                let _ = app_c.emit(
                                    "probe-episode-meta",
                                    &ProbeEpisodeMetaEvent {
                                        url: page_url_c,
                                        lecteur_id,
                                        duration_secs: dur,
                                        estimated_bytes: bytes,
                                        stream_url,
                                        done: true,
                                    },
                                );
                            }
                        }));
                    }

                    for h in handles {
                        let _ = h.await;
                    }
                });
            }
        } else {
            for ep in episodes.iter_mut().skip(1) {
                ep.meta_probed = true;
            }
        }

        let audio_sizes = crate::downloader::build_audio_size_estimates(final_duration, None);

        return Ok(ProbedMedia {
            url: page_url.to_string(),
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
            episodes,
            coflix: None,
            playlist: None,
        });
    }

    // 3. Movie mode (no `ep__b` episodes): check for <iframe ... src="https://sharecloudy.com/iframe/...">
    let iframe_url = find_sharecloudy_iframe_src(&host_html).ok_or_else(|| {
        "Aucun lecteur Sharecloudy (iframe) détecté sur cette page.".to_string()
    })?;

    // Look for .m3u8 in the host page first, otherwise fetch the Sharecloudy iframe page
    let (m3u8_url, iframe_label) = match find_m3u8_url(&host_html) {
        Some(url) => (url, None),
        None => {
            let iframe_referer = origin.as_deref().map(|o| format!("{o}/"));
            resolve_sharecloudy_iframe_stream(&iframe_url, iframe_referer.as_deref()).await?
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
        episodes: Vec::new(),
        coflix: None,
        playlist: None,
    })
}

/// Scans HTML for elements matching `document.getElementsByClassName("ep__b")`
/// and extracts each episode's `data-episode` and `data-lecteur` attributes to
/// construct `https://sharecloudy.com/iframe/<data-lecteur>`.
pub fn find_sharecloudy_episodes(html: &str) -> Vec<ProbedEpisode> {
    let mut episodes: Vec<(usize, ProbedEpisode)> = Vec::new();
    let mut seen_lecteurs: HashSet<String> = HashSet::new();
    let mut cursor = 0;

    while let Some(rel_lt) = html[cursor..].find('<') {
        let tag_start = cursor + rel_lt;
        let rest = &html[tag_start..];
        let Some(gt_rel) = rest.find('>') else {
            break;
        };
        let tag_end = tag_start + gt_rel + 1;
        let tag = &html[tag_start..tag_end];
        cursor = tag_end;

        // Skip closing tags, comments, doctypes
        if tag.starts_with("</") || tag.starts_with("<!") || tag.starts_with("<?") {
            continue;
        }

        // Fast pre-check before attribute parsing
        if !tag.contains("ep__b") {
            continue;
        }

        let Some(class_attr) = extract_attr(tag, "class") else {
            continue;
        };
        if !class_attr.split_ascii_whitespace().any(|c| c == "ep__b") {
            continue;
        }

        let Some(lecteur_raw) = extract_attr(tag, "data-lecteur") else {
            continue;
        };
        let lecteur = lecteur_raw.trim().to_string();
        if lecteur.is_empty() || !seen_lecteurs.insert(lecteur.clone()) {
            continue;
        }

        let iframe_url = if lecteur.starts_with("http://") || lecteur.starts_with("https://") {
            lecteur.clone()
        } else {
            format!(
                "https://sharecloudy.com/iframe/{}",
                lecteur.trim_start_matches('/')
            )
        };

        let ep_num_raw = extract_attr(tag, "data-episode")
            .unwrap_or_default()
            .trim()
            .to_string();
        let number = if ep_num_raw.is_empty() {
            (episodes.len() + 1).to_string()
        } else {
            ep_num_raw
        };

        // Extract optional informative inner text (skip if it's purely the episode number)
        let tag_name = tag[1..]
            .split(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut label = String::new();
        if !tag_name.is_empty() && !tag.ends_with("/>") {
            let close_tag = format!("</{tag_name}>");
            if let Some(close_rel) = find_ascii_ci(&html[tag_end..html.len().min(tag_end + 400)], &close_tag) {
                let raw_inner = &html[tag_end..tag_end + close_rel];
                let clean_inner = decode_html_entities(&strip_tags(raw_inner))
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let trimmed_lower = clean_inner.to_lowercase();
                let num_lower = number.to_lowercase();
                let is_redundant = clean_inner.is_empty()
                    || trimmed_lower == num_lower
                    || trimmed_lower == format!("0{num_lower}")
                    || trimmed_lower == format!("e{num_lower}")
                    || trimmed_lower == format!("ep {num_lower}")
                    || trimmed_lower == format!("ep. {num_lower}")
                    || trimmed_lower == format!("épisode {num_lower}")
                    || trimmed_lower == format!("episode {num_lower}");
                if !is_redundant {
                    label = clean_inner;
                }
            }
        }

        let order_idx = episodes.len();
        episodes.push((
            order_idx,
            ProbedEpisode {
                number,
                label,
                lecteur_id: lecteur,
                iframe_url,
                stream_url: None,
                duration_secs: None,
                estimated_bytes: None,
                meta_probed: false,
            },
        ));
    }

    // Sort naturally by numeric episode number while preserving DOM order for ties
    episodes.sort_by(|(idx_a, a), (idx_b, b)| {
        let num_a = parse_leading_episode_int(&a.number);
        let num_b = parse_leading_episode_int(&b.number);
        match (num_a, num_b) {
            (Some(na), Some(nb)) => na.cmp(&nb).then_with(|| idx_a.cmp(idx_b)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => idx_a.cmp(idx_b),
        }
    });

    episodes.into_iter().map(|(_, ep)| ep).collect()
}

fn parse_leading_episode_int(raw: &str) -> Option<u32> {
    let digits: String = raw
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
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

    #[test]
    fn detects_sharecloudy_series_episodes_and_ignores_movies() {
        let movie_html = r#"<div class="ep__box"><iframe src="https://sharecloudy.com/iframe/5e728462"></iframe></div>"#;
        assert!(find_sharecloudy_episodes(movie_html).is_empty());

        let series_html = r#"
        <div class="episodes">
          <button class="ep__b" data-episode="10" data-lecteur="lect10">10</button>
          <button class="ep__b active" data-episode="2" data-lecteur="lect02">Épisode 2 : Le retour</button>
          <button class="ep__b" data-episode="1" data-lecteur="lect01">1</button>
          <button class="ep__b" data-episode="1" data-lecteur="lect01">Duplicate</button>
          <button class="ep__box" data-episode="99" data-lecteur="ignored">Not ep__b</button>
        </div>
        "#;
        let eps = find_sharecloudy_episodes(series_html);
        assert_eq!(eps.len(), 3);
        assert_eq!(eps[0].number, "1");
        assert_eq!(eps[0].lecteur_id, "lect01");
        assert_eq!(eps[0].iframe_url, "https://sharecloudy.com/iframe/lect01");
        assert_eq!(eps[0].label, "");

        assert_eq!(eps[1].number, "2");
        assert_eq!(eps[1].iframe_url, "https://sharecloudy.com/iframe/lect02");
        assert_eq!(eps[1].label, "Épisode 2 : Le retour");

        assert_eq!(eps[2].number, "10");
        assert_eq!(eps[2].iframe_url, "https://sharecloudy.com/iframe/lect10");

        assert!(is_sharecloudy_iframe_url("https://sharecloudy.com/iframe/lect01"));
        assert!(!is_sharecloudy_iframe_url("https://sharecloudy.com/iframe/"));
        assert!(is_sharecloudy_mirror_url("https://edmovo.com/0ec8355/s/edmovo/16941897"));
        assert!(is_sharecloudy_mirror_url("https://edmovo.com/0ec8355/b/edmovo/16941897/1"));
    }
}
