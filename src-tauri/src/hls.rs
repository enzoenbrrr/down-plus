use crate::tools::hidden_tokio_command;
use reqwest::header::{HeaderMap, HeaderValue, ORIGIN, REFERER, USER_AGENT};
use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

const HLS_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

static HLS_DOWNLOAD_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static HLS_FRESH_SOCKET_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

pub fn hls_download_client() -> &'static reqwest::Client {
    HLS_DOWNLOAD_CLIENT.get_or_init(|| {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(HLS_UA));
        reqwest::Client::builder()
            .default_headers(headers)
            .dns_resolver(crate::coflix::doh_dns_resolver())
            // Independent HTTP/1.1 TCP sockets (aria2c-style): avoids single-socket HTTP/2
            // congestion collapse, head-of-line blocking, and per-connection CDN shaping.
            .http1_only()
            .pool_max_idle_per_host(32)
            .pool_idle_timeout(Duration::from_secs(45))
            .tcp_nodelay(true)
            .tcp_keepalive(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(10))
            .build()
            .expect("failed to build HLS HTTP client")
    })
}

/// Non-pooled HTTP/1.1 client (`pool_max_idle_per_host(0)`) used exclusively for retries
/// and head-of-line hedged requests so a throttled or degraded keep-alive TCP socket is
/// never reused when recovering a straggler segment.
fn hls_fresh_socket_client() -> &'static reqwest::Client {
    HLS_FRESH_SOCKET_CLIENT.get_or_init(|| {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(HLS_UA));
        reqwest::Client::builder()
            .default_headers(headers)
            .dns_resolver(crate::coflix::doh_dns_resolver())
            .http1_only()
            .pool_max_idle_per_host(0)
            .tcp_nodelay(true)
            .connect_timeout(Duration::from_secs(8))
            .build()
            .expect("failed to build fresh-socket HLS client")
    })
}

/// Decides whether to fire a speculative fresh-socket hedged request for the segment
/// currently blocking ordered output (`next_write_idx`).
/// Adapts naturally to both gigabit fiber and slow links: only fires when newer segments
/// have raced well ahead of the head-of-line segment (`pending_len >= 8` after 1.4 s),
/// or when a single head segment stalls behind any completed segment for >= 3 s.
fn should_hedge_head(
    pending_len: usize,
    head_stuck_elapsed: Duration,
    hedges_sent: u8,
) -> bool {
    match hedges_sent {
        0 => {
            (pending_len >= 8 && head_stuck_elapsed >= Duration::from_millis(1400))
                || (pending_len >= 1 && head_stuck_elapsed >= Duration::from_secs(3))
        }
        1 => pending_len >= 12 && head_stuck_elapsed >= Duration::from_secs(5),
        _ => false,
    }
}

/// Sliding-window throughput estimator (3.5 s window) so UI speed reflects real live
/// bandwidth instead of lagging behind an early CDN burst.
struct RollingSpeedMeter {
    started_at: Instant,
    window: Duration,
    samples: VecDeque<(Instant, u64)>,
}

impl RollingSpeedMeter {
    fn new(started_at: Instant) -> Self {
        Self {
            started_at,
            window: Duration::from_millis(3500),
            samples: VecDeque::with_capacity(64),
        }
    }

    fn record_and_speed(&mut self, now: Instant, total_bytes: u64) -> f64 {
        self.samples.push_back((now, total_bytes));
        while let Some(&(ts, _)) = self.samples.front() {
            if now.duration_since(ts) > self.window && self.samples.len() > 2 {
                self.samples.pop_front();
            } else {
                break;
            }
        }
        if let Some(&(oldest_ts, oldest_bytes)) = self.samples.front() {
            let dt = now.duration_since(oldest_ts).as_secs_f64();
            if dt >= 0.75 && total_bytes >= oldest_bytes {
                return (total_bytes - oldest_bytes) as f64 / dt;
            }
        }
        total_bytes as f64 / now.duration_since(self.started_at).as_secs_f64().max(0.05)
    }
}

/// Decodes `%XX` percent-encoding (and `+` as space) in query values.
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Unwraps proxied HLS wrapper URLs such as:
/// `https://coflix.red/wp-json/coflix/v1/hls?u=<encoded_m3u8>&r=<encoded_referer>`
/// returning `(real_m3u8_url, optional_referer)` when detected.
pub fn unwrap_hls_proxy_url(raw_url: &str) -> Option<(String, Option<String>)> {
    let trimmed = raw_url.trim();
    let (path_part, query_part) = trimmed.split_once('?')?;
    let path_lower = path_part.to_ascii_lowercase();
    if !path_lower.contains("hls") && !path_lower.contains("m3u8") && !path_lower.contains("proxy")
    {
        return None;
    }

    let mut target_u: Option<String> = None;
    let mut target_r: Option<String> = None;

    for pair in query_part.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        if matches!(key.as_str(), "u" | "url" | "src") && target_u.is_none() {
            let decoded = percent_decode(v).trim().to_string();
            if decoded.starts_with("http://") || decoded.starts_with("https://") {
                target_u = Some(decoded);
            }
        } else if matches!(key.as_str(), "r" | "ref" | "referer" | "referrer") && target_r.is_none()
        {
            let decoded = percent_decode(v).trim().to_string();
            if decoded.starts_with("http://") || decoded.starts_with("https://") {
                target_r = Some(decoded);
            }
        }
    }

    let u = target_u?;
    let u_lower = u.to_ascii_lowercase();
    if u_lower.contains(".m3u8") || u_lower.contains("/hls/") || u_lower.contains("m3u8") {
        Some((u, target_r))
    } else {
        None
    }
}

#[derive(Debug, Clone)]
pub struct HlsVariant {
    pub url: String,
    pub bandwidth: u64,
    pub avg_bandwidth: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub audio_group: Option<String>,
}

#[derive(Debug, Clone)]
pub struct HlsAudioRendition {
    pub group_id: String,
    pub name: String,
    pub language: Option<String>,
    pub uri: String,
    pub is_default: bool,
    pub autoselect: bool,
}

#[derive(Debug, Clone)]
pub struct HlsMediaPlaylist {
    pub init_segment_url: Option<String>,
    pub segments: Vec<(f64, String)>,
    pub total_duration: f64,
    pub is_encrypted: bool,
    pub has_byterange: bool,
    pub is_fmp4: bool,
}

#[derive(Debug, Clone)]
pub struct HlsProgress {
    pub completed_segments: usize,
    pub total_segments: usize,
    pub downloaded_bytes: u64,
    pub total_estimated_bytes: Option<u64>,
    pub percent: f64,
    pub speed_bps: f64,
    pub eta_secs: Option<u64>,
    pub stage: &'static str, // "downloading" | "remuxing"
}

#[derive(Debug)]
pub enum HlsDownloadError {
    /// Stream uses a feature not handled by the fast native path (e.g. AES-128 encryption or live stream);
    /// caller should fall back cleanly to yt-dlp.
    Unsupported(String),
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for HlsDownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported(m) => write!(f, "HLS natif non applicable : {m}"),
            Self::Cancelled => write!(f, "Téléchargement annulé."),
            Self::Failed(m) => write!(f, "{m}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct HlsCoverSpec {
    pub thumb_url: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub referer: Option<String>,
}

pub struct HlsDownloadResult {
    pub output_path: PathBuf,
    pub downloaded_bytes: u64,
    pub total_segments: usize,
    pub duration_secs: f64,
    pub download_elapsed: Duration,
    pub remux_elapsed: Duration,
    pub cover_embedded: bool,
}

/// Resolves a relative HLS URI against `base_url`, optionally propagating `base_url`'s
/// query string when `rel` has no query string of its own (required by signed CDNs like Vidzy).
pub fn resolve_hls_url(base_url: &str, rel: &str, inherit_query: bool) -> String {
    let trimmed = rel.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return trimmed.to_string();
    }

    let (base_no_frag, _) = base_url.split_once('#').unwrap_or((base_url, ""));
    let (base_no_query, base_query) = match base_no_frag.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (base_no_frag, None),
    };

    let resolved = if trimmed.starts_with("//") {
        let scheme = base_no_query.split("://").next().unwrap_or("https");
        format!("{scheme}:{trimmed}")
    } else if trimmed.starts_with('/') {
        if let Some(scheme_end) = base_no_query.find("://") {
            let after_scheme = &base_no_query[scheme_end + 3..];
            let host_end = after_scheme.find('/').unwrap_or(after_scheme.len());
            format!("{}{}", &base_no_query[..scheme_end + 3 + host_end], trimmed)
        } else {
            trimmed.to_string()
        }
    } else {
        match base_no_query.rfind('/') {
            Some(slash_idx) => format!("{}{}", &base_no_query[..=slash_idx], trimmed),
            None => trimmed.to_string(),
        }
    };

    if inherit_query && !resolved.contains('?') {
        if let Some(q) = base_query.filter(|q| !q.is_empty()) {
            return format!("{resolved}?{q}");
        }
    }
    resolved
}

fn parse_attr_list(rest: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key_start = i;
        while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b',' {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        let key = rest[key_start..i].trim().to_ascii_uppercase();
        i += 1; // skip '='
        if i >= bytes.len() {
            break;
        }
        let val = if bytes[i] == b'"' {
            i += 1;
            let val_start = i;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            let s = rest[val_start..i].to_string();
            if i < bytes.len() && bytes[i] == b'"' {
                i += 1;
            }
            s
        } else {
            let val_start = i;
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            rest[val_start..i].trim().to_string()
        };
        out.push((key, val));
    }
    out
}

fn attr_get<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

pub fn parse_master_playlist(
    playlist: &str,
    base_url: &str,
    inherit_query: bool,
) -> (Vec<HlsVariant>, Vec<HlsAudioRendition>) {
    let mut variants = Vec::new();
    let mut audios = Vec::new();
    let mut pending_attrs: Option<Vec<(String, String)>> = None;

    for raw_line in playlist.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") {
            let attrs = parse_attr_list(rest);
            if attr_get(&attrs, "TYPE")
                .is_some_and(|t| t.eq_ignore_ascii_case("AUDIO"))
            {
                if let (Some(group_id), Some(uri)) =
                    (attr_get(&attrs, "GROUP-ID"), attr_get(&attrs, "URI"))
                {
                    let uri_trimmed = uri.trim();
                    if !uri_trimmed.is_empty() {
                        audios.push(HlsAudioRendition {
                            group_id: group_id.to_string(),
                            name: attr_get(&attrs, "NAME").unwrap_or("").to_string(),
                            language: attr_get(&attrs, "LANGUAGE").map(|s| s.to_string()),
                            uri: resolve_hls_url(base_url, uri_trimmed, inherit_query),
                            is_default: attr_get(&attrs, "DEFAULT")
                                .is_some_and(|v| v.eq_ignore_ascii_case("YES")),
                            autoselect: attr_get(&attrs, "AUTOSELECT")
                                .is_some_and(|v| v.eq_ignore_ascii_case("YES")),
                        });
                    }
                }
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            pending_attrs = Some(parse_attr_list(rest));
        } else if !line.starts_with('#') {
            if let Some(attrs) = pending_attrs.take() {
                let bw = attr_get(&attrs, "BANDWIDTH")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                let avg_bw = attr_get(&attrs, "AVERAGE-BANDWIDTH")
                    .and_then(|s| s.parse::<u64>().ok());
                let (width, height) = attr_get(&attrs, "RESOLUTION")
                    .and_then(|res| res.split_once('x').or_else(|| res.split_once('X')))
                    .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
                    .map(|(w, h)| (Some(w), Some(h)))
                    .unwrap_or((None, None));
                let fps = attr_get(&attrs, "FRAME-RATE").and_then(|s| s.parse::<f64>().ok());
                let audio_group = attr_get(&attrs, "AUDIO").map(|s| s.to_string());

                variants.push(HlsVariant {
                    url: resolve_hls_url(base_url, line, inherit_query),
                    bandwidth: bw,
                    avg_bandwidth: avg_bw,
                    width,
                    height,
                    fps,
                    audio_group,
                });
            }
        }
    }

    (variants, audios)
}

pub fn parse_media_playlist(
    playlist: &str,
    base_url: &str,
    inherit_query: bool,
) -> HlsMediaPlaylist {
    let mut init_segment_url = None;
    let mut segments = Vec::new();
    let mut total_duration = 0.0f64;
    let mut pending_dur: Option<f64> = None;
    let mut is_encrypted = false;
    let mut has_byterange = false;
    let mut is_fmp4 = false;

    for raw_line in playlist.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let attrs = parse_attr_list(rest);
            let method = attr_get(&attrs, "METHOD").unwrap_or("NONE");
            if !method.eq_ignore_ascii_case("NONE") {
                is_encrypted = true;
            }
        } else if line.starts_with("#EXT-X-BYTERANGE:") {
            has_byterange = true;
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            let attrs = parse_attr_list(rest);
            if let Some(uri) = attr_get(&attrs, "URI") {
                if !uri.trim().is_empty() {
                    init_segment_url = Some(resolve_hls_url(base_url, uri, inherit_query));
                    is_fmp4 = true;
                }
            }
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let num_part = rest.split(',').next().unwrap_or("").trim();
            if let Ok(d) = num_part.parse::<f64>() {
                if d.is_finite() && d > 0.0 {
                    pending_dur = Some(d);
                }
            }
        } else if !line.starts_with('#') {
            if let Some(d) = pending_dur.take() {
                total_duration += d;
                let url = resolve_hls_url(base_url, line, inherit_query);
                let lower = url.to_ascii_lowercase();
                if lower.contains(".m4s") || lower.contains(".mp4") {
                    is_fmp4 = true;
                }
                segments.push((d, url));
            }
        }
    }

    HlsMediaPlaylist {
        init_segment_url,
        segments,
        total_duration,
        is_encrypted,
        has_byterange,
        is_fmp4,
    }
}

fn quality_target_height(quality: &str) -> Option<u32> {
    match quality.trim().to_ascii_uppercase().as_str() {
        "8K" | "4320P" => Some(4320),
        "4K" | "2160P" => Some(2160),
        "2K" | "1440P" => Some(1440),
        "HD" | "1080P" => Some(1080),
        "720P" => Some(720),
        "480P" => Some(480),
        "360P" => Some(360),
        "240P" => Some(240),
        _ => None,
    }
}

pub fn pick_hls_variant<'a>(variants: &'a [HlsVariant], quality: &str) -> Option<&'a HlsVariant> {
    if variants.is_empty() {
        return None;
    }
    let effective_h = |v: &HlsVariant| -> u32 {
        match (v.width, v.height) {
            (Some(w), Some(h)) => {
                let short = w.min(h);
                let long = w.max(h);
                short.max((long * 9 + 8) / 16)
            }
            (None, Some(h)) => h,
            _ => 0,
        }
    };
    let score = |v: &HlsVariant| -> (u32, u64) {
        (effective_h(v), v.avg_bandwidth.unwrap_or(v.bandwidth))
    };

    if let Some(target_h) = quality_target_height(quality) {
        // Prefer highest variant <= target_h (+16px tolerance for slight encoding variance)
        let under: Vec<&HlsVariant> = variants
            .iter()
            .filter(|v| {
                let h = effective_h(v);
                h > 0 && h <= target_h + 16
            })
            .collect();
        if let Some(best) = under.into_iter().max_by_key(|v| score(v)) {
            return Some(best);
        }
        // Otherwise pick the smallest variant above target_h
        if let Some(closest) = variants
            .iter()
            .filter(|v| effective_h(v) > 0)
            .min_by_key(|v| score(v))
        {
            return Some(closest);
        }
    }

    variants.iter().max_by_key(|v| score(v))
}

fn pick_audio_rendition<'a>(
    audios: &'a [HlsAudioRendition],
    group_id: Option<&str>,
) -> Option<&'a HlsAudioRendition> {
    let candidates: Vec<&HlsAudioRendition> = match group_id {
        Some(gid) => {
            let matched: Vec<_> = audios.iter().filter(|a| a.group_id == gid).collect();
            if matched.is_empty() {
                audios.iter().collect()
            } else {
                matched
            }
        }
        None => audios.iter().collect(),
    };
    candidates
        .iter()
        .copied()
        .find(|a| a.is_default)
        .or_else(|| candidates.iter().copied().find(|a| a.autoselect))
        .or_else(|| candidates.first().copied())
}

fn extract_origin_header(referer: &str) -> Option<String> {
    let scheme_end = referer.find("://")?;
    let after = &referer[scheme_end + 3..];
    let host_end = after.find('/').unwrap_or(after.len());
    Some(referer[..scheme_end + 3 + host_end].to_string())
}

async fn fetch_text_with_referer(
    client: &reqwest::Client,
    url: &str,
    referer: Option<&str>,
) -> Result<String, String> {
    let mut last_err = String::new();
    for attempt in 0..3 {
        let mut req = client.get(url).timeout(Duration::from_secs(20));
        if let Some(r) = referer.filter(|s| !s.trim().is_empty()) {
            req = req.header(REFERER, r);
            if let Some(orig) = extract_origin_header(r) {
                req = req.header(ORIGIN, orig);
            }
        }
        match req.send().await {
            Ok(resp) => {
                if resp.status().is_success() {
                    return resp
                        .text()
                        .await
                        .map_err(|e| format!("Lecture du manifeste HLS impossible : {e}"));
                }
                last_err = format!("HTTP {}", resp.status().as_u16());
                if resp.status().as_u16() == 403 || resp.status().as_u16() == 404 {
                    break;
                }
            }
            Err(e) => {
                last_err = e.to_string();
            }
        }
        if attempt < 2 {
            tokio::time::sleep(Duration::from_millis(300 * (attempt as u64 + 1))).await;
        }
    }
    Err(format!("Impossible de charger la playlist HLS ({last_err})."))
}

/// Fetches a single media playlist, automatically trying with inherited query string first
/// and falling back to bare URL if the CDN rejects the inherited query string.
async fn fetch_media_playlist_smart(
    client: &reqwest::Client,
    playlist_url: &str,
    referer: Option<&str>,
) -> Result<(String, String), String> {
    match fetch_text_with_referer(client, playlist_url, referer).await {
        Ok(text) => Ok((playlist_url.to_string(), text)),
        Err(first_err) => {
            if let Some((bare, _)) = playlist_url.split_once('?') {
                if let Ok(text) = fetch_text_with_referer(client, bare, referer).await {
                    return Ok((bare.to_string(), text));
                }
            }
            Err(first_err)
        }
    }
}

async fn read_response_bytes_with_stall_timeout(
    mut resp: reqwest::Response,
    chunk_stall_timeout: Duration,
    cancel_flag: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let cap = resp
        .content_length()
        .map(|n| (n as usize).min(32 * 1024 * 1024))
        .unwrap_or(256 * 1024);
    let mut buf = Vec::with_capacity(cap);

    loop {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("annulé".to_string());
        }
        match tokio::time::timeout(chunk_stall_timeout, resp.chunk()).await {
            Ok(Ok(Some(chunk))) => buf.extend_from_slice(&chunk),
            Ok(Ok(None)) => break,
            Ok(Err(e)) => return Err(e.to_string()),
            Err(_) => {
                return Err(format!(
                    "flux figé ({}s sans données)",
                    chunk_stall_timeout.as_secs()
                ));
            }
        }
    }

    if buf.is_empty() {
        Err("segment vide".to_string())
    } else {
        Ok(buf)
    }
}

/// Single-shot speculative fetch over a guaranteed fresh TCP socket (no keep-alive reuse),
/// used to rescue a head-of-line straggler segment without touching the primary worker's
/// retry state or error path.
async fn download_segment_hedged_fresh(
    url: &str,
    referer: Option<&str>,
    cancel_flag: &AtomicBool,
) -> Option<Vec<u8>> {
    if cancel_flag.load(Ordering::Relaxed) {
        return None;
    }
    let mut req = hls_fresh_socket_client().get(url);
    if let Some(r) = referer.filter(|s| !s.trim().is_empty()) {
        req = req.header(REFERER, r);
        if let Some(orig) = extract_origin_header(r) {
            req = req.header(ORIGIN, orig);
        }
    }
    let resp = tokio::time::timeout(Duration::from_secs(6), req.send())
        .await
        .ok()?
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    read_response_bytes_with_stall_timeout(resp, Duration::from_secs(4), cancel_flag)
        .await
        .ok()
}

async fn download_segment_with_retries(
    client: &reqwest::Client,
    url: &str,
    referer: Option<&str>,
    cancel_flag: &AtomicBool,
) -> Result<Vec<u8>, HlsDownloadError> {
    let mut last_err = String::new();
    let backoffs = [200u64, 600, 1500, 3000, 6000];
    let mut tried_bare = false;

    for attempt in 0..=backoffs.len() {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(HlsDownloadError::Cancelled);
        }

        // Fast fail on stalled sockets during early attempts so a single dead TCP connection
        // never blocks the whole pipeline for 30s; switch to a fresh non-pooled socket on
        // retries so a degraded/throttled keep-alive connection is never reused.
        let active_client = if attempt == 0 {
            client
        } else {
            hls_fresh_socket_client()
        };
        let header_timeout = match attempt {
            0 => Duration::from_secs(8),
            1 => Duration::from_secs(12),
            _ => Duration::from_secs(18),
        };
        let chunk_stall_timeout = match attempt {
            0 => Duration::from_secs(5),
            1 => Duration::from_secs(8),
            _ => Duration::from_secs(12),
        };

        let mut req = active_client.get(url);
        if let Some(r) = referer.filter(|s| !s.trim().is_empty()) {
            req = req.header(REFERER, r);
            if let Some(orig) = extract_origin_header(r) {
                req = req.header(ORIGIN, orig);
            }
        }

        match tokio::time::timeout(header_timeout, req.send()).await {
            Ok(Ok(resp)) => {
                let status = resp.status();
                if status.is_success() {
                    match read_response_bytes_with_stall_timeout(
                        resp,
                        chunk_stall_timeout,
                        cancel_flag,
                    )
                    .await
                    {
                        Ok(data) => return Ok(data),
                        Err(e) => {
                            if cancel_flag.load(Ordering::Relaxed) {
                                return Err(HlsDownloadError::Cancelled);
                            }
                            last_err = e;
                        }
                    }
                } else {
                    let code = status.as_u16();
                    last_err = format!("HTTP {code}");
                    // One-shot probe of the bare URL when an inherited query string causes 400/403
                    // WITHOUT stripping the signed query string from `url` for backoff retries!
                    if !tried_bare && (code == 400 || code == 403) {
                        tried_bare = true;
                        if let Some((bare, _)) = url.split_once('?') {
                            let mut bare_req = hls_fresh_socket_client().get(bare);
                            if let Some(r) = referer.filter(|s| !s.trim().is_empty()) {
                                bare_req = bare_req.header(REFERER, r);
                                if let Some(orig) = extract_origin_header(r) {
                                    bare_req = bare_req.header(ORIGIN, orig);
                                }
                            }
                            if let Ok(Ok(bare_resp)) =
                                tokio::time::timeout(Duration::from_secs(10), bare_req.send()).await
                            {
                                if bare_resp.status().is_success() {
                                    if let Ok(data) = read_response_bytes_with_stall_timeout(
                                        bare_resp,
                                        chunk_stall_timeout,
                                        cancel_flag,
                                    )
                                    .await
                                    {
                                        return Ok(data);
                                    }
                                }
                            }
                        }
                    }
                    if code == 404 || code == 410 {
                        break;
                    }
                }
            }
            Ok(Err(e)) => {
                last_err = e.to_string();
            }
            Err(_) => {
                last_err = format!("délai de réponse dépassé ({}s)", header_timeout.as_secs());
            }
        }

        if attempt < backoffs.len() {
            tokio::time::sleep(Duration::from_millis(backoffs[attempt])).await;
        }
    }

    if cancel_flag.load(Ordering::Relaxed) {
        Err(HlsDownloadError::Cancelled)
    } else {
        Err(HlsDownloadError::Failed(format!(
            "Échec du téléchargement d'un segment HLS ({last_err})."
        )))
    }
}

/// Downloads all segments of a single HLS track concurrently using a shared worker pool
/// and writes them strictly in order into a single sequential buffered file (`dest_path`),
/// avoiding thousands of per-fragment temp files on Windows NTFS and bounding RAM lookahead.
#[allow(clippy::too_many_arguments)]
async fn download_track_sequential<F>(
    client: &reqwest::Client,
    playlist: &HlsMediaPlaylist,
    referer: Option<&str>,
    dest_path: &Path,
    net_sem: Arc<Semaphore>,
    max_buffered: usize,
    cancel_flag: Arc<AtomicBool>,
    global_completed: Arc<AtomicUsize>,
    global_bytes: Arc<AtomicU64>,
    global_total: usize,
    started_at: Instant,
    on_progress: Arc<F>,
) -> Result<(), HlsDownloadError>
where
    F: Fn(HlsProgress) + Send + Sync + 'static,
{
    let file = File::create(dest_path)
        .map_err(|e| HlsDownloadError::Failed(format!("Impossible de créer le fichier temporaire : {e}")))?;
    let mut writer = BufWriter::with_capacity(2 * 1024 * 1024, file);

    // Prepend fMP4 init segment (#EXT-X-MAP) if present
    if let Some(ref init_url) = playlist.init_segment_url {
        let init_data =
            download_segment_with_retries(client, init_url, referer, &cancel_flag).await?;
        writer
            .write_all(&init_data)
            .map_err(|e| HlsDownloadError::Failed(format!("Erreur d'écriture disque : {e}")))?;
        global_bytes.fetch_add(init_data.len() as u64, Ordering::Relaxed);
    }

    let total_track_segs = playlist.segments.len();
    if total_track_segs == 0 {
        return Err(HlsDownloadError::Failed(
            "Aucun segment trouvé dans la playlist HLS.".to_string(),
        ));
    }

    let window_limit = max_buffered.clamp(48, 144);
    let window_sem = Arc::new(Semaphore::new(window_limit));
    let (tx, mut rx) =
        mpsc::channel::<Result<(usize, Vec<u8>, Option<OwnedSemaphorePermit>), HlsDownloadError>>(
            window_limit + 16,
        );
    let failed_flag = Arc::new(AtomicBool::new(false));

    // Producer task: acquires bounded lookahead window slot first, then a shared network slot,
    // keeping peak memory flat even on 4 GB multi-track streams when a segment retries.
    let urls: Arc<Vec<String>> = Arc::new(playlist.segments.iter().map(|(_, u)| u.clone()).collect());
    let referer_owned = referer.map(|s| s.to_string());
    let cancel_prod = Arc::clone(&cancel_flag);
    let failed_prod = Arc::clone(&failed_flag);
    let client_prod = client.clone();
    let urls_prod = Arc::clone(&urls);
    let tx_prod = tx.clone();
    let ref_prod = referer_owned.clone();

    let producer = tokio::spawn(async move {
        for (idx, seg_url) in urls_prod.iter().enumerate() {
            if cancel_prod.load(Ordering::Relaxed) || failed_prod.load(Ordering::Relaxed) {
                break;
            }
            let Ok(window_permit) = Arc::clone(&window_sem).acquire_owned().await else {
                break;
            };
            if cancel_prod.load(Ordering::Relaxed) || failed_prod.load(Ordering::Relaxed) {
                drop(window_permit);
                break;
            }
            let Ok(net_permit) = Arc::clone(&net_sem).acquire_owned().await else {
                drop(window_permit);
                break;
            };
            if cancel_prod.load(Ordering::Relaxed) || failed_prod.load(Ordering::Relaxed) {
                drop(net_permit);
                drop(window_permit);
                break;
            }

            let tx_c = tx_prod.clone();
            let client_c = client_prod.clone();
            let url_c = seg_url.clone();
            let ref_c = ref_prod.clone();
            let cancel_c = Arc::clone(&cancel_prod);
            let failed_c = Arc::clone(&failed_prod);

            tokio::spawn(async move {
                let _net_permit = net_permit;
                if cancel_c.load(Ordering::Relaxed) || failed_c.load(Ordering::Relaxed) {
                    return;
                }
                let result = download_segment_with_retries(
                    &client_c,
                    &url_c,
                    ref_c.as_deref(),
                    &cancel_c,
                )
                .await;
                drop(_net_permit);
                match result {
                    Ok(bytes) => {
                        let _ = tx_c.send(Ok((idx, bytes, Some(window_permit)))).await;
                    }
                    Err(e) => {
                        failed_c.store(true, Ordering::Relaxed);
                        let _ = tx_c.send(Err(e)).await;
                    }
                }
            });
        }
    });

    // Consumer loop: reorders arriving segments via BTreeMap, rescues head-of-line
    // stragglers via speculative fresh-socket hedging, and flushes sequentially to disk.
    let mut pending: BTreeMap<usize, (Vec<u8>, Option<OwnedSemaphorePermit>)> = BTreeMap::new();
    let mut next_write_idx = 0usize;
    let mut head_stuck_since = Instant::now();
    let mut head_hedges_sent: u8 = 0;
    let mut speed_meter = RollingSpeedMeter::new(started_at);
    let mut last_emit = Instant::now()
        .checked_sub(Duration::from_millis(500))
        .unwrap_or_else(Instant::now);

    let mut first_error: Option<HlsDownloadError> = None;

    while next_write_idx < total_track_segs {
        if cancel_flag.load(Ordering::Relaxed) {
            first_error = Some(HlsDownloadError::Cancelled);
            break;
        }

        // Check if the head-of-line segment is stalling the pipeline while newer segments
        // race ahead; if so, fire a single fresh-socket hedged copy to break the stall.
        if should_hedge_head(pending.len(), head_stuck_since.elapsed(), head_hedges_sent) {
            if let Some(hedge_url) = urls.get(next_write_idx).cloned() {
                head_hedges_sent += 1;
                let idx_h = next_write_idx;
                let tx_h = tx.clone();
                let ref_h = referer_owned.clone();
                let cancel_h = Arc::clone(&cancel_flag);
                let failed_h = Arc::clone(&failed_flag);
                tokio::spawn(async move {
                    if cancel_h.load(Ordering::Relaxed) || failed_h.load(Ordering::Relaxed) {
                        return;
                    }
                    if let Some(bytes) =
                        download_segment_hedged_fresh(&hedge_url, ref_h.as_deref(), &cancel_h).await
                    {
                        let _ = tx_h.send(Ok((idx_h, bytes, None))).await;
                    }
                });
            }
        }

        let recv_res = tokio::time::timeout(Duration::from_millis(350), rx.recv()).await;
        let msg = match recv_res {
            Ok(Some(m)) => m,
            Ok(None) => {
                if next_write_idx < total_track_segs {
                    first_error = Some(HlsDownloadError::Failed(
                        "Téléchargement interrompu avant la fin des segments HLS.".to_string(),
                    ));
                }
                break;
            }
            Err(_) => continue,
        };

        match msg {
            Ok((idx, data, window_permit)) => {
                // Ignore late duplicate from hedged/primary race without double-counting
                if idx < next_write_idx || pending.contains_key(&idx) {
                    drop(window_permit);
                    continue;
                }

                let len = data.len() as u64;
                let done_now = global_completed.fetch_add(1, Ordering::Relaxed) + 1;
                let bytes_now = global_bytes.fetch_add(len, Ordering::Relaxed) + len;

                pending.insert(idx, (data, window_permit));
                let prev_write_idx = next_write_idx;
                while let Some((buf, _w_permit)) = pending.remove(&next_write_idx) {
                    if let Err(e) = writer.write_all(&buf) {
                        failed_flag.store(true, Ordering::Relaxed);
                        first_error = Some(HlsDownloadError::Failed(format!(
                            "Erreur d'écriture disque : {e}"
                        )));
                        break;
                    }
                    next_write_idx += 1;
                }
                if first_error.is_some() {
                    break;
                }
                if next_write_idx != prev_write_idx {
                    head_stuck_since = Instant::now();
                    head_hedges_sent = 0;
                }

                // Emit smooth throttled progress (~5 updates/sec + final segment)
                let now = Instant::now();
                if now.duration_since(last_emit) >= Duration::from_millis(200)
                    || done_now == global_total
                {
                    last_emit = now;
                    let speed_bps = speed_meter.record_and_speed(now, bytes_now);
                    let ratio = (done_now as f64 / global_total.max(1) as f64).clamp(0.0, 1.0);
                    let est_total = if done_now >= 2 {
                        Some(((bytes_now as f64 / done_now as f64) * global_total as f64).round() as u64)
                    } else {
                        None
                    };
                    let eta_secs = if let Some(total_b) = est_total.filter(|&t| t > bytes_now) {
                        if speed_bps > 1024.0 {
                            Some((((total_b - bytes_now) as f64 / speed_bps).ceil()) as u64)
                        } else {
                            None
                        }
                    } else {
                        Some(0)
                    };
                    on_progress(HlsProgress {
                        completed_segments: done_now,
                        total_segments: global_total,
                        downloaded_bytes: bytes_now,
                        total_estimated_bytes: est_total,
                        percent: (ratio * 94.0).clamp(0.0, 94.0),
                        speed_bps,
                        eta_secs,
                        stage: "downloading",
                    });
                }
            }
            Err(e) => {
                failed_flag.store(true, Ordering::Relaxed);
                first_error = Some(e);
                break;
            }
        }
    }

    drop(pending);
    drop(tx);
    drop(rx);
    producer.abort();

    if let Some(err) = first_error {
        return Err(err);
    }

    writer
        .flush()
        .map_err(|e| HlsDownloadError::Failed(format!("Erreur de finalisation fichier : {e}")))?;

    Ok(())
}

/// Downloads all segments of a single MPEG-TS HLS track concurrently and pipes them
/// strictly in order directly into FFmpeg's `stdin` (`pipe:0`) in real time.
/// When `cover_path` is provided for a compatible container (MP4/MOV/MKV/MP3/M4A/FLAC),
/// embeds the cover art and metadata in the EXACT SAME FFmpeg pass (eliminating the
/// multi-second full-file rewrite pass after download).
#[allow(clippy::too_many_arguments)]
async fn download_mpegts_piped_to_ffmpeg<F>(
    client: &reqwest::Client,
    playlist: &HlsMediaPlaylist,
    referer: Option<&str>,
    is_audio_mode: bool,
    ext: &str,
    quality: &str,
    out_path: &Path,
    cover_path: Option<&Path>,
    cover_spec: Option<&HlsCoverSpec>,
    ffmpeg_path: &Path,
    concurrency: usize,
    cancel_flag: Arc<AtomicBool>,
    on_progress: Arc<F>,
) -> Result<HlsDownloadResult, HlsDownloadError>
where
    F: Fn(HlsProgress) + Send + Sync + 'static,
{
    let total_segs = playlist.segments.len();
    if total_segs == 0 {
        return Err(HlsDownloadError::Failed(
            "Aucun segment trouvé dans la playlist HLS.".to_string(),
        ));
    }

    let mut cmd = hidden_tokio_command(ffmpeg_path);
    cmd.args([
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "mpegts",
        "-i",
        "pipe:0",
    ]);

    let can_embed_cover_mp4 = !is_audio_mode && matches!(ext, "mp4" | "m4v" | "mov");
    let can_embed_cover_mkv = !is_audio_mode && ext == "mkv";
    let can_embed_cover_audio = is_audio_mode && matches!(ext, "mp3" | "m4a" | "flac");
    let cover_attached = cover_path.is_some()
        && (can_embed_cover_mp4 || can_embed_cover_mkv || can_embed_cover_audio);

    if let Some(cp) = cover_path.filter(|_| can_embed_cover_mp4 || can_embed_cover_audio) {
        cmd.arg("-i").arg(cp);
    }

    if is_audio_mode {
        if cover_attached && can_embed_cover_audio {
            cmd.args(["-map", "0:a:0", "-map", "1:v:0"]);
        } else {
            cmd.arg("-vn");
        }
        let bitrate_digits: String = quality.chars().filter(|c| c.is_ascii_digit()).collect();
        let kbps = if !bitrate_digits.is_empty() {
            format!("{bitrate_digits}k")
        } else {
            "320k".to_string()
        };
        match ext {
            "mp3" => {
                cmd.args(["-c:a", "libmp3lame", "-b:a", &kbps]);
                if cover_attached {
                    cmd.args([
                        "-c:v",
                        "mjpeg",
                        "-id3v2_version",
                        "3",
                        "-metadata:s:v",
                        "title=Album cover",
                        "-metadata:s:v",
                        "comment=Cover (front)",
                        "-disposition:v:0",
                        "attached_pic",
                    ]);
                }
            }
            "m4a" => {
                cmd.args(["-c:a", "aac", "-b:a", &kbps]);
                if cover_attached {
                    cmd.args(["-c:v", "mjpeg", "-disposition:v:0", "attached_pic"]);
                }
            }
            "opus" => {
                cmd.args(["-c:a", "libopus", "-b:a", &kbps]);
            }
            "flac" => {
                cmd.args(["-c:a", "flac"]);
                if cover_attached {
                    cmd.args(["-c:v", "mjpeg", "-disposition:v:0", "attached_pic"]);
                }
            }
            "wav" => {
                cmd.args(["-c:a", "pcm_s16le"]);
            }
            _ => {
                cmd.args(["-c:a", "copy"]);
            }
        }
    } else if cover_attached && can_embed_cover_mp4 {
        cmd.args([
            "-map",
            "0:v:0?",
            "-map",
            "0:a:0?",
            "-map",
            "1:v:0",
            "-c",
            "copy",
            "-c:v:1",
            "mjpeg",
            "-disposition:v:1",
            "attached_pic",
            "-bsf:a",
            "aac_adtstoasc",
        ]);
    } else if cover_attached && can_embed_cover_mkv {
        cmd.args(["-map", "0:v:0?", "-map", "0:a:0?", "-c", "copy"]);
        if let Some(cp) = cover_path {
            cmd.arg("-attach")
                .arg(cp)
                .args([
                    "-metadata:s:t",
                    "mimetype=image/jpeg",
                    "-metadata:s:t",
                    "filename=cover.jpg",
                ]);
        }
    } else {
        cmd.args(["-map", "0:v:0?", "-map", "0:a:0?", "-c", "copy"]);
        if matches!(ext, "mp4" | "mov" | "m4v") {
            cmd.args(["-bsf:a", "aac_adtstoasc"]);
        }
    }

    if let Some(spec) = cover_spec {
        if let Some(ref title) = spec.title.as_deref().filter(|t| !t.trim().is_empty()) {
            cmd.args(["-metadata", &format!("title={title}")]);
        }
        if let Some(ref artist) = spec.artist.as_deref().filter(|a| !a.trim().is_empty()) {
            cmd.args(["-metadata", &format!("artist={artist}")]);
        }
    }

    cmd.arg(out_path);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| HlsDownloadError::Failed(format!("Impossible de lancer FFmpeg : {e}")))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| HlsDownloadError::Failed("Impossible d'ouvrir le pipe FFmpeg.".to_string()))?;
    let stderr_handle = child.stderr.take().map(|mut err_pipe| {
        tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = err_pipe.read_to_end(&mut buf).await;
            String::from_utf8_lossy(&buf).trim().to_string()
        })
    });

    let dl_start = Instant::now();
    let workers = concurrency.clamp(1, 24);
    // Generous lookahead window (~1.5–2 s at 70 MiB/s) so a brief straggler segment never
    // starves the worker pool before head-of-line hedging rescues it.
    let window_limit = (workers * 8).clamp(64, 144);
    let sem = Arc::new(Semaphore::new(workers));
    let window_sem = Arc::new(Semaphore::new(window_limit));
    let (tx, mut rx) =
        mpsc::channel::<Result<(usize, Vec<u8>, Option<OwnedSemaphorePermit>), HlsDownloadError>>(
            window_limit + 16,
        );
    let failed_flag = Arc::new(AtomicBool::new(false));

    // Decouple ordered FFmpeg `stdin` writes onto a dedicated async writer task so bursts of
    // buffered segments or momentary disk flushes never stall progress reporting or hedging.
    let (write_tx, mut write_rx) =
        mpsc::channel::<(Vec<u8>, Option<OwnedSemaphorePermit>)>(24);
    let failed_writer = Arc::clone(&failed_flag);
    let writer_handle = tokio::spawn(async move {
        let mut stdin = stdin;
        while let Some((buf, _w_permit)) = write_rx.recv().await {
            if let Err(e) = stdin.write_all(&buf).await {
                failed_writer.store(true, Ordering::Relaxed);
                return Err(HlsDownloadError::Failed(format!(
                    "Écriture vers le pipe FFmpeg interrompue : {e}"
                )));
            }
        }
        let _ = stdin.shutdown().await;
        Ok(())
    });

    let urls: Arc<Vec<String>> = Arc::new(playlist.segments.iter().map(|(_, u)| u.clone()).collect());
    let referer_owned = referer.map(|s| s.to_string());
    let cancel_prod = Arc::clone(&cancel_flag);
    let failed_prod = Arc::clone(&failed_flag);
    let client_prod = client.clone();
    let urls_prod = Arc::clone(&urls);
    let tx_prod = tx.clone();
    let ref_prod = referer_owned.clone();

    let producer = tokio::spawn(async move {
        for (idx, seg_url) in urls_prod.iter().enumerate() {
            if cancel_prod.load(Ordering::Relaxed) || failed_prod.load(Ordering::Relaxed) {
                break;
            }
            let Ok(window_permit) = Arc::clone(&window_sem).acquire_owned().await else {
                break;
            };
            if cancel_prod.load(Ordering::Relaxed) || failed_prod.load(Ordering::Relaxed) {
                drop(window_permit);
                break;
            }
            let Ok(permit) = Arc::clone(&sem).acquire_owned().await else {
                drop(window_permit);
                break;
            };
            if cancel_prod.load(Ordering::Relaxed) || failed_prod.load(Ordering::Relaxed) {
                drop(permit);
                drop(window_permit);
                break;
            }

            let tx_c = tx_prod.clone();
            let client_c = client_prod.clone();
            let url_c = seg_url.clone();
            let ref_c = ref_prod.clone();
            let cancel_c = Arc::clone(&cancel_prod);
            let failed_c = Arc::clone(&failed_prod);

            tokio::spawn(async move {
                let _permit = permit;
                if cancel_c.load(Ordering::Relaxed) || failed_c.load(Ordering::Relaxed) {
                    return;
                }
                let result = download_segment_with_retries(
                    &client_c,
                    &url_c,
                    ref_c.as_deref(),
                    &cancel_c,
                )
                .await;
                drop(_permit);
                match result {
                    Ok(bytes) => {
                        let _ = tx_c.send(Ok((idx, bytes, Some(window_permit)))).await;
                    }
                    Err(e) => {
                        failed_c.store(true, Ordering::Relaxed);
                        let _ = tx_c.send(Err(e)).await;
                    }
                }
            });
        }
    });

    let mut pending: BTreeMap<usize, (Vec<u8>, Option<OwnedSemaphorePermit>)> = BTreeMap::new();
    let mut next_write_idx = 0usize;
    let mut head_stuck_since = Instant::now();
    let mut head_hedges_sent: u8 = 0;
    let mut completed_count = 0usize;
    let mut downloaded_bytes = 0u64;
    let mut speed_meter = RollingSpeedMeter::new(dl_start);
    let mut last_emit = Instant::now()
        .checked_sub(Duration::from_millis(500))
        .unwrap_or_else(Instant::now);
    let mut first_error: Option<HlsDownloadError> = None;

    while next_write_idx < total_segs {
        if cancel_flag.load(Ordering::Relaxed) {
            first_error = Some(HlsDownloadError::Cancelled);
            break;
        }

        // Speculative fresh-socket hedge when a single head-of-line segment stalls while
        // newer segments keep arriving (breaks single-socket Cloudflare shaping / TCP stalls).
        if should_hedge_head(pending.len(), head_stuck_since.elapsed(), head_hedges_sent) {
            if let Some(hedge_url) = urls.get(next_write_idx).cloned() {
                head_hedges_sent += 1;
                let idx_h = next_write_idx;
                let tx_h = tx.clone();
                let ref_h = referer_owned.clone();
                let cancel_h = Arc::clone(&cancel_flag);
                let failed_h = Arc::clone(&failed_flag);
                tokio::spawn(async move {
                    if cancel_h.load(Ordering::Relaxed) || failed_h.load(Ordering::Relaxed) {
                        return;
                    }
                    if let Some(bytes) =
                        download_segment_hedged_fresh(&hedge_url, ref_h.as_deref(), &cancel_h).await
                    {
                        let _ = tx_h.send(Ok((idx_h, bytes, None))).await;
                    }
                });
            }
        }

        let recv_res = tokio::time::timeout(Duration::from_millis(350), rx.recv()).await;
        let msg = match recv_res {
            Ok(Some(m)) => m,
            Ok(None) => {
                if next_write_idx < total_segs {
                    first_error = Some(HlsDownloadError::Failed(
                        "Téléchargement interrompu avant la fin des segments HLS.".to_string(),
                    ));
                }
                break;
            }
            Err(_) => continue,
        };

        match msg {
            Ok((idx, data, window_permit)) => {
                // Ignore late duplicate from hedged/primary race without double-counting
                if idx < next_write_idx || pending.contains_key(&idx) {
                    drop(window_permit);
                    continue;
                }

                completed_count += 1;
                downloaded_bytes += data.len() as u64;
                pending.insert(idx, (data, window_permit));

                let prev_write_idx = next_write_idx;
                while let Some((buf, w_permit)) = pending.remove(&next_write_idx) {
                    if write_tx.send((buf, w_permit)).await.is_err() {
                        failed_flag.store(true, Ordering::Relaxed);
                        first_error = Some(HlsDownloadError::Failed(
                            "Écriture vers le pipe FFmpeg interrompue.".to_string(),
                        ));
                        break;
                    }
                    next_write_idx += 1;
                }
                if first_error.is_some() {
                    break;
                }
                if next_write_idx != prev_write_idx {
                    head_stuck_since = Instant::now();
                    head_hedges_sent = 0;
                }

                let now = Instant::now();
                if now.duration_since(last_emit) >= Duration::from_millis(200)
                    || completed_count == total_segs
                {
                    last_emit = now;
                    let speed_bps = speed_meter.record_and_speed(now, downloaded_bytes);
                    let ratio = (completed_count as f64 / total_segs.max(1) as f64).clamp(0.0, 1.0);
                    let est_total = if completed_count >= 2 {
                        Some(
                            ((downloaded_bytes as f64 / completed_count as f64)
                                * total_segs as f64)
                                .round() as u64,
                        )
                    } else {
                        None
                    };
                    let eta_secs = if let Some(total_b) = est_total.filter(|&t| t > downloaded_bytes)
                    {
                        if speed_bps > 1024.0 {
                            Some((((total_b - downloaded_bytes) as f64 / speed_bps).ceil()) as u64)
                        } else {
                            None
                        }
                    } else {
                        Some(0)
                    };
                    on_progress(HlsProgress {
                        completed_segments: completed_count,
                        total_segments: total_segs,
                        downloaded_bytes,
                        total_estimated_bytes: est_total,
                        percent: (ratio * 98.0).clamp(0.0, 98.0),
                        speed_bps,
                        eta_secs,
                        stage: "downloading",
                    });
                }
            }
            Err(e) => {
                failed_flag.store(true, Ordering::Relaxed);
                first_error = Some(e);
                break;
            }
        }
    }

    drop(pending);
    drop(tx);
    drop(rx);
    producer.abort();
    // Signal EOF to the dedicated FFmpeg stdin writer
    drop(write_tx);

    if let Some(err) = first_error {
        writer_handle.abort();
        let _ = child.kill().await;
        let _ = std::fs::remove_file(out_path);
        return Err(err);
    }

    match writer_handle.await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            let _ = child.kill().await;
            let _ = std::fs::remove_file(out_path);
            return Err(e);
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = std::fs::remove_file(out_path);
            return Err(HlsDownloadError::Failed(
                "Tâche d'écriture FFmpeg interrompue.".to_string(),
            ));
        }
    }

    let download_elapsed = dl_start.elapsed();
    let finalize_start = Instant::now();

    on_progress(HlsProgress {
        completed_segments: total_segs,
        total_segments: total_segs,
        downloaded_bytes,
        total_estimated_bytes: Some(downloaded_bytes),
        percent: 98.5,
        speed_bps: downloaded_bytes as f64 / download_elapsed.as_secs_f64().max(0.05),
        eta_secs: Some(0),
        stage: "remuxing",
    });

    let status = child
        .wait()
        .await
        .map_err(|e| HlsDownloadError::Failed(format!("Attente FFmpeg impossible : {e}")))?;
    let stderr_text = match stderr_handle {
        Some(h) => h.await.unwrap_or_default(),
        None => String::new(),
    };

    if !status.success() || !out_path.is_file() {
        let _ = std::fs::remove_file(out_path);
        return Err(HlsDownloadError::Failed(if stderr_text.is_empty() {
            "Échec de la finalisation FFmpeg en streaming.".to_string()
        } else {
            format!("Échec FFmpeg en streaming : {stderr_text}")
        }));
    }

    let remux_elapsed = finalize_start.elapsed();

    Ok(HlsDownloadResult {
        output_path: out_path.to_path_buf(),
        downloaded_bytes,
        total_segments: total_segs,
        duration_secs: playlist.total_duration,
        download_elapsed,
        remux_elapsed,
        cover_embedded: cover_attached,
    })
}

/// Runs a prepared FFmpeg command (which must already include `-progress pipe:1` as a
/// global option before `-i`) and streams real-time completion ratios (`0.0..=1.0`) from
/// `out_time_us` (preferred) or `total_size`, killing FFmpeg immediately on cancellation.
pub(crate) async fn run_ffmpeg_with_live_progress<F>(
    mut cmd: tokio::process::Command,
    expected_duration_secs: f64,
    expected_bytes: u64,
    cancel_flag: &AtomicBool,
    on_ratio: F,
) -> Result<(), (bool, String)>
where
    F: Fn(f64),
{
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| (false, format!("Impossible de lancer FFmpeg : {e}")))?;

    let stdout = child.stdout.take();
    let stderr_handle = child.stderr.take().map(|mut err_pipe| {
        tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = err_pipe.read_to_end(&mut buf).await;
            String::from_utf8_lossy(&buf).trim().to_string()
        })
    });

    if let Some(out_pipe) = stdout {
        let mut lines = tokio::io::BufReader::new(out_pipe).lines();
        let mut last_ratio = 0.0_f64;
        let mut last_emit = Instant::now()
            .checked_sub(Duration::from_millis(400))
            .unwrap_or_else(Instant::now);

        loop {
            if cancel_flag.load(Ordering::Relaxed) {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err((true, "Téléchargement annulé.".to_string()));
            }
            match tokio::time::timeout(Duration::from_millis(220), lines.next_line()).await {
                Ok(Ok(Some(line))) => {
                    let trimmed = line.trim();
                    let next_ratio = if let Some(us_str) = trimmed.strip_prefix("out_time_us=") {
                        if expected_duration_secs > 1.0 {
                            us_str
                                .parse::<f64>()
                                .ok()
                                .filter(|&v| v >= 0.0)
                                .map(|us| (us / 1_000_000.0 / expected_duration_secs).clamp(0.0, 1.0))
                        } else {
                            None
                        }
                    } else if let Some(sz_str) = trimmed.strip_prefix("total_size=") {
                        if expected_bytes > 0 {
                            sz_str
                                .parse::<f64>()
                                .ok()
                                .filter(|&v| v >= 0.0)
                                .map(|sz| (sz / expected_bytes as f64).clamp(0.0, 1.0))
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                    if let Some(r) = next_ratio {
                        let clamped = r.max(last_ratio);
                        let now = Instant::now();
                        if clamped > last_ratio + 0.004
                            && now.duration_since(last_emit) >= Duration::from_millis(160)
                        {
                            last_ratio = clamped;
                            last_emit = now;
                            on_ratio(clamped);
                        }
                    }
                }
                Ok(Ok(None)) => break,
                Ok(Err(_)) => break,
                Err(_) => continue,
            }
        }
    }

    if cancel_flag.load(Ordering::Relaxed) {
        let _ = child.kill().await;
        let _ = child.wait().await;
        return Err((true, "Téléchargement annulé.".to_string()));
    }

    let status = child
        .wait()
        .await
        .map_err(|e| (false, format!("Attente FFmpeg impossible : {e}")))?;
    let stderr_text = match stderr_handle {
        Some(h) => h.await.unwrap_or_default(),
        None => String::new(),
    };

    if status.success() {
        on_ratio(1.0);
        Ok(())
    } else {
        Err((false, stderr_text))
    }
}

/// High-speed native Rust HLS downloader + FFmpeg remuxer.
/// Supports both muxed VOD HLS playlists (e.g. Sharecloudy `.ts`) and demuxed master playlists
/// with separate video + audio renditions (e.g. Vidzy/Coflix), with automatic proxy unwrapping,
/// query-string token propagation, HTTP connection reuse, single-pass cover embedding, and
/// live `pipe:0` FFmpeg remuxing.
#[allow(clippy::too_many_arguments)]
pub async fn download_hls_native<F>(
    raw_url: &str,
    referer: Option<&str>,
    mode: &str,    // "video" | "audio"
    format: &str,  // "MP4" | "MKV" | "WEBM" | "MOV" | "MP3" | "M4A" | "OPUS" | "WAV" | "FLAC"
    quality: &str, // "Max" | "HD" | "720p" | ... or audio bitrate "320 kbps"
    concurrency: usize,
    staging_dir: &Path,
    output_stem: &str,
    ffmpeg_path: &Path,
    cover_spec: Option<HlsCoverSpec>,
    cancel_flag: Arc<AtomicBool>,
    on_progress: F,
) -> Result<HlsDownloadResult, HlsDownloadError>
where
    F: Fn(HlsProgress) + Send + Sync + 'static,
{
    let client = hls_download_client();

    // Unwrap proxy HLS wrappers (e.g. coflix.red/wp-json/coflix/v1/hls?u=...&r=...) so we talk
    // directly to the fast media CDN with the right Referer header.
    let (root_url, effective_referer) = match unwrap_hls_proxy_url(raw_url) {
        Some((inner_u, inner_r)) => (inner_u, inner_r.or_else(|| referer.map(|s| s.to_string()))),
        None => (raw_url.trim().to_string(), referer.map(|s| s.to_string())),
    };

    if cancel_flag.load(Ordering::Relaxed) {
        return Err(HlsDownloadError::Cancelled);
    }

    // Fetch root playlist AND normalize cover JPEG in parallel so cover embedding adds 0ms wait
    let (root_res, cover_path) = tokio::join!(
        fetch_text_with_referer(client, &root_url, effective_referer.as_deref()),
        async {
            let spec = cover_spec.as_ref()?;
            let (jpeg_bytes, _, _) = crate::thumbnail::fetch_cover_as_jpeg(
                &spec.thumb_url,
                spec.referer.as_deref(),
            )
            .await
            .ok()?;
            let path = staging_dir.join(".downplus_hls_cover.jpg");
            tokio::fs::write(&path, &jpeg_bytes).await.ok()?;
            Some(path)
        }
    );

    let root_text = root_res.map_err(HlsDownloadError::Failed)?;

    if !root_text.contains("#EXTM3U") {
        return Err(HlsDownloadError::Unsupported(
            "Réponse non-M3U8 (pas une playlist HLS standard)".to_string(),
        ));
    }

    let is_audio_mode = mode.eq_ignore_ascii_case("audio");

    // Resolve master playlist -> video track + optional separate audio track
    let (video_pl_opt, audio_pl_opt) = if root_text.contains("#EXT-X-STREAM-INF") {
        let (variants, audios) = parse_master_playlist(&root_text, &root_url, true);
        let chosen = pick_hls_variant(&variants, quality).ok_or_else(|| {
            HlsDownloadError::Unsupported("Aucune variante exploitable dans la master playlist".to_string())
        })?;
        let chosen_audio = pick_audio_rendition(&audios, chosen.audio_group.as_deref());

        if is_audio_mode {
            if let Some(aud) = chosen_audio {
                let (aud_url, aud_text) =
                    fetch_media_playlist_smart(client, &aud.uri, effective_referer.as_deref())
                        .await
                        .map_err(HlsDownloadError::Failed)?;
                let aud_pl = parse_media_playlist(&aud_text, &aud_url, true);
                (None, Some(aud_pl))
            } else {
                // Audio-only mode on muxed stream: download smallest variant to extract audio quickly
                let smallest = variants
                    .iter()
                    .min_by_key(|v| v.avg_bandwidth.unwrap_or(v.bandwidth))
                    .unwrap_or(chosen);
                let (v_url, v_text) =
                    fetch_media_playlist_smart(client, &smallest.url, effective_referer.as_deref())
                        .await
                        .map_err(HlsDownloadError::Failed)?;
                (Some(parse_media_playlist(&v_text, &v_url, true)), None)
            }
        } else {
            let (v_url, v_text) =
                fetch_media_playlist_smart(client, &chosen.url, effective_referer.as_deref())
                    .await
                    .map_err(HlsDownloadError::Failed)?;
            let v_pl = parse_media_playlist(&v_text, &v_url, true);

            let a_pl = if let Some(aud) = chosen_audio {
                let (a_url, a_text) =
                    fetch_media_playlist_smart(client, &aud.uri, effective_referer.as_deref())
                        .await
                        .map_err(HlsDownloadError::Failed)?;
                Some(parse_media_playlist(&a_text, &a_url, true))
            } else {
                None
            };
            (Some(v_pl), a_pl)
        }
    } else {
        (Some(parse_media_playlist(&root_text, &root_url, true)), None)
    };

    // Guard against encrypted / byte-range / live playlists -> seamlessly fall back to yt-dlp
    for pl in [&video_pl_opt, &audio_pl_opt].into_iter().flatten() {
        if pl.is_encrypted {
            return Err(HlsDownloadError::Unsupported(
                "Flux HLS chiffré (EXT-X-KEY)".to_string(),
            ));
        }
        if pl.has_byterange {
            return Err(HlsDownloadError::Unsupported(
                "Flux HLS avec EXT-X-BYTERANGE".to_string(),
            ));
        }
        if pl.segments.is_empty() {
            return Err(HlsDownloadError::Unsupported(
                "Playlist HLS sans segments".to_string(),
            ));
        }
    }

    let total_segments = video_pl_opt
        .as_ref()
        .map(|p| p.segments.len())
        .unwrap_or(0)
        + audio_pl_opt
            .as_ref()
            .map(|p| p.segments.len())
            .unwrap_or(0);
    let duration_secs = video_pl_opt
        .as_ref()
        .map(|p| p.total_duration)
        .or_else(|| audio_pl_opt.as_ref().map(|p| p.total_duration))
        .unwrap_or(0.0);

    let on_progress = Arc::new(on_progress);
    let ext = format.trim().to_ascii_lowercase();
    let out_path = staging_dir.join(format!("{output_stem}.{ext}"));

    // Fast path: single-track MPEG-TS HLS -> stream segments live into FFmpeg's `pipe:0`
    // so container remuxing happens concurrently with network I/O (zero intermediate `.ts`
    // file on disk and near-instant container finalization at EOF).
    let can_pipe_live = audio_pl_opt.is_none()
        && video_pl_opt.as_ref().is_some_and(|pl| !pl.is_fmp4 && pl.init_segment_url.is_none())
        && (is_audio_mode || ext != "webm");

    if can_pipe_live {
        if let Some(ref v_pl) = video_pl_opt {
            let res = download_mpegts_piped_to_ffmpeg(
                client,
                v_pl,
                effective_referer.as_deref(),
                is_audio_mode,
                &ext,
                quality,
                &out_path,
                cover_path.as_deref(),
                cover_spec.as_ref(),
                ffmpeg_path,
                concurrency,
                cancel_flag,
                on_progress,
            )
            .await;
            if let Some(ref cp) = cover_path {
                let _ = std::fs::remove_file(cp);
            }
            return res;
        }
    }

    let global_completed = Arc::new(AtomicUsize::new(0));
    let global_bytes = Arc::new(AtomicU64::new(0));
    let dl_start = Instant::now();

    let video_temp = video_pl_opt.as_ref().map(|pl| {
        staging_dir.join(if pl.is_fmp4 {
            "native_hls_video.m4s"
        } else {
            "native_hls_video.ts"
        })
    });
    let audio_temp = audio_pl_opt.as_ref().map(|pl| {
        staging_dir.join(if pl.is_fmp4 {
            "native_hls_audio.m4s"
        } else {
            "native_hls_audio.ts"
        })
    });

    // Share one dynamic worker pool across video & audio tracks so as soon as the tiny audio
    // track completes, 100% of connection slots automatically dedicate themselves to video.
    let workers = concurrency.clamp(1, 24);
    let shared_sem = Arc::new(Semaphore::new(workers));
    let max_buffered = (workers * 8).clamp(64, 144);

    match (&video_pl_opt, &video_temp, &audio_pl_opt, &audio_temp) {
        (Some(v_pl), Some(v_path), Some(a_pl), Some(a_path)) => {
            let (r_v, r_a) = tokio::join!(
                download_track_sequential(
                    client,
                    v_pl,
                    effective_referer.as_deref(),
                    v_path,
                    Arc::clone(&shared_sem),
                    max_buffered,
                    Arc::clone(&cancel_flag),
                    Arc::clone(&global_completed),
                    Arc::clone(&global_bytes),
                    total_segments,
                    dl_start,
                    Arc::clone(&on_progress),
                ),
                download_track_sequential(
                    client,
                    a_pl,
                    effective_referer.as_deref(),
                    a_path,
                    Arc::clone(&shared_sem),
                    max_buffered,
                    Arc::clone(&cancel_flag),
                    Arc::clone(&global_completed),
                    Arc::clone(&global_bytes),
                    total_segments,
                    dl_start,
                    Arc::clone(&on_progress),
                )
            );
            r_v?;
            r_a?;
        }
        (Some(v_pl), Some(v_path), None, None) => {
            download_track_sequential(
                client,
                v_pl,
                effective_referer.as_deref(),
                v_path,
                shared_sem,
                max_buffered,
                Arc::clone(&cancel_flag),
                Arc::clone(&global_completed),
                Arc::clone(&global_bytes),
                total_segments,
                dl_start,
                Arc::clone(&on_progress),
            )
            .await?;
        }
        (None, None, Some(a_pl), Some(a_path)) => {
            download_track_sequential(
                client,
                a_pl,
                effective_referer.as_deref(),
                a_path,
                shared_sem,
                max_buffered,
                Arc::clone(&cancel_flag),
                Arc::clone(&global_completed),
                Arc::clone(&global_bytes),
                total_segments,
                dl_start,
                Arc::clone(&on_progress),
            )
            .await?;
        }
        _ => {
            return Err(HlsDownloadError::Failed(
                "Aucune piste média disponible dans le flux HLS.".to_string(),
            ));
        }
    }

    let download_elapsed = dl_start.elapsed();
    let downloaded_bytes = global_bytes.load(Ordering::Relaxed);

    if cancel_flag.load(Ordering::Relaxed) {
        return Err(HlsDownloadError::Cancelled);
    }

    // Phase 2: Fast local FFmpeg remux (or audio extraction) with live progress streaming
    // (`94% -> 99.5%`) so the bar never stalls statically during large multi-GB muxing.
    let avg_dl_speed = downloaded_bytes as f64 / download_elapsed.as_secs_f64().max(0.05);
    on_progress(HlsProgress {
        completed_segments: total_segments,
        total_segments,
        downloaded_bytes,
        total_estimated_bytes: Some(downloaded_bytes),
        percent: 94.2,
        speed_bps: avg_dl_speed,
        eta_secs: Some(0),
        stage: "remuxing",
    });

    let remux_start = Instant::now();

    let can_embed_cover_mp4 = !is_audio_mode && matches!(ext.as_str(), "mp4" | "m4v" | "mov");
    let can_embed_cover_mkv = !is_audio_mode && ext == "mkv";
    let can_embed_cover_audio = is_audio_mode && matches!(ext.as_str(), "mp3" | "m4a" | "flac");
    let cover_attached = cover_path.is_some()
        && (can_embed_cover_mp4 || can_embed_cover_mkv || can_embed_cover_audio);

    let build_remux_cmd = |use_aac_bsf: bool| {
        let mut cmd = hidden_tokio_command(ffmpeg_path);
        cmd.args([
            "-y",
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-progress",
            "pipe:1",
        ]);

        let has_both = video_temp.is_some() && audio_temp.is_some();
        let mut input_count = 0usize;
        if let Some(ref v_path) = video_temp {
            cmd.arg("-i").arg(v_path);
            input_count += 1;
        }
        if let Some(ref a_path) = audio_temp {
            cmd.arg("-i").arg(a_path);
            input_count += 1;
        }
        let cover_input_idx = if cover_attached && (can_embed_cover_mp4 || can_embed_cover_audio) {
            if let Some(ref cp) = cover_path {
                cmd.arg("-i").arg(cp);
                let idx = input_count;
                input_count += 1;
                Some(idx)
            } else {
                None
            }
        } else {
            None
        };
        let _ = input_count;

        if is_audio_mode {
            if let Some(c_idx) = cover_input_idx {
                cmd.args(["-map", "0:a:0", "-map", &format!("{c_idx}:v:0")]);
            } else {
                cmd.arg("-vn");
            }
            let bitrate_digits: String = quality.chars().filter(|c| c.is_ascii_digit()).collect();
            let kbps = if !bitrate_digits.is_empty() {
                format!("{bitrate_digits}k")
            } else {
                "320k".to_string()
            };
            match ext.as_str() {
                "mp3" => {
                    cmd.args(["-c:a", "libmp3lame", "-b:a", &kbps]);
                    if cover_input_idx.is_some() {
                        cmd.args([
                            "-c:v",
                            "mjpeg",
                            "-id3v2_version",
                            "3",
                            "-disposition:v:0",
                            "attached_pic",
                        ]);
                    }
                }
                "m4a" => {
                    cmd.args(["-c:a", "aac", "-b:a", &kbps]);
                    if cover_input_idx.is_some() {
                        cmd.args(["-c:v", "mjpeg", "-disposition:v:0", "attached_pic"]);
                    }
                }
                "opus" => {
                    cmd.args(["-c:a", "libopus", "-b:a", &kbps]);
                }
                "flac" => {
                    cmd.args(["-c:a", "flac"]);
                    if cover_input_idx.is_some() {
                        cmd.args(["-c:v", "mjpeg", "-disposition:v:0", "attached_pic"]);
                    }
                }
                "wav" => {
                    cmd.args(["-c:a", "pcm_s16le"]);
                }
                _ => {
                    cmd.args(["-c:a", "copy"]);
                }
            }
        } else {
            if has_both {
                cmd.args(["-map", "0:v:0", "-map", "1:a:0"]);
            } else {
                cmd.args(["-map", "0:v:0?", "-map", "0:a:0?"]);
            }
            if let Some(c_idx) = cover_input_idx {
                cmd.args(["-map", &format!("{c_idx}:v:0")]);
            }
            let is_mp4_family = matches!(ext.as_str(), "mp4" | "mov" | "m4v");
            let is_webm = ext == "webm";
            if is_webm {
                cmd.args(["-c:v", "libvpx-vp9", "-crf", "30", "-b:v", "0", "-c:a", "libopus"]);
            } else {
                cmd.args(["-c", "copy"]);
                if cover_input_idx.is_some() && is_mp4_family {
                    cmd.args(["-c:v:1", "mjpeg", "-disposition:v:1", "attached_pic"]);
                } else if cover_attached && can_embed_cover_mkv {
                    if let Some(ref cp) = cover_path {
                        cmd.arg("-attach")
                            .arg(cp)
                            .args([
                                "-metadata:s:t",
                                "mimetype=image/jpeg",
                                "-metadata:s:t",
                                "filename=cover.jpg",
                            ]);
                    }
                }
                if is_mp4_family && use_aac_bsf {
                    cmd.args(["-bsf:a", "aac_adtstoasc"]);
                }
            }
        }

        if let Some(ref spec) = cover_spec {
            if let Some(ref title) = spec.title.as_deref().filter(|t| !t.trim().is_empty()) {
                cmd.args(["-metadata", &format!("title={title}")]);
            }
            if let Some(ref artist) = spec.artist.as_deref().filter(|a| !a.trim().is_empty()) {
                cmd.args(["-metadata", &format!("artist={artist}")]);
            }
        }

        cmd.arg(&out_path);
        cmd
    };

    let audio_is_ts = audio_pl_opt
        .as_ref()
        .or(video_pl_opt.as_ref())
        .is_some_and(|p| !p.is_fmp4);

    let emit_remux_ratio = |ratio: f64| {
        let pct = (94.2 + ratio.clamp(0.0, 1.0) * 5.3).clamp(94.2, 99.5);
        on_progress(HlsProgress {
            completed_segments: total_segments,
            total_segments,
            downloaded_bytes,
            total_estimated_bytes: Some(downloaded_bytes),
            percent: pct,
            speed_bps: avg_dl_speed,
            eta_secs: Some(0),
            stage: "remuxing",
        });
    };

    let mut remux_res = run_ffmpeg_with_live_progress(
        build_remux_cmd(audio_is_ts),
        duration_secs,
        downloaded_bytes,
        &cancel_flag,
        emit_remux_ratio,
    )
    .await;

    // Retry without `-bsf:a aac_adtstoasc` if the audio stream is non-AAC (e.g. MP3/AC3 in MPEG-TS)
    if matches!(remux_res, Err((false, _))) && audio_is_ts && !is_audio_mode {
        let _ = std::fs::remove_file(&out_path);
        remux_res = run_ffmpeg_with_live_progress(
            build_remux_cmd(false),
            duration_secs,
            downloaded_bytes,
            &cancel_flag,
            emit_remux_ratio,
        )
        .await;
    }

    // Clean up raw intermediate stream & cover files immediately
    if let Some(ref p) = video_temp {
        let _ = std::fs::remove_file(p);
    }
    if let Some(ref p) = audio_temp {
        let _ = std::fs::remove_file(p);
    }
    if let Some(ref cp) = cover_path {
        let _ = std::fs::remove_file(cp);
    }

    match remux_res {
        Ok(()) if out_path.is_file() => {}
        Err((true, _)) => {
            let _ = std::fs::remove_file(&out_path);
            return Err(HlsDownloadError::Cancelled);
        }
        Err((false, stderr)) => {
            let _ = std::fs::remove_file(&out_path);
            return Err(HlsDownloadError::Failed(if stderr.is_empty() {
                "Échec du remuxage FFmpeg du flux HLS.".to_string()
            } else {
                format!("Échec du remuxage FFmpeg : {stderr}")
            }));
        }
        Ok(()) => {
            return Err(HlsDownloadError::Failed(
                "Échec du remuxage FFmpeg du flux HLS.".to_string(),
            ));
        }
    }

    let remux_elapsed = remux_start.elapsed();

    Ok(HlsDownloadResult {
        output_path: out_path,
        downloaded_bytes,
        total_segments,
        duration_secs,
        download_elapsed,
        remux_elapsed,
        cover_embedded: cover_attached,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unwraps_coflix_hls_proxy_url_with_referer() {
        let wrapped = "https://coflix.red/wp-json/coflix/v1/hls?u=https%3A%2F%2Fu14.vidzy.org%2Fhls%2Fvlnsop2mca3b%2Fmaster.m3u8%3Fs%3DSAmoq4FRoh8IyrLXMAXgrQ%26e%3D1798567734&r=https%3A%2F%2Fvidzy.org%2Fembed-vlnsop2mca3b.html";
        let (u, r) = unwrap_hls_proxy_url(wrapped).expect("should unwrap");
        assert_eq!(
            u,
            "https://u14.vidzy.org/hls/vlnsop2mca3b/master.m3u8?s=SAmoq4FRoh8IyrLXMAXgrQ&e=1798567734"
        );
        assert_eq!(r.as_deref(), Some("https://vidzy.org/embed-vlnsop2mca3b.html"));
        assert!(unwrap_hls_proxy_url("https://www.youtube.com/watch?v=abc").is_none());
    }

    #[test]
    fn parses_master_playlist_with_separate_audio_and_propagates_query() {
        let master = r#"#EXTM3U
#EXT-X-VERSION:6
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="VF",LANGUAGE="fr",DEFAULT=YES,AUTOSELECT=YES,URI="a0/index.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=900000,RESOLUTION=640x360,CODECS="avc1.4d401f,mp4a.40.2",AUDIO="aud"
v_sd/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=3200000,RESOLUTION=1280x720,CODECS="avc1.640028,mp4a.40.2",AUDIO="aud"
v_hd/index.m3u8
"#;
        let base = "https://u14.vidzy.org/hls/vlnsop2mca3b/master.m3u8?s=tok&e=123";
        let (variants, audios) = parse_master_playlist(master, base, true);
        assert_eq!(variants.len(), 2);
        assert_eq!(audios.len(), 1);
        assert_eq!(
            audios[0].uri,
            "https://u14.vidzy.org/hls/vlnsop2mca3b/a0/index.m3u8?s=tok&e=123"
        );

        let best = pick_hls_variant(&variants, "Max").unwrap();
        assert_eq!(best.height, Some(720));
        assert_eq!(
            best.url,
            "https://u14.vidzy.org/hls/vlnsop2mca3b/v_hd/index.m3u8?s=tok&e=123"
        );

        let low = pick_hls_variant(&variants, "360p").unwrap();
        assert_eq!(low.height, Some(360));
    }

    #[test]
    fn parses_media_playlist_segments_and_encryption_flag() {
        let media = r#"#EXTM3U
#EXT-X-VERSION:3
#EXTINF:10.5,
seg0.ts
#EXTINF:8.0,
seg1.ts
"#;
        let base = "https://cdn.example.com/hls/v_hd/index.m3u8?s=tok";
        let pl = parse_media_playlist(media, base, true);
        assert!(!pl.is_encrypted);
        assert_eq!(pl.segments.len(), 2);
        assert!((pl.total_duration - 18.5).abs() < 0.01);
        assert_eq!(pl.segments[0].1, "https://cdn.example.com/hls/v_hd/seg0.ts?s=tok");

        let enc = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n#EXTINF:5,\n0.ts\n";
        assert!(parse_media_playlist(enc, base, true).is_encrypted);
    }

    #[test]
    fn rolling_speed_meter_tracks_recent_window() {
        let t0 = Instant::now();
        let mut meter = RollingSpeedMeter::new(t0);
        // Simulate 60 MiB/s burst for 1s, then 20 MiB/s steady over 4s
        let _ = meter.record_and_speed(t0 + Duration::from_secs(1), 60_000_000);
        let _ = meter.record_and_speed(t0 + Duration::from_secs(2), 80_000_000);
        let _ = meter.record_and_speed(t0 + Duration::from_secs(4), 120_000_000);
        let recent = meter.record_and_speed(t0 + Duration::from_secs(5), 140_000_000);
        assert!(
            (recent - 20_000_000.0).abs() < 1_000_000.0,
            "expected ~20 MB/s rolling speed, got {recent}"
        );
    }

    #[test]
    fn head_of_line_hedging_triggers_only_on_real_stragglers() {
        // Normal fast operation: no pending backlog or short elapsed -> never hedges
        assert!(!should_hedge_head(0, Duration::from_secs(10), 0));
        assert!(!should_hedge_head(12, Duration::from_millis(900), 0));
        assert!(!should_hedge_head(3, Duration::from_millis(2500), 0));

        // Straggler while >= 8 newer segments raced ahead -> hedges at 1.4 s
        assert!(should_hedge_head(8, Duration::from_millis(1400), 0));
        // Even with 1 pending segment, a 3 s head stall triggers a fresh-socket hedge
        assert!(should_hedge_head(1, Duration::from_secs(3), 0));
        // Second hedge only if still severely stuck after 5 s with >= 12 pending
        assert!(!should_hedge_head(12, Duration::from_secs(4), 1));
        assert!(should_hedge_head(12, Duration::from_secs(5), 1));
        // Cap at 2 hedges per segment
        assert!(!should_hedge_head(64, Duration::from_secs(30), 2));
    }
}
