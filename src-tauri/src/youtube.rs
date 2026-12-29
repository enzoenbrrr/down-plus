use reqwest::header::{HeaderMap, HeaderValue, CONTENT_TYPE, ORIGIN, USER_AGENT};
use serde_json::{json, Value};
use std::sync::OnceLock;
use std::time::Duration;

const INNERTUBE_PLAYER_URL: &str = "https://www.youtube.com/youtubei/v1/player?prettyPrint=false";

const IOS_CLIENT_NAME: &str = "IOS";
const IOS_CLIENT_ID: &str = "5";
const IOS_CLIENT_VERSION: &str = "20.10.4";
const IOS_USER_AGENT: &str =
    "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)";

const WEB_CLIENT_NAME: &str = "WEB";
const WEB_CLIENT_VERSION: &str = "2.20250501.00.00";
const WEB_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

static YOUTUBE_API_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

fn youtube_api_client() -> &'static reqwest::Client {
    YOUTUBE_API_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Duration::from_secs(60))
            .tcp_nodelay(true)
            .connect_timeout(Duration::from_secs(8))
            .build()
            .expect("failed to build YouTube InnerTube client")
    })
}

fn is_valid_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Extracts an 11-character YouTube video ID from standard watch, shorts, embed, or youtu.be URLs.
/// Returns `None` for non-YouTube URLs, pure playlists (`/playlist?list=...`), channels, or live tabs.
pub fn extract_youtube_video_id(raw_url: &str) -> Option<String> {
    let trimmed = raw_url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))?;

    let (host_raw, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => return None,
    };
    let host = host_raw
        .split('@')
        .next_back()?
        .split(':')
        .next()?
        .to_ascii_lowercase();

    let (path, query) = match path_and_query.split_once('?') {
        Some((p, q)) => (p, Some(q.split('#').next().unwrap_or(q))),
        None => (path_and_query.split('#').next().unwrap_or(path_and_query), None),
    };

    if host == "youtu.be" || host == "www.youtu.be" {
        let seg = path.trim_start_matches('/').split('/').next()?;
        return is_valid_video_id(seg).then(|| seg.to_string());
    }

    let is_yt_host = matches!(
        host.as_str(),
        "youtube.com"
            | "www.youtube.com"
            | "m.youtube.com"
            | "music.youtube.com"
            | "youtube-nocookie.com"
            | "www.youtube-nocookie.com"
    );
    if !is_yt_host {
        return None;
    }

    if path == "/watch" || path == "/watch/" {
        let q = query?;
        for pair in q.split('&') {
            if let Some(val) = pair.strip_prefix("v=") {
                if is_valid_video_id(val) {
                    return Some(val.to_string());
                }
            }
        }
        return None;
    }

    for prefix in ["/shorts/", "/embed/", "/v/"] {
        if let Some(after) = path.strip_prefix(prefix) {
            let seg = after.split('/').next()?;
            if is_valid_video_id(seg) {
                return Some(seg.to_string());
            }
        }
    }

    None
}

/// Parses an InnerTube `mimeType` string (e.g. `video/mp4; codecs="av01.0.13M.08"` or
/// `audio/webm; codecs="opus"`) into `(ext, vcodec, acodec)`.
fn parse_mime_type(mime: &str) -> (String, String, String) {
    let lower = mime.to_ascii_lowercase();
    let media_part = lower.split(';').next().unwrap_or("").trim();
    let is_audio_only = media_part.starts_with("audio/");
    let is_video = media_part.starts_with("video/");

    let ext = if media_part.contains("webm") {
        "webm"
    } else if is_audio_only && media_part.contains("mp4") {
        "m4a"
    } else if media_part.contains("mp4") {
        "mp4"
    } else if media_part.contains("3gpp") {
        "3gp"
    } else if is_audio_only {
        "m4a"
    } else {
        "mp4"
    }
    .to_string();

    let codecs_raw = mime
        .split(';')
        .find_map(|part| {
            let p = part.trim();
            let p_lower = p.to_ascii_lowercase();
            if p_lower.starts_with("codecs=") {
                Some(p[7..].trim().trim_matches('"').trim_matches('\''))
            } else {
                None
            }
        })
        .unwrap_or("");

    let codecs: Vec<&str> = codecs_raw
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();

    if is_audio_only {
        let ac = codecs.first().copied().unwrap_or("mp4a.40.2").to_string();
        (ext, "none".to_string(), ac)
    } else if is_video {
        let vc = codecs.first().copied().unwrap_or("avc1").to_string();
        let ac = codecs.get(1).copied().unwrap_or("none").to_string();
        (ext, vc, ac)
    } else {
        (ext, "none".to_string(), "none".to_string())
    }
}

fn parse_u64_field(v: Option<&Value>) -> Option<u64> {
    let val = v?;
    val.as_u64()
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
}

fn parse_f64_field(v: Option<&Value>) -> Option<f64> {
    let val = v?;
    val.as_f64()
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
}

fn compute_audio_language_pref(fmt: &Value) -> (i64, Option<String>) {
    let is_drc = fmt
        .get("isDrc")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
        || fmt
            .get("xtags")
            .and_then(|v| v.as_str())
            .is_some_and(|x| x.contains("drc=1"));

    let Some(track) = fmt.get("audioTrack").and_then(|v| v.as_object()) else {
        return (if is_drc { -1 } else { 0 }, None);
    };

    let display = track
        .get("displayName")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let is_default = track
        .get("audioIsDefault")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let is_original = display.to_ascii_lowercase().contains("original");

    let mut score = if is_original && is_default {
        20
    } else if is_original {
        15
    } else if is_default {
        5
    } else {
        -5
    };
    if is_drc {
        score -= 1;
    }

    let note = if display.is_empty() {
        None
    } else {
        Some(display.to_string())
    };
    (score, note)
}

/// Converts a raw InnerTube `IOS` player JSON (plus optional `WEB` microformat JSON and
/// verified HD thumbnail URL) into the exact normalized `serde_json::Value` schema expected
/// by DOWN+'s metadata extractor and native HTTP `Range` engine.
pub fn normalize_innertube_response(
    video_id: &str,
    ios_json: &Value,
    web_json: Option<&Value>,
    preferred_thumb: Option<(String, u64, u64)>,
) -> Result<Value, String> {
    let status = ios_json
        .pointer("/playabilityStatus/status")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !status.eq_ignore_ascii_case("OK") {
        let reason = ios_json
            .pointer("/playabilityStatus/reason")
            .and_then(|v| v.as_str())
            .unwrap_or("statut non jouable");
        return Err(format!("InnerTube status={status} ({reason})"));
    }

    let details = ios_json
        .get("videoDetails")
        .ok_or_else(|| "videoDetails absent dans la réponse InnerTube".to_string())?;

    if details.get("isLive").and_then(|v| v.as_bool()) == Some(true)
        || details.get("isLiveNow").and_then(|v| v.as_bool()) == Some(true)
    {
        return Err("Flux en direct — bascule vers yt-dlp".to_string());
    }

    let duration_secs = parse_f64_field(details.get("lengthSeconds")).filter(|&d| d > 0.0);
    if details.get("isLiveContent").and_then(|v| v.as_bool()) == Some(true)
        && duration_secs.is_none()
    {
        return Err("Diffusion en direct sans durée — bascule vers yt-dlp".to_string());
    }

    let streaming = ios_json
        .get("streamingData")
        .ok_or_else(|| "streamingData absent dans la réponse InnerTube".to_string())?;

    let mut normalized_formats = Vec::new();
    let ios_headers = json!({
        "User-Agent": IOS_USER_AGENT,
        "Accept": "*/*",
        "Accept-Language": "fr-FR,fr;q=0.9,en-US;q=0.8,en;q=0.7"
    });

    for list_key in ["adaptiveFormats", "formats"] {
        let Some(arr) = streaming.get(list_key).and_then(|v| v.as_array()) else {
            continue;
        };
        for f in arr {
            // Only keep direct unencrypted HTTPS URLs (skip signatureCipher / DRM)
            let Some(url) = f.get("url").and_then(|v| v.as_str()) else {
                continue;
            };
            if url.is_empty() || !url.starts_with("http") {
                continue;
            }
            if f.get("drmFamilies").is_some() {
                continue;
            }

            let mime = f.get("mimeType").and_then(|v| v.as_str()).unwrap_or("");
            let (ext, vcodec, acodec) = parse_mime_type(mime);
            if vcodec == "none" && acodec == "none" {
                continue;
            }

            let width = parse_u64_field(f.get("width"));
            let height = parse_u64_field(f.get("height"));
            let fps = parse_f64_field(f.get("fps"));
            let bitrate_bps =
                parse_f64_field(f.get("averageBitrate")).or_else(|| parse_f64_field(f.get("bitrate")));
            let kbps = bitrate_bps.map(|b| b / 1000.0);
            let filesize = parse_u64_field(f.get("contentLength"));
            let itag = parse_u64_field(f.get("itag"))
                .map(|n| n.to_string())
                .unwrap_or_default();
            let (lang_pref, format_note) = if vcodec == "none" {
                compute_audio_language_pref(f)
            } else {
                (0, f.get("qualityLabel").and_then(|v| v.as_str()).map(String::from))
            };

            let mut obj = serde_json::Map::new();
            obj.insert("format_id".into(), Value::String(itag));
            obj.insert("url".into(), Value::String(url.to_string()));
            obj.insert("protocol".into(), Value::String("https".to_string()));
            obj.insert("ext".into(), Value::String(ext));
            obj.insert("vcodec".into(), Value::String(vcodec.clone()));
            obj.insert("acodec".into(), Value::String(acodec.clone()));
            obj.insert("language_preference".into(), json!(lang_pref));
            obj.insert("http_headers".into(), ios_headers.clone());
            if let Some(note) = format_note {
                obj.insert("format_note".into(), Value::String(note));
            }
            if let Some(w) = width {
                obj.insert("width".into(), json!(w));
            }
            if let Some(h) = height {
                obj.insert("height".into(), json!(h));
            }
            if let Some(fr) = fps {
                obj.insert("fps".into(), json!(fr));
            }
            if let Some(k) = kbps {
                obj.insert("tbr".into(), json!(k));
                if vcodec == "none" {
                    obj.insert("abr".into(), json!(k));
                }
            }
            if let Some(sz) = filesize {
                obj.insert("filesize".into(), json!(sz));
            }
            normalized_formats.push(Value::Object(obj));
        }
    }

    let has_video = normalized_formats
        .iter()
        .any(|f| f.get("vcodec").and_then(|v| v.as_str()) != Some("none"));
    let has_audio = normalized_formats
        .iter()
        .any(|f| f.get("acodec").and_then(|v| v.as_str()) != Some("none"));
    if !has_video || !has_audio {
        return Err("InnerTube n'a pas renvoyé à la fois la vidéo et l'audio directs".to_string());
    }

    // Build thumbnails list (prefer verified 1280x720 maxresdefault.jpg when available)
    let mut thumbs = Vec::new();
    if let Some(arr) = details
        .pointer("/thumbnail/thumbnails")
        .and_then(|v| v.as_array())
    {
        for t in arr {
            if let Some(u) = t.get("url").and_then(|v| v.as_str()) {
                thumbs.push(json!({
                    "url": u,
                    "width": parse_u64_field(t.get("width")).unwrap_or(0),
                    "height": parse_u64_field(t.get("height")).unwrap_or(0),
                }));
            }
        }
    }
    let primary_thumb = if let Some((url, w, h)) = preferred_thumb {
        thumbs.push(json!({ "url": url, "width": w, "height": h }));
        url
    } else {
        thumbs
            .last()
            .and_then(|t| t.get("url").and_then(|v| v.as_str()))
            .map(String::from)
            .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg"))
    };

    let micro = web_json.and_then(|w| w.pointer("/microformat/playerMicroformatRenderer"));
    let upload_date = micro
        .and_then(|m| {
            m.get("publishDate")
                .or_else(|| m.get("uploadDate"))
                .and_then(|v| v.as_str())
        })
        .map(|s| s.chars().filter(|c| c.is_ascii_digit()).take(8).collect::<String>())
        .filter(|s| s.len() >= 4);
    let category = micro
        .and_then(|m| m.get("category").and_then(|v| v.as_str()))
        .map(String::from);
    let like_count = micro.and_then(|m| parse_u64_field(m.get("likeCount")));

    let title = details
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let uploader = details
        .get("author")
        .and_then(|v| v.as_str())
        .map(String::from);
    let view_count = parse_u64_field(details.get("viewCount"));

    let mut root = serde_json::Map::new();
    root.insert("id".into(), Value::String(video_id.to_string()));
    root.insert("title".into(), Value::String(title));
    root.insert("thumbnail".into(), Value::String(primary_thumb));
    root.insert("thumbnails".into(), Value::Array(thumbs));
    root.insert("extractor".into(), Value::String("YouTube".to_string()));
    root.insert("extractor_key".into(), Value::String("YouTube".to_string()));
    root.insert("formats".into(), Value::Array(normalized_formats));
    if let Some(u) = uploader {
        root.insert("uploader".into(), Value::String(u));
    }
    if let Some(vc) = view_count {
        root.insert("view_count".into(), json!(vc));
    }
    if let Some(lc) = like_count {
        root.insert("like_count".into(), json!(lc));
    }
    if let Some(dur) = duration_secs {
        root.insert("duration".into(), json!(dur));
    }
    if let Some(ud) = upload_date {
        root.insert("upload_date".into(), Value::String(ud));
    }
    if let Some(cat) = category {
        root.insert("categories".into(), json!([cat]));
    }

    Ok(Value::Object(root))
}

async fn fetch_ios_player(client: &reqwest::Client, video_id: &str) -> Result<Value, String> {
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static(IOS_USER_AGENT));
    headers.insert(ORIGIN, HeaderValue::from_static("https://www.youtube.com"));
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert("X-YouTube-Client-Name", HeaderValue::from_static(IOS_CLIENT_ID));
    headers.insert(
        "X-YouTube-Client-Version",
        HeaderValue::from_static(IOS_CLIENT_VERSION),
    );

    let payload = json!({
        "videoId": video_id,
        "context": {
            "client": {
                "clientName": IOS_CLIENT_NAME,
                "clientVersion": IOS_CLIENT_VERSION,
                "deviceMake": "Apple",
                "deviceModel": "iPhone16,2",
                "osName": "iPhone",
                "osVersion": "18.3.2.22D82",
                "hl": "fr",
                "gl": "FR"
            }
        },
        "contentCheckOk": true,
        "racyCheckOk": true
    });

    let resp = client
        .post(INNERTUBE_PLAYER_URL)
        .headers(headers)
        .json(&payload)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .map_err(|e| format!("Requête InnerTube IOS impossible : {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("InnerTube IOS HTTP {}", resp.status().as_u16()));
    }

    resp.json::<Value>()
        .await
        .map_err(|e| format!("JSON InnerTube IOS invalide : {e}"))
}

async fn fetch_web_microformat(client: &reqwest::Client, video_id: &str) -> Option<Value> {
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static(WEB_USER_AGENT));
    headers.insert(ORIGIN, HeaderValue::from_static("https://www.youtube.com"));
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));

    let payload = json!({
        "videoId": video_id,
        "context": {
            "client": {
                "clientName": WEB_CLIENT_NAME,
                "clientVersion": WEB_CLIENT_VERSION,
                "hl": "fr",
                "gl": "FR"
            }
        }
    });

    // Hard 1.2s cap so WEB microformat (publishDate/category/likes) NEVER slows down fast IOS probe
    let resp = client
        .post(INNERTUBE_PLAYER_URL)
        .headers(headers)
        .json(&payload)
        .timeout(Duration::from_millis(1200))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<Value>().await.ok()
}

async fn probe_hd_thumbnail(client: &reqwest::Client, video_id: &str) -> Option<(String, u64, u64)> {
    let maxres = format!("https://i.ytimg.com/vi/{video_id}/maxresdefault.jpg");
    if let Ok(resp) = client
        .head(&maxres)
        .timeout(Duration::from_millis(900))
        .send()
        .await
    {
        if resp.status().is_success() {
            return Some((maxres, 1280, 720));
        }
    }
    None
}

/// Fast native Rust YouTube metadata & direct-stream extractor via InnerTube API (~150-600ms
/// instead of ~9s with yt-dlp + Python + Deno). Returns a `yt-dlp`-compatible JSON `Value`
/// ready for DOWN+'s standard option/size extractor and HTTP `Range` stream cache.
pub async fn probe_youtube_innertube_json(url: &str) -> Result<Value, String> {
    let video_id = extract_youtube_video_id(url)
        .ok_or_else(|| "URL non reconnue comme vidéo YouTube simple".to_string())?;

    let client = youtube_api_client();
    let (ios_res, web_opt, thumb_opt) = tokio::join!(
        fetch_ios_player(client, &video_id),
        fetch_web_microformat(client, &video_id),
        probe_hd_thumbnail(client, &video_id)
    );

    let ios_json = ios_res?;
    normalize_innertube_response(&video_id, &ios_json, web_opt.as_ref(), thumb_opt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_youtube_video_ids_and_rejects_playlists() {
        assert_eq!(
            extract_youtube_video_id("https://youtu.be/uIl-nE1fO7c?si=RpgW8L6nDceEzfTW").as_deref(),
            Some("uIl-nE1fO7c")
        );
        assert_eq!(
            extract_youtube_video_id("https://www.youtube.com/watch?v=aqz-KE-bpKQ&t=12s").as_deref(),
            Some("aqz-KE-bpKQ")
        );
        assert_eq!(
            extract_youtube_video_id("https://m.youtube.com/shorts/dQw4w9WgXcQ?feature=share").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(
            extract_youtube_video_id("https://music.youtube.com/watch?v=3J275EjuCUk").as_deref(),
            Some("3J275EjuCUk")
        );
        assert_eq!(
            extract_youtube_video_id("https://www.youtube.com/playlist?list=PL123456"),
            None
        );
        assert_eq!(
            extract_youtube_video_id("https://vimeo.com/123456789"),
            None
        );
    }

    #[test]
    fn normalizes_innertube_ios_and_web_payload_into_direct_http_formats() {
        let ios = json!({
            "playabilityStatus": { "status": "OK" },
            "videoDetails": {
                "videoId": "uIl-nE1fO7c",
                "title": "Test 4K Video",
                "author": "Test Creator",
                "lengthSeconds": "1584",
                "viewCount": "1445490",
                "isLiveContent": false,
                "thumbnail": {
                    "thumbnails": [
                        { "url": "https://i.ytimg.com/vi/uIl-nE1fO7c/hqdefault.jpg", "width": 480, "height": 360 }
                    ]
                }
            },
            "streamingData": {
                "adaptiveFormats": [
                    {
                        "itag": 401,
                        "url": "https://rr1.googlevideo.com/videoplayback?itag=401&clen=2375880209",
                        "mimeType": "video/mp4; codecs=\"av01.0.13M.08\"",
                        "width": 3840,
                        "height": 2160,
                        "fps": 60,
                        "averageBitrate": 12001000,
                        "contentLength": "2375880209",
                        "qualityLabel": "2160p60"
                    },
                    {
                        "itag": 140,
                        "url": "https://rr1.googlevideo.com/videoplayback?itag=140&lang=en",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "averageBitrate": 129000,
                        "contentLength": "25633830",
                        "audioTrack": { "displayName": "Anglais (US)", "audioIsDefault": false }
                    },
                    {
                        "itag": 140,
                        "url": "https://rr1.googlevideo.com/videoplayback?itag=140&lang=fr",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "averageBitrate": 129000,
                        "contentLength": "25632593",
                        "audioTrack": { "displayName": "Français (FR) original", "audioIsDefault": true }
                    }
                ]
            }
        });
        let web = json!({
            "microformat": {
                "playerMicroformatRenderer": {
                    "publishDate": "2026-12-27T03:00:29-08:00",
                    "category": "Gaming",
                    "likeCount": "31288"
                }
            }
        });

        let normalized = normalize_innertube_response(
            "uIl-nE1fO7c",
            &ios,
            Some(&web),
            Some(("https://i.ytimg.com/vi/uIl-nE1fO7c/maxresdefault.jpg".into(), 1280, 720)),
        )
        .unwrap();

        assert_eq!(normalized["title"], "Test 4K Video");
        assert_eq!(normalized["uploader"], "Test Creator");
        assert_eq!(normalized["upload_date"], "20261227");
        assert_eq!(normalized["like_count"], 31288);
        assert_eq!(
            normalized["thumbnail"],
            "https://i.ytimg.com/vi/uIl-nE1fO7c/maxresdefault.jpg"
        );

        let direct = crate::http_range::extract_direct_http_formats(&normalized);
        assert_eq!(direct.len(), 3);
        let sel = crate::http_range::select_http_streams(&direct, "video", "Max", "Max", "MP4")
            .unwrap();
        match sel {
            crate::http_range::SelectedHttpStreams::Split { video, audio } => {
                assert!(video.vcodec.starts_with("av01"));
                assert_eq!(video.height, Some(2160));
                assert!(audio.url.contains("lang=fr"));
                assert_eq!(
                    video.http_headers.get("User-Agent").map(String::as_str),
                    Some(IOS_USER_AGENT)
                );
            }
            _ => panic!("expected split 4K AV1 + original FR M4A"),
        }
    }
}
