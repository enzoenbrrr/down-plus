use crate::hls::HlsCoverSpec;
use crate::tools::hidden_tokio_command;
use reqwest::header::{
    HeaderMap, HeaderName, HeaderValue, CONTENT_RANGE, CONTENT_TYPE, RANGE, USER_AGENT,
};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

const DEFAULT_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const MIN_RANGE_SPLIT_BYTES: u64 = 512 * 1024;
const MIN_CHUNK_BYTES: u64 = 2 * 1024 * 1024;
const MAX_CHUNK_BYTES: u64 = 8 * 1024 * 1024;
const STREAM_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const STREAM_CACHE_MAX_ENTRIES: usize = 25;

static HTTP_RANGE_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

pub fn http_range_client() -> &'static reqwest::Client {
    HTTP_RANGE_CLIENT.get_or_init(|| {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(DEFAULT_UA));
        reqwest::Client::builder()
            .default_headers(headers)
            .dns_resolver(crate::coflix::doh_dns_resolver())
            // Independent HTTP/1.1 TCP sockets (aria2c-style): avoids single-connection HTTP/2
            // multiplexing stalls and GOAWAY/RST_STREAM bursts on YouTube googlevideo.com.
            .http1_only()
            .pool_max_idle_per_host(32)
            .pool_idle_timeout(Duration::from_secs(45))
            .tcp_nodelay(true)
            .connect_timeout(Duration::from_secs(15))
            .build()
            .expect("failed to build HTTP Range client")
    })
}

fn is_googlevideo_url(url: &str) -> bool {
    url.to_ascii_lowercase().contains("googlevideo.com")
}

fn extract_clen_from_url(url: &str) -> Option<u64> {
    let query = url.split_once('?')?.1;
    for pair in query.split('&') {
        if let Some(val) = pair.strip_prefix("clen=") {
            if let Ok(n) = val.parse::<u64>() {
                if n > 0 {
                    return Some(n);
                }
            }
        }
    }
    None
}

fn append_googlevideo_range(url: &str, start: u64, end: u64) -> String {
    if url.contains("range=") {
        url.to_string()
    } else if url.contains('?') {
        format!("{url}&range={start}-{end}")
    } else {
        format!("{url}?range={start}-{end}")
    }
}

#[derive(Debug, Clone)]
pub struct DirectHttpFormat {
    pub url: String,
    pub ext: String,
    pub vcodec: String,
    pub acodec: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub tbr: Option<f64>,
    pub abr: Option<f64>,
    pub filesize: Option<u64>,
    pub language_preference: i64,
    pub http_headers: HashMap<String, String>,
}

impl DirectHttpFormat {
    pub fn has_video(&self) -> bool {
        !self.vcodec.is_empty() && !self.vcodec.eq_ignore_ascii_case("none")
    }

    pub fn has_audio(&self) -> bool {
        !self.acodec.is_empty() && !self.acodec.eq_ignore_ascii_case("none")
    }

    pub fn effective_height(&self) -> u32 {
        match (self.width, self.height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => {
                let short = w.min(h);
                let long = w.max(h);
                short.max((long * 9 + 8) / 16)
            }
            (_, Some(h)) => h,
            _ => 0,
        }
    }
}

#[derive(Debug, Clone)]
struct CachedFormatsEntry {
    formats: Vec<DirectHttpFormat>,
    cached_at: Instant,
}

static PROBED_FORMATS_CACHE: OnceLock<Mutex<HashMap<String, CachedFormatsEntry>>> = OnceLock::new();

fn formats_cache() -> &'static Mutex<HashMap<String, CachedFormatsEntry>> {
    PROBED_FORMATS_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn cache_probed_http_formats(source_url: &str, formats: Vec<DirectHttpFormat>) {
    if formats.is_empty() {
        return;
    }
    let key = source_url.trim().to_string();
    if let Ok(mut map) = formats_cache().lock() {
        // Evict expired entries
        let now = Instant::now();
        map.retain(|_, v| now.duration_since(v.cached_at) < STREAM_CACHE_TTL);
        if map.len() >= STREAM_CACHE_MAX_ENTRIES {
            if let Some(oldest_key) = map
                .iter()
                .min_by_key(|(_, v)| v.cached_at)
                .map(|(k, _)| k.clone())
            {
                map.remove(&oldest_key);
            }
        }
        map.insert(
            key,
            CachedFormatsEntry {
                formats,
                cached_at: now,
            },
        );
    }
}

pub fn get_cached_probed_http_formats(source_url: &str) -> Option<Vec<DirectHttpFormat>> {
    let key = source_url.trim();
    let mut map = formats_cache().lock().ok()?;
    let entry = map.get(key)?;
    if entry.cached_at.elapsed() >= STREAM_CACHE_TTL {
        map.remove(key);
        return None;
    }
    Some(entry.formats.clone())
}

fn parse_headers_map(val: Option<&Value>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(obj) = val.and_then(|v| v.as_object()) else {
        return out;
    };
    for (k, v) in obj {
        if let Some(s) = v.as_str() {
            if !s.is_empty() {
                out.insert(k.clone(), s.to_string());
            }
        }
    }
    out
}

fn is_direct_http_format(proto: &str, url: &str) -> bool {
    let p = proto.trim().to_ascii_lowercase();
    if !matches!(p.as_str(), "https" | "http" | "") {
        return false;
    }
    let u = url.trim().to_ascii_lowercase();
    if !u.starts_with("http://") && !u.starts_with("https://") {
        return false;
    }
    if u.contains(".m3u8")
        || u.contains(".mpd")
        || u.contains("manifest.googlevideo.com")
        || u.contains("/hls_playlist/")
    {
        return false;
    }
    true
}

/// Extracts all direct single-file HTTP(S) formats (with their per-format HTTP headers)
/// from `yt-dlp --dump-single-json` output.
pub fn extract_direct_http_formats(json: &Value) -> Vec<DirectHttpFormat> {
    if json.get("is_live").and_then(|v| v.as_bool()) == Some(true) {
        return Vec::new();
    }
    let top_headers = parse_headers_map(json.get("http_headers"));
    let mut out = Vec::new();

    if let Some(arr) = json.get("formats").and_then(|v| v.as_array()) {
        for f in arr {
            if f.get("has_drm").and_then(|v| v.as_bool()) == Some(true) {
                continue;
            }
            let Some(url) = f.get("url").and_then(|v| v.as_str()) else {
                continue;
            };
            let proto = f.get("protocol").and_then(|v| v.as_str()).unwrap_or("");
            if !is_direct_http_format(proto, url) {
                continue;
            }
            let ext = f
                .get("ext")
                .and_then(|v| v.as_str())
                .unwrap_or("mp4")
                .to_ascii_lowercase();
            if matches!(ext.as_str(), "mhtml" | "vtt" | "srt" | "ttml" | "jpg" | "png" | "webp") {
                continue;
            }
            let vcodec = f
                .get("vcodec")
                .and_then(|v| v.as_str())
                .unwrap_or("none")
                .to_string();
            let acodec = f
                .get("acodec")
                .and_then(|v| v.as_str())
                .unwrap_or("none")
                .to_string();
            if vcodec.eq_ignore_ascii_case("none") && acodec.eq_ignore_ascii_case("none") {
                continue;
            }

            let mut headers = top_headers.clone();
            for (k, v) in parse_headers_map(f.get("http_headers")) {
                headers.insert(k, v);
            }

            let mut lang_pref = f
                .get("language_preference")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            if let Some(note) = f.get("format_note").and_then(|v| v.as_str()) {
                if note.to_ascii_lowercase().contains("original") {
                    lang_pref = lang_pref.max(10);
                }
            }

            out.push(DirectHttpFormat {
                url: url.to_string(),
                ext,
                vcodec,
                acodec,
                width: f.get("width").and_then(|v| v.as_u64()).map(|v| v as u32),
                height: f.get("height").and_then(|v| v.as_u64()).map(|v| v as u32),
                fps: f.get("fps").and_then(|v| v.as_f64()),
                tbr: f.get("tbr").and_then(|v| v.as_f64()),
                abr: f.get("abr").and_then(|v| v.as_f64()),
                filesize: f
                    .get("filesize")
                    .and_then(|v| v.as_u64())
                    .or_else(|| f.get("filesize_approx").and_then(|v| v.as_u64())),
                language_preference: lang_pref,
                http_headers: headers,
            });
        }
    } else if let Some(url) = json.get("url").and_then(|v| v.as_str()) {
        let proto = json.get("protocol").and_then(|v| v.as_str()).unwrap_or("");
        if is_direct_http_format(proto, url) {
            out.push(DirectHttpFormat {
                url: url.to_string(),
                ext: json
                    .get("ext")
                    .and_then(|v| v.as_str())
                    .unwrap_or("mp4")
                    .to_ascii_lowercase(),
                vcodec: json
                    .get("vcodec")
                    .and_then(|v| v.as_str())
                    .unwrap_or("avc1")
                    .to_string(),
                acodec: json
                    .get("acodec")
                    .and_then(|v| v.as_str())
                    .unwrap_or("mp4a")
                    .to_string(),
                width: json.get("width").and_then(|v| v.as_u64()).map(|v| v as u32),
                height: json.get("height").and_then(|v| v.as_u64()).map(|v| v as u32),
                fps: json.get("fps").and_then(|v| v.as_f64()),
                tbr: json.get("tbr").and_then(|v| v.as_f64()),
                abr: json.get("abr").and_then(|v| v.as_f64()),
                filesize: json
                    .get("filesize")
                    .and_then(|v| v.as_u64())
                    .or_else(|| json.get("filesize_approx").and_then(|v| v.as_u64())),
                language_preference: 0,
                http_headers: top_headers,
            });
        }
    }

    out
}

#[derive(Debug, Clone)]
pub enum SelectedHttpStreams {
    /// Single muxed video+audio stream (e.g. Instagram, TikTok, direct MP4) or audio-only stream.
    Single(DirectHttpFormat),
    /// Separate DASH video + audio streams (e.g. YouTube 1080p/2K/4K/60fps).
    Split {
        video: DirectHttpFormat,
        audio: DirectHttpFormat,
    },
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

fn fps_target_limit(fps: &str) -> Option<f64> {
    let trimmed = fps.trim();
    if trimmed.eq_ignore_ascii_case("max") || trimmed.eq_ignore_ascii_case("auto") {
        return None;
    }
    let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<f64>().ok().filter(|&v| v > 0.0)
}

fn video_codec_preference(vcodec: &str, ext: &str, target_fmt: &str) -> u8 {
    let vc = vcodec.to_ascii_lowercase();
    match target_fmt {
        "mp4" | "mov" | "m4v" => {
            if vc.starts_with("avc") || vc.starts_with("h264") {
                4
            } else if (vc.starts_with("av01") || vc.starts_with("hevc") || vc.starts_with("hvc1"))
                && ext == "mp4"
            {
                3
            } else if ext == "mp4" {
                3
            } else if vc.starts_with("vp09") || vc.starts_with("vp9") {
                2
            } else {
                1
            }
        }
        "webm" => {
            if vc.starts_with("vp09") || vc.starts_with("vp9") || vc.starts_with("av01") {
                4
            } else {
                1
            }
        }
        _ => {
            // MKV accepts all modern codecs cleanly via -c copy
            if vc.starts_with("av01") || vc.starts_with("vp09") || vc.starts_with("vp9") {
                3
            } else if vc.starts_with("avc") || vc.starts_with("h264") {
                3
            } else {
                2
            }
        }
    }
}

fn audio_codec_preference(acodec: &str, ext: &str, target_fmt: &str) -> u8 {
    let ac = acodec.to_ascii_lowercase();
    match target_fmt {
        "mp4" | "mov" | "m4v" | "m4a" => {
            if ac.starts_with("mp4a") || ac.contains("aac") || ext == "m4a" {
                4
            } else if ac.contains("opus") {
                2
            } else {
                1
            }
        }
        "webm" | "opus" => {
            if ac.contains("opus") || ext == "webm" {
                4
            } else {
                2
            }
        }
        _ => {
            if ac.contains("opus") || ac.starts_with("mp4a") || ac.contains("aac") {
                3
            } else {
                2
            }
        }
    }
}

/// Selects the optimal direct HTTP stream(s) matching the user's mode, quality, FPS, and container.
pub fn select_http_streams(
    formats: &[DirectHttpFormat],
    mode: &str,
    quality: &str,
    fps: &str,
    target_format: &str,
) -> Option<SelectedHttpStreams> {
    if formats.is_empty() {
        return None;
    }
    let fmt = target_format.trim().to_ascii_lowercase();

    let pick_best_audio = |prefer_fmt: &str| -> Option<DirectHttpFormat> {
        let audio_only: Vec<&DirectHttpFormat> = formats
            .iter()
            .filter(|f| f.has_audio() && !f.has_video())
            .collect();
        let pool = if !audio_only.is_empty() {
            audio_only
        } else {
            formats.iter().filter(|f| f.has_audio()).collect()
        };
        pool.into_iter()
            .max_by(|a, b| {
                let pa = audio_codec_preference(&a.acodec, &a.ext, prefer_fmt);
                let pb = audio_codec_preference(&b.acodec, &b.ext, prefer_fmt);
                let ba = a.abr.or(a.tbr).unwrap_or(0.0);
                let bb = b.abr.or(b.tbr).unwrap_or(0.0);
                a.language_preference
                    .cmp(&b.language_preference)
                    .then_with(|| pa.cmp(&pb))
                    .then_with(|| ba.partial_cmp(&bb).unwrap_or(std::cmp::Ordering::Equal))
            })
            .cloned()
    };

    if mode.eq_ignore_ascii_case("audio") {
        return pick_best_audio(&fmt).map(SelectedHttpStreams::Single);
    }

    let video_candidates: Vec<&DirectHttpFormat> =
        formats.iter().filter(|f| f.has_video()).collect();
    if video_candidates.is_empty() {
        return None;
    }

    let target_h = quality_target_height(quality);
    let target_fps = fps_target_limit(fps);

    // Filter by requested quality ceiling (+16px tolerance) and FPS ceiling (+2fps tolerance)
    let mut filtered: Vec<&DirectHttpFormat> = video_candidates
        .iter()
        .copied()
        .filter(|f| {
            let h = f.effective_height();
            let h_ok = match target_h {
                Some(th) => h > 0 && h <= th + 16,
                None => true,
            };
            let fps_ok = match (target_fps, f.fps) {
                (Some(tf), Some(ff)) => ff <= tf + 2.0,
                _ => true,
            };
            h_ok && fps_ok
        })
        .collect();

    if filtered.is_empty() {
        // Relax FPS filter first, then fall back to smallest available above target height
        filtered = video_candidates
            .iter()
            .copied()
            .filter(|f| match target_h {
                Some(th) => f.effective_height() <= th + 16,
                None => true,
            })
            .collect();
    }
    if filtered.is_empty() {
        filtered = video_candidates;
    }

    // Rank by (effective_height, fps, codec_pref, bitrate)
    let best_video = filtered
        .into_iter()
        .max_by(|a, b| {
            let ha = a.effective_height();
            let hb = b.effective_height();
            let fa = a.fps.unwrap_or(30.0).round() as u32;
            let fb = b.fps.unwrap_or(30.0).round() as u32;
            let ca = video_codec_preference(&a.vcodec, &a.ext, &fmt);
            let cb = video_codec_preference(&b.vcodec, &b.ext, &fmt);
            let ta = a.tbr.unwrap_or(0.0);
            let tb = b.tbr.unwrap_or(0.0);
            ha.cmp(&hb)
                .then_with(|| fa.cmp(&fb))
                .then_with(|| ca.cmp(&cb))
                .then_with(|| ta.partial_cmp(&tb).unwrap_or(std::cmp::Ordering::Equal))
        })?
        .clone();

    if best_video.has_audio() {
        Some(SelectedHttpStreams::Single(best_video))
    } else {
        let best_audio = pick_best_audio(&fmt)?;
        Some(SelectedHttpStreams::Split {
            video: best_video,
            audio: best_audio,
        })
    }
}

#[derive(Debug, Clone)]
pub struct HttpRangeProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub speed_bps: f64,
    pub eta_secs: Option<u64>,
    pub stage: &'static str, // "downloading" | "remuxing"
}

#[derive(Debug)]
pub enum HttpRangeError {
    Unsupported(String),
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for HttpRangeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported(m) => write!(f, "HTTP Range non applicable : {m}"),
            Self::Cancelled => write!(f, "Téléchargement annulé."),
            Self::Failed(m) => write!(f, "{m}"),
        }
    }
}

pub struct HttpRangeResult {
    pub output_path: PathBuf,
    pub downloaded_bytes: u64,
    pub download_elapsed: Duration,
    pub remux_elapsed: Duration,
    pub cover_embedded: bool,
}

fn build_request_headers(raw: &HashMap<String, String>) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (k, v) in raw {
        // Never forward Range or Accept-Encoding: gzip (we want raw byte offsets for Range chunks)
        let kl = k.to_ascii_lowercase();
        if kl == "range" || kl == "accept-encoding" || kl == "host" || kl == "content-length" {
            continue;
        }
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            map.insert(name, val);
        }
    }
    if !map.contains_key(USER_AGENT) {
        map.insert(USER_AGENT, HeaderValue::from_static(DEFAULT_UA));
    }
    map
}

fn parse_content_range_total(header_val: &str) -> Option<u64> {
    // Format: "bytes 0-0/123456789"
    let (_, total_str) = header_val.split_once('/')?;
    let trimmed = total_str.trim();
    if trimmed == "*" {
        return None;
    }
    trimmed.parse::<u64>().ok().filter(|&n| n > 0)
}

#[cfg(windows)]
fn write_at_offset(file: &File, offset: u64, mut data: &[u8]) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    let mut pos = offset;
    while !data.is_empty() {
        let written = file.seek_write(data, pos)?;
        if written == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "seek_write returned 0",
            ));
        }
        pos += written as u64;
        data = &data[written..];
    }
    Ok(())
}

#[cfg(unix)]
fn write_at_offset(file: &File, offset: u64, mut data: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    let mut pos = offset;
    while !data.is_empty() {
        let written = file.write_at(data, pos)?;
        if written == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "write_at returned 0",
            ));
        }
        pos += written as u64;
        data = &data[written..];
    }
    Ok(())
}

const MIN_VALID_MEDIA_BYTES: u64 = 8 * 1024;

fn is_non_media_content_type(ct: &str) -> bool {
    let base = ct
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    matches!(
        base.as_str(),
        "text/html"
            | "text/plain"
            | "application/json"
            | "application/xhtml+xml"
            | "text/xml"
            | "application/xml"
    )
}

struct ProbedRangeTarget {
    total_bytes: u64,
    supports_range: bool,
    use_query_range: bool,
    first_byte: Option<u8>,
}

/// Probes total byte size and HTTP `Range` support.
/// - For YouTube `googlevideo.com` URLs containing `clen=` (or known filesize), uses YouTube's
///   native `&range=0-0` query parameter (identical to YouTube's own player, avoiding synthetic
///   `Range:` header 403 rejections).
/// - For all other servers, uses a 1-byte `GET Range: bytes=0-0` probe.
async fn probe_range_target(
    client: &reqwest::Client,
    url: &str,
    headers: &HeaderMap,
    known_filesize: Option<u64>,
    cancel_flag: &AtomicBool,
) -> Result<ProbedRangeTarget, HttpRangeError> {
    if cancel_flag.load(Ordering::Relaxed) {
        return Err(HttpRangeError::Cancelled);
    }

    if is_googlevideo_url(url) && !url.contains("range=") {
        if let Some(total) = extract_clen_from_url(url).or(known_filesize).filter(|&n| n > 0) {
            let probe_url = append_googlevideo_range(url, 0, 0);
            let resp = client
                .get(&probe_url)
                .headers(headers.clone())
                .timeout(Duration::from_secs(18))
                .send()
                .await
                .map_err(|e| HttpRangeError::Failed(format!("Sonde YouTube impossible : {e}")))?;
            let status = resp.status();
            if status.is_success() {
                let first_bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| HttpRangeError::Failed(e.to_string()))?;
                if first_bytes.len() == 1 {
                    return Ok(ProbedRangeTarget {
                        total_bytes: total,
                        supports_range: true,
                        use_query_range: true,
                        first_byte: first_bytes.first().copied(),
                    });
                }
            } else if status.as_u16() == 403 || status.as_u16() == 404 || status.as_u16() == 410 {
                return Err(HttpRangeError::Failed(format!(
                    "Le serveur YouTube a renvoyé HTTP {}",
                    status.as_u16()
                )));
            }
        }
    }

    let resp = client
        .get(url)
        .headers(headers.clone())
        .header(RANGE, "bytes=0-0")
        .timeout(Duration::from_secs(18))
        .send()
        .await
        .map_err(|e| HttpRangeError::Failed(format!("Sonde HTTP Range impossible : {e}")))?;

    let status = resp.status();
    let content_type = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if is_non_media_content_type(content_type) {
        return Err(HttpRangeError::Failed(format!(
            "Le serveur a renvoyé une page texte/HTML ({content_type}) au lieu d'un flux média."
        )));
    }

    if status.as_u16() == 206 {
        let total = resp
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_range_total)
            .ok_or_else(|| {
                HttpRangeError::Unsupported("En-tête Content-Range absent".to_string())
            })?;
        if total < MIN_VALID_MEDIA_BYTES {
            return Err(HttpRangeError::Failed(format!(
                "Réponse média trop courte ({total} octets) — lien expiré ou restreint."
            )));
        }
        let first_bytes = resp
            .bytes()
            .await
            .map_err(|e| HttpRangeError::Failed(e.to_string()))?;
        return Ok(ProbedRangeTarget {
            total_bytes: total,
            supports_range: true,
            use_query_range: false,
            first_byte: first_bytes.first().copied(),
        });
    }

    if status.is_success() {
        if let Some(len) = resp.content_length().filter(|&n| n > 0) {
            if len < MIN_VALID_MEDIA_BYTES {
                return Err(HttpRangeError::Failed(format!(
                    "Réponse média trop courte ({len} octets) — lien expiré ou restreint."
                )));
            }
            return Ok(ProbedRangeTarget {
                total_bytes: len,
                supports_range: false,
                use_query_range: false,
                first_byte: None,
            });
        }
        return Err(HttpRangeError::Unsupported(
            "Le serveur ne fournit pas Content-Length ni Range 206".to_string(),
        ));
    }

    Err(HttpRangeError::Failed(format!(
        "Le serveur a renvoyé HTTP {}",
        status.as_u16()
    )))
}

#[allow(clippy::too_many_arguments)]
async fn download_chunk_with_retries(
    client: &reqwest::Client,
    url: &str,
    headers: &HeaderMap,
    use_query_range: bool,
    start: u64,
    end: u64,
    file: &Arc<File>,
    cancel_flag: &AtomicBool,
    global_bytes: &Arc<AtomicU64>,
    global_total: u64,
    started_at: Instant,
    last_emit: &Arc<Mutex<Instant>>,
    on_progress: &Arc<dyn Fn(HttpRangeProgress) + Send + Sync>,
) -> Result<(), HttpRangeError> {
    let expected_len = end - start + 1;
    let backoffs = [350u64, 900, 2000, 4000];
    let mut last_err = String::new();

    for attempt in 0..=backoffs.len() {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(HttpRangeError::Cancelled);
        }

        let req = if use_query_range {
            let ranged_url = append_googlevideo_range(url, start, end);
            client.get(ranged_url).headers(headers.clone())
        } else {
            client
                .get(url)
                .headers(headers.clone())
                .header(RANGE, format!("bytes={start}-{end}"))
        };

        let resp_res = tokio::time::timeout(Duration::from_secs(20), req.send()).await;

        match resp_res {
            Ok(Ok(mut resp)) => {
                let status = resp.status();
                let status_ok = if use_query_range {
                    status.is_success()
                } else {
                    status.as_u16() == 206 || (status.is_success() && start == 0)
                };
                if status_ok {
                    let mut offset = start;
                    let mut received = 0u64;
                    let mut stream_err: Option<String> = None;

                    loop {
                        if cancel_flag.load(Ordering::Relaxed) {
                            return Err(HttpRangeError::Cancelled);
                        }
                        match tokio::time::timeout(Duration::from_secs(20), resp.chunk()).await {
                            Ok(Ok(Some(chunk))) => {
                                if chunk.is_empty() {
                                    continue;
                                }
                                let max_take = (expected_len.saturating_sub(received)) as usize;
                                if max_take == 0 {
                                    break;
                                }
                                let slice = &chunk[..chunk.len().min(max_take)];
                                if let Err(e) = write_at_offset(file, offset, slice) {
                                    return Err(HttpRangeError::Failed(format!(
                                        "Erreur d'écriture disque : {e}"
                                    )));
                                }
                                let n = slice.len() as u64;
                                offset += n;
                                received += n;
                                let bytes_now =
                                    global_bytes.fetch_add(n, Ordering::Relaxed) + n;

                                // Throttled live progress (~5 Hz)
                                let should_emit = if let Ok(mut guard) = last_emit.try_lock() {
                                    let now = Instant::now();
                                    if now.duration_since(*guard) >= Duration::from_millis(200)
                                        || bytes_now >= global_total
                                    {
                                        *guard = now;
                                        true
                                    } else {
                                        false
                                    }
                                } else {
                                    false
                                };
                                if should_emit {
                                    let elapsed = started_at.elapsed().as_secs_f64().max(0.05);
                                    let speed_bps = bytes_now as f64 / elapsed;
                                    let ratio = (bytes_now as f64 / global_total.max(1) as f64)
                                        .clamp(0.0, 1.0);
                                    let eta_secs = if ratio > 0.01 && ratio < 1.0 {
                                        Some(((elapsed * (1.0 - ratio) / ratio).ceil()) as u64)
                                    } else {
                                        Some(0)
                                    };
                                    on_progress(HttpRangeProgress {
                                        downloaded_bytes: bytes_now,
                                        total_bytes: global_total,
                                        percent: (ratio * 95.0).clamp(0.0, 95.0),
                                        speed_bps,
                                        eta_secs,
                                        stage: "downloading",
                                    });
                                }
                            }
                            Ok(Ok(None)) => break,
                            Ok(Err(e)) => {
                                stream_err = Some(e.to_string());
                                break;
                            }
                            Err(_) => {
                                stream_err = Some("délai de lecture dépassé (20s)".to_string());
                                break;
                            }
                        }
                    }

                    if stream_err.is_none() && received == expected_len {
                        return Ok(());
                    }

                    // Roll back partial progress count before retrying this chunk
                    if received > 0 {
                        global_bytes.fetch_sub(received, Ordering::Relaxed);
                    }
                    last_err = stream_err.unwrap_or_else(|| {
                        format!("chunk incomplet ({received}/{expected_len} octets)")
                    });
                } else {
                    last_err = format!("HTTP {}", status.as_u16());
                    if status.as_u16() == 404 || status.as_u16() == 410 {
                        break;
                    }
                    // Fail fast if chunk 0 itself is rejected twice; allow full retry schedule on mid-stream 403 bursts
                    if status.as_u16() == 403 && start == 0 && attempt >= 1 {
                        break;
                    }
                }
            }
            Ok(Err(e)) => {
                last_err = e.to_string();
            }
            Err(_) => {
                last_err = "délai de connexion dépassé (20s)".to_string();
            }
        }

        if attempt < backoffs.len() {
            tokio::time::sleep(Duration::from_millis(backoffs[attempt])).await;
        }
    }

    if cancel_flag.load(Ordering::Relaxed) {
        Err(HttpRangeError::Cancelled)
    } else {
        Err(HttpRangeError::Failed(format!(
            "Échec téléchargement bloc HTTP Range ({last_err})."
        )))
    }
}

#[allow(clippy::too_many_arguments)]
async fn download_stream_to_file(
    client: &reqwest::Client,
    url: &str,
    headers: HeaderMap,
    probed: &ProbedRangeTarget,
    dest_path: &Path,
    concurrency: usize,
    cancel_flag: Arc<AtomicBool>,
    global_bytes: Arc<AtomicU64>,
    global_total: u64,
    started_at: Instant,
    last_emit: Arc<Mutex<Instant>>,
    on_progress: Arc<dyn Fn(HttpRangeProgress) + Send + Sync>,
) -> Result<(), HttpRangeError> {
    let total = probed.total_bytes;
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(dest_path)
        .map_err(|e| HttpRangeError::Failed(format!("Création fichier impossible : {e}")))?;
    file.set_len(total)
        .map_err(|e| HttpRangeError::Failed(format!("Pré-allocation fichier impossible : {e}")))?;

    let file = Arc::new(file);

    // Non-Range fallback or tiny file (< 512 KiB): single streaming GET
    if !probed.supports_range || total < MIN_RANGE_SPLIT_BYTES || concurrency <= 1 {
        return download_chunk_with_retries(
            client,
            url,
            &headers,
            probed.use_query_range,
            0,
            total - 1,
            &file,
            &cancel_flag,
            &global_bytes,
            global_total,
            started_at,
            &last_emit,
            &on_progress,
        )
        .await;
    }

    // Write byte 0 already received during the 0-0 probe if present, then chunk 0..total
    if let Some(b0) = probed.first_byte {
        let _ = write_at_offset(&file, 0, &[b0]);
    }

    // Pick 2-8 MiB chunks (below YouTube's 10 MiB per-request throttle cliff, half as many
    // HTTP requests on multi-GB 4K files). Cap googlevideo.com to 8 workers to saturate
    // 50-65 MiB/s without triggering YouTube's burst 403 rate-limiter.
    let is_googlevideo = is_googlevideo_url(url);
    let max_workers = if is_googlevideo { 8 } else { 16 };
    let workers = concurrency.clamp(2, max_workers);
    let chunk_size = (total / (workers as u64 * 3)).clamp(MIN_CHUNK_BYTES, MAX_CHUNK_BYTES);
    let use_query_range = probed.use_query_range;

    let mut ranges = Vec::new();
    let mut cursor = 0u64;
    while cursor < total {
        let end = (cursor + chunk_size - 1).min(total - 1);
        ranges.push((cursor, end));
        cursor = end + 1;
    }

    let sem = Arc::new(Semaphore::new(workers));
    let failed = Arc::new(AtomicBool::new(false));
    let first_err: Arc<Mutex<Option<HttpRangeError>>> = Arc::new(Mutex::new(None));
    let mut handles = Vec::with_capacity(ranges.len());

    for (start, end) in ranges {
        if cancel_flag.load(Ordering::Relaxed) || failed.load(Ordering::Relaxed) {
            break;
        }
        let Ok(permit) = Arc::clone(&sem).acquire_owned().await else {
            break;
        };
        if cancel_flag.load(Ordering::Relaxed) || failed.load(Ordering::Relaxed) {
            drop(permit);
            break;
        }

        let client_c = client.clone();
        let url_c = url.to_string();
        let headers_c = headers.clone();
        let file_c = Arc::clone(&file);
        let cancel_c = Arc::clone(&cancel_flag);
        let failed_c = Arc::clone(&failed);
        let err_c = Arc::clone(&first_err);
        let bytes_c = Arc::clone(&global_bytes);
        let emit_c = Arc::clone(&last_emit);
        let prog_c = Arc::clone(&on_progress);

        handles.push(tokio::spawn(async move {
            let _permit = permit;
            if cancel_c.load(Ordering::Relaxed) || failed_c.load(Ordering::Relaxed) {
                return;
            }
            if let Err(e) = download_chunk_with_retries(
                &client_c,
                &url_c,
                &headers_c,
                use_query_range,
                start,
                end,
                &file_c,
                &cancel_c,
                &bytes_c,
                global_total,
                started_at,
                &emit_c,
                &prog_c,
            )
            .await
            {
                failed_c.store(true, Ordering::Relaxed);
                if let Ok(mut guard) = err_c.lock() {
                    if guard.is_none() {
                        *guard = Some(e);
                    }
                }
            }
        }));
    }

    for h in handles {
        let _ = h.await;
    }

    if let Ok(mut guard) = first_err.lock() {
        if let Some(err) = guard.take() {
            return Err(err);
        }
    }
    if cancel_flag.load(Ordering::Relaxed) {
        return Err(HttpRangeError::Cancelled);
    }

    Ok(())
}

/// High-speed native Rust multi-connection HTTP `Range` downloader (embedded `aria2c`-style
/// chunked engine) for YouTube, social platforms, and direct HTTP media URLs.
/// Downloads split video + audio tracks simultaneously, embeds cover art & metadata in a
/// single FFmpeg mux pass, and writes chunks directly to byte offsets (zero RAM bloat).
#[allow(clippy::too_many_arguments)]
pub async fn download_http_range_native<F>(
    selected: &SelectedHttpStreams,
    mode: &str,
    target_format: &str,
    quality: &str,
    concurrency: usize,
    staging_dir: &Path,
    output_stem: &str,
    ffmpeg_path: &Path,
    cover_spec: Option<HlsCoverSpec>,
    cancel_flag: Arc<AtomicBool>,
    on_progress: F,
) -> Result<HttpRangeResult, HttpRangeError>
where
    F: Fn(HttpRangeProgress) + Send + Sync + 'static,
{
    let client = http_range_client();
    let is_audio_mode = mode.eq_ignore_ascii_case("audio");
    let ext = target_format.trim().to_ascii_lowercase();

    // Probe target stream(s) AND download/normalize JPEG cover concurrently
    let cover_fut = async {
        let spec = cover_spec.as_ref()?;
        let (jpeg_bytes, _, _) = crate::thumbnail::fetch_cover_as_jpeg(
            &spec.thumb_url,
            spec.referer.as_deref(),
        )
        .await
        .ok()?;
        let path = staging_dir.join(".downplus_http_cover.jpg");
        tokio::fs::write(&path, &jpeg_bytes).await.ok()?;
        Some(path)
    };

    let on_progress: Arc<dyn Fn(HttpRangeProgress) + Send + Sync> = Arc::new(on_progress);
    let global_bytes = Arc::new(AtomicU64::new(0));
    let last_emit = Arc::new(Mutex::new(
        Instant::now()
            .checked_sub(Duration::from_millis(500))
            .unwrap_or_else(Instant::now),
    ));

    let dl_start = Instant::now();

    let (video_temp, audio_temp, video_fmt_opt, audio_fmt_opt, cover_path, total_bytes) =
        match selected {
            SelectedHttpStreams::Single(stream) => {
                let headers = build_request_headers(&stream.http_headers);
                let (probe_res, cover_path) = tokio::join!(
                    probe_range_target(
                        client,
                        &stream.url,
                        &headers,
                        stream.filesize,
                        &cancel_flag
                    ),
                    cover_fut
                );
                let probed = probe_res?;
                let temp_path = staging_dir.join(format!("native_http_single.{}", stream.ext));
                download_stream_to_file(
                    client,
                    &stream.url,
                    headers,
                    &probed,
                    &temp_path,
                    concurrency,
                    Arc::clone(&cancel_flag),
                    Arc::clone(&global_bytes),
                    probed.total_bytes,
                    dl_start,
                    Arc::clone(&last_emit),
                    Arc::clone(&on_progress),
                )
                .await?;
                if is_audio_mode {
                    (None, Some(temp_path), None, Some(stream.clone()), cover_path, probed.total_bytes)
                } else {
                    (Some(temp_path), None, Some(stream.clone()), None, cover_path, probed.total_bytes)
                }
            }
            SelectedHttpStreams::Split { video, audio } => {
                let v_headers = build_request_headers(&video.http_headers);
                let a_headers = build_request_headers(&audio.http_headers);
                let (v_probe_res, a_probe_res, cover_path) = tokio::join!(
                    probe_range_target(
                        client,
                        &video.url,
                        &v_headers,
                        video.filesize,
                        &cancel_flag
                    ),
                    probe_range_target(
                        client,
                        &audio.url,
                        &a_headers,
                        audio.filesize,
                        &cancel_flag
                    ),
                    cover_fut
                );
                let v_probed = v_probe_res?;
                let a_probed = a_probe_res?;
                let combined_total = v_probed.total_bytes + a_probed.total_bytes;

                let v_path = staging_dir.join(format!("native_http_video.{}", video.ext));
                let a_path = staging_dir.join(format!("native_http_audio.{}", audio.ext));

                let is_gv = video.url.to_ascii_lowercase().contains("googlevideo.com");
                let effective_conc = if is_gv {
                    concurrency.clamp(2, 8)
                } else {
                    concurrency.clamp(2, 16)
                };
                let v_workers = ((effective_conc * 3) / 4).max(2);
                let a_workers = (effective_conc.saturating_sub(v_workers)).max(2);

                let (r_v, r_a) = tokio::join!(
                    download_stream_to_file(
                        client,
                        &video.url,
                        v_headers,
                        &v_probed,
                        &v_path,
                        v_workers,
                        Arc::clone(&cancel_flag),
                        Arc::clone(&global_bytes),
                        combined_total,
                        dl_start,
                        Arc::clone(&last_emit),
                        Arc::clone(&on_progress),
                    ),
                    download_stream_to_file(
                        client,
                        &audio.url,
                        a_headers,
                        &a_probed,
                        &a_path,
                        a_workers,
                        Arc::clone(&cancel_flag),
                        Arc::clone(&global_bytes),
                        combined_total,
                        dl_start,
                        Arc::clone(&last_emit),
                        Arc::clone(&on_progress),
                    )
                );
                r_v?;
                r_a?;

                (
                    Some(v_path),
                    Some(a_path),
                    Some(video.clone()),
                    Some(audio.clone()),
                    cover_path,
                    combined_total,
                )
            }
        };

    let download_elapsed = dl_start.elapsed();
    let downloaded_bytes = global_bytes.load(Ordering::Relaxed).max(total_bytes);

    if cancel_flag.load(Ordering::Relaxed) {
        if let Some(ref p) = video_temp {
            let _ = std::fs::remove_file(p);
        }
        if let Some(ref p) = audio_temp {
            let _ = std::fs::remove_file(p);
        }
        if let Some(ref cp) = cover_path {
            let _ = std::fs::remove_file(cp);
        }
        return Err(HttpRangeError::Cancelled);
    }

    // Single-pass FFmpeg mux + cover art embedding with live progress (`95.2% -> 99.5%`)
    let avg_dl_speed = downloaded_bytes as f64 / download_elapsed.as_secs_f64().max(0.05);
    on_progress(HttpRangeProgress {
        downloaded_bytes,
        total_bytes: downloaded_bytes,
        percent: 95.2,
        speed_bps: avg_dl_speed,
        eta_secs: Some(0),
        stage: "remuxing",
    });

    let remux_start = Instant::now();
    let out_path = staging_dir.join(format!("{output_stem}.{ext}"));

    let can_embed_mp4 = !is_audio_mode && matches!(ext.as_str(), "mp4" | "m4v" | "mov");
    let can_embed_mkv = !is_audio_mode && ext == "mkv";
    let can_embed_audio = is_audio_mode && matches!(ext.as_str(), "mp3" | "m4a" | "flac");
    let cover_attached =
        cover_path.is_some() && (can_embed_mp4 || can_embed_mkv || can_embed_audio);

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
    let mut input_idx = 0usize;
    if let Some(ref vp) = video_temp {
        cmd.arg("-i").arg(vp);
        input_idx += 1;
    }
    if let Some(ref ap) = audio_temp {
        cmd.arg("-i").arg(ap);
        input_idx += 1;
    }
    let cover_idx = if cover_attached && (can_embed_mp4 || can_embed_audio) {
        if let Some(ref cp) = cover_path {
            cmd.arg("-i").arg(cp);
            let i = input_idx;
            input_idx += 1;
            Some(i)
        } else {
            None
        }
    } else {
        None
    };
    let _ = input_idx;

    if is_audio_mode {
        if let Some(ci) = cover_idx {
            cmd.args(["-map", "0:a:0", "-map", &format!("{ci}:v:0")]);
        } else {
            cmd.arg("-vn");
        }
        let bitrate_digits: String = quality.chars().filter(|c| c.is_ascii_digit()).collect();
        let kbps = if !bitrate_digits.is_empty() {
            format!("{bitrate_digits}k")
        } else {
            "320k".to_string()
        };
        let src_acodec = audio_fmt_opt
            .as_ref()
            .map(|f| f.acodec.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "mp3" => {
                cmd.args(["-c:a", "libmp3lame", "-b:a", &kbps]);
                if cover_idx.is_some() {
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
                if src_acodec.starts_with("mp4a") || src_acodec.contains("aac") {
                    cmd.args(["-c:a", "copy"]);
                } else {
                    cmd.args(["-c:a", "aac", "-b:a", &kbps]);
                }
                if cover_idx.is_some() {
                    cmd.args(["-c:v", "mjpeg", "-disposition:v:0", "attached_pic"]);
                }
            }
            "opus" => {
                if src_acodec.contains("opus") {
                    cmd.args(["-c:a", "copy"]);
                } else {
                    cmd.args(["-c:a", "libopus", "-b:a", &kbps]);
                }
            }
            "flac" => {
                cmd.args(["-c:a", "flac"]);
                if cover_idx.is_some() {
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
        if let Some(ci) = cover_idx {
            cmd.args(["-map", &format!("{ci}:v:0")]);
        }

        let is_mp4_family = matches!(ext.as_str(), "mp4" | "mov" | "m4v");
        let is_webm = ext == "webm";
        let v_is_webm_codec = video_fmt_opt.as_ref().is_some_and(|v| {
            let vc = v.vcodec.to_ascii_lowercase();
            vc.starts_with("vp09") || vc.starts_with("vp9") || vc.starts_with("av01")
        });
        let a_is_opus = audio_fmt_opt
            .as_ref()
            .or(video_fmt_opt.as_ref())
            .is_some_and(|a| a.acodec.to_ascii_lowercase().contains("opus"));

        if is_webm {
            if v_is_webm_codec {
                cmd.args(["-c:v", "copy"]);
            } else {
                cmd.args(["-c:v", "libvpx-vp9", "-crf", "30", "-b:v", "0"]);
            }
            if a_is_opus {
                cmd.args(["-c:a", "copy"]);
            } else {
                cmd.args(["-c:a", "libopus", "-b:a", "192k"]);
            }
        } else if is_mp4_family {
            cmd.args(["-c:v:0", "copy"]);
            if a_is_opus {
                // Convert Opus audio to AAC for universal MP4/QuickTime/Windows Media Player compatibility
                cmd.args(["-c:a", "aac", "-b:a", "256k"]);
            } else {
                cmd.args(["-c:a", "copy"]);
            }
            if cover_idx.is_some() {
                cmd.args(["-c:v:1", "mjpeg", "-disposition:v:1", "attached_pic"]);
            }
        } else {
            // MKV
            cmd.args(["-c", "copy"]);
            if cover_attached && can_embed_mkv {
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

    let remux_res = crate::hls::run_ffmpeg_with_live_progress(
        cmd,
        0.0,
        downloaded_bytes,
        &cancel_flag,
        |ratio| {
            let pct = (95.2 + ratio.clamp(0.0, 1.0) * 4.3).clamp(95.2, 99.5);
            on_progress(HttpRangeProgress {
                downloaded_bytes,
                total_bytes: downloaded_bytes,
                percent: pct,
                speed_bps: avg_dl_speed,
                eta_secs: Some(0),
                stage: "remuxing",
            });
        },
    )
    .await;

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
            return Err(HttpRangeError::Cancelled);
        }
        Err((false, stderr)) => {
            let _ = std::fs::remove_file(&out_path);
            return Err(HttpRangeError::Failed(if stderr.is_empty() {
                "Échec du remuxage FFmpeg HTTP Range.".to_string()
            } else {
                format!("Échec du remuxage FFmpeg : {stderr}")
            }));
        }
        Ok(()) => {
            return Err(HttpRangeError::Failed(
                "Échec du remuxage FFmpeg HTTP Range.".to_string(),
            ));
        }
    }

    let remux_elapsed = remux_start.elapsed();

    Ok(HttpRangeResult {
        output_path: out_path,
        downloaded_bytes,
        download_elapsed,
        remux_elapsed,
        cover_embedded: cover_attached,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extracts_and_selects_youtube_split_video_and_audio_formats() {
        let sample = json!({
            "http_headers": { "User-Agent": "TestUA/1.0" },
            "formats": [
                {
                    "url": "https://rr1.googlevideo.com/videoplayback?id=1",
                    "protocol": "https",
                    "ext": "mp4",
                    "vcodec": "avc1.640028",
                    "acodec": "none",
                    "width": 1920,
                    "height": 1080,
                    "fps": 60,
                    "tbr": 4200.0
                },
                {
                    "url": "https://rr1.googlevideo.com/videoplayback?id=2",
                    "protocol": "https",
                    "ext": "webm",
                    "vcodec": "vp09.00.41",
                    "acodec": "none",
                    "width": 1920,
                    "height": 1080,
                    "fps": 60,
                    "tbr": 3800.0
                },
                {
                    "url": "https://rr1.googlevideo.com/videoplayback?id=3",
                    "protocol": "https",
                    "ext": "m4a",
                    "vcodec": "none",
                    "acodec": "mp4a.40.2",
                    "abr": 128.0
                },
                {
                    "url": "https://rr1.googlevideo.com/videoplayback?id=4",
                    "protocol": "https",
                    "ext": "webm",
                    "vcodec": "none",
                    "acodec": "opus",
                    "abr": 160.0
                },
                {
                    "url": "https://manifest.googlevideo.com/api/manifest/hls_playlist/x.m3u8",
                    "protocol": "m3u8_native",
                    "ext": "mp4",
                    "vcodec": "avc1",
                    "acodec": "mp4a"
                }
            ]
        });

        let fmts = extract_direct_http_formats(&sample);
        assert_eq!(fmts.len(), 4);

        let sel_mp4 = select_http_streams(&fmts, "video", "Max", "Max", "MP4").unwrap();
        match sel_mp4 {
            SelectedHttpStreams::Split { video, audio } => {
                assert!(video.vcodec.starts_with("avc1"));
                assert_eq!(audio.ext, "m4a");
            }
            _ => panic!("expected split streams for 1080p YouTube MP4"),
        }

        let sel_opus = select_http_streams(&fmts, "audio", "320 kbps", "Audio", "OPUS").unwrap();
        match sel_opus {
            SelectedHttpStreams::Single(audio) => {
                assert!(audio.acodec.contains("opus"));
            }
            _ => panic!("expected single audio stream"),
        }
    }

    #[test]
    fn parses_content_range_header_total_bytes() {
        assert_eq!(parse_content_range_total("bytes 0-0/123456789"), Some(123456789));
        assert_eq!(parse_content_range_total("bytes 0-1023/*"), None);
        assert_eq!(
            extract_clen_from_url("https://rr1.googlevideo.com/videoplayback?expire=1&clen=2375880209&gir=yes"),
            Some(2375880209)
        );
        assert_eq!(
            append_googlevideo_range("https://rr1.googlevideo.com/videoplayback?clen=100", 0, 99),
            "https://rr1.googlevideo.com/videoplayback?clen=100&range=0-99"
        );
    }

    #[test]
    fn prefers_native_mp4_av01_over_webm_vp9_for_4k_mp4_target() {
        let sample = json!({
            "formats": [
                {
                    "url": "https://rr1.googlevideo.com/videoplayback?itag=315",
                    "protocol": "https",
                    "ext": "webm",
                    "vcodec": "vp9",
                    "acodec": "none",
                    "width": 3840,
                    "height": 2160,
                    "fps": 60,
                    "tbr": 25427.0
                },
                {
                    "url": "https://rr1.googlevideo.com/videoplayback?itag=401",
                    "protocol": "https",
                    "ext": "mp4",
                    "vcodec": "av01.0.13M.08",
                    "acodec": "none",
                    "width": 3840,
                    "height": 2160,
                    "fps": 60,
                    "tbr": 12001.0
                },
                {
                    "url": "https://rr1.googlevideo.com/videoplayback?itag=140",
                    "protocol": "https",
                    "ext": "m4a",
                    "vcodec": "none",
                    "acodec": "mp4a.40.2",
                    "abr": 129.0,
                    "format_note": "French (FR) original (default)"
                }
            ]
        });

        let fmts = extract_direct_http_formats(&sample);
        let sel = select_http_streams(&fmts, "video", "Max", "Max", "MP4").unwrap();
        match sel {
            SelectedHttpStreams::Split { video, audio } => {
                assert!(video.vcodec.starts_with("av01"));
                assert_eq!(video.ext, "mp4");
                assert_eq!(audio.ext, "m4a");
            }
            _ => panic!("expected split 4K AV1 MP4 + M4A"),
        }
    }

    #[test]
    fn rejects_html_and_text_error_content_types() {
        assert!(is_non_media_content_type("text/html; charset=UTF-8"));
        assert!(is_non_media_content_type("text/plain"));
        assert!(is_non_media_content_type("application/json"));
        assert!(!is_non_media_content_type("video/mp4"));
        assert!(!is_non_media_content_type("application/octet-stream"));
        assert!(!is_non_media_content_type(""));
    }
}
