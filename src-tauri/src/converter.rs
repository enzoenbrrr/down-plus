use crate::colors::extract_card_colors_from_bytes;
use crate::models::{AppSettings, CardColors, ConversionRequest, LocalMediaInfo};
use crate::thumbnail::{base64_encode, resolve_ffprobe_path};
use crate::tools::{hidden_tokio_command, resolve_binary};
use futures_util::stream::{self, StreamExt};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

const VIDEO_INPUT_EXTS: &[&str] = &[
    "mp4", "mkv", "mov", "webm", "avi", "flv", "wmv", "m4v", "mpg", "mpeg", "ts", "m2ts", "mts",
    "ogv", "3gp", "3g2", "vob", "f4v",
];

const AUDIO_INPUT_EXTS: &[&str] = &[
    "mp3", "m4a", "wav", "flac", "opus", "ogg", "oga", "aac", "wma", "aiff", "aif", "alac", "ac3",
    "mka", "amr", "weba",
];

const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const THUMB_EXTRACT_TIMEOUT: Duration = Duration::from_secs(6);

pub fn is_supported_media_extension(ext: &str) -> bool {
    let lower = ext.trim().trim_start_matches('.').to_lowercase();
    VIDEO_INPUT_EXTS.contains(&lower.as_str()) || AUDIO_INPUT_EXTS.contains(&lower.as_str())
}

pub fn is_audio_only_extension(ext: &str) -> bool {
    let lower = ext.trim().trim_start_matches('.').to_lowercase();
    AUDIO_INPUT_EXTS.contains(&lower.as_str())
}

#[derive(Debug, Clone)]
pub struct ConversionPlan {
    pub args: Vec<String>,
    pub is_fast_remux: bool,
    pub stage_label: String,
}

/// Probes multiple local media files concurrently (up to 4 in parallel).
pub async fn probe_local_media_batch(
    paths: Vec<String>,
    settings: &AppSettings,
) -> Result<Vec<LocalMediaInfo>, String> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }

    let settings_owned = settings.clone();
    let results: Vec<Result<LocalMediaInfo, String>> = stream::iter(paths)
        .map(|p| {
            let s = settings_owned.clone();
            async move { probe_local_media_file(&p, &s).await }
        })
        .buffer_unordered(4)
        .collect()
        .await;

    let mut probed = Vec::new();
    let mut first_err: Option<String> = None;

    for res in results {
        match res {
            Ok(info) => probed.push(info),
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
    }

    if probed.is_empty() {
        return Err(first_err.unwrap_or_else(|| {
            "Aucun fichier média pris en charge n'a été détecté.".to_string()
        }));
    }

    Ok(probed)
}

pub async fn probe_local_media_file(
    raw_path: &str,
    settings: &AppSettings,
) -> Result<LocalMediaInfo, String> {
    let trimmed = raw_path.trim().trim_matches('"');
    let path = PathBuf::from(trimmed);
    if !path.is_file() {
        return Err("Le fichier sélectionné est introuvable ou est un dossier.".to_string());
    }

    let ext_lower = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    if !is_supported_media_extension(&ext_lower) {
        let shown = if ext_lower.is_empty() {
            "inconnu".to_string()
        } else {
            format!(".{ext_lower}")
        };
        return Err(format!(
            "Format {shown} non pris en charge — déposez un fichier vidéo ou audio."
        ));
    }

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("media")
        .to_string();
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Média local")
        .to_string();
    let file_size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);

    let ffmpeg_path =
        resolve_binary("ffmpeg", settings.custom_ffmpeg_path.as_deref()).map(|b| b.path);
    let ffprobe_path = resolve_ffprobe_path(ffmpeg_path.as_deref());

    let mut has_video = !is_audio_only_extension(&ext_lower);
    let mut has_audio = true;
    let mut has_attached_pic = false;
    let mut video_codec: Option<String> = None;
    let mut audio_codec: Option<String> = None;
    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;
    let mut fps: Option<f64> = None;
    let mut duration_secs: Option<f64> = None;
    let mut bitrate_kbps: Option<u32> = None;

    if let Some(ref ffprobe) = ffprobe_path {
        if let Some(json) = run_ffprobe_json(ffprobe, &path).await {
            let parsed = parse_ffprobe_local_json(&json, is_audio_only_extension(&ext_lower));
            has_video = parsed.has_video;
            has_audio = parsed.has_audio;
            has_attached_pic = parsed.has_attached_pic;
            video_codec = parsed.video_codec;
            audio_codec = parsed.audio_codec;
            width = parsed.width;
            height = parsed.height;
            fps = parsed.fps;
            duration_secs = parsed.duration_secs;
            bitrate_kbps = parsed.bitrate_kbps;
        }
    }

    let aspect_ratio = match (width, height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => Some(w as f64 / h as f64),
        _ => None,
    };

    // Extract a compact preview JPEG + dynamic card colors from the local file
    let (thumbnail, card_colors) = if let Some(ref ff) = ffmpeg_path {
        if has_video || has_attached_pic {
            extract_local_thumbnail_and_colors(ff, &path, has_video, duration_secs).await
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    Ok(LocalMediaInfo {
        path: path.to_string_lossy().to_string(),
        file_name,
        title,
        source_ext: ext_lower.to_uppercase(),
        has_video,
        has_audio,
        video_codec,
        audio_codec,
        width,
        height,
        fps,
        duration_secs,
        file_size,
        bitrate_kbps,
        aspect_ratio,
        thumbnail,
        card_colors,
    })
}

async fn run_ffprobe_json(ffprobe: &Path, path: &Path) -> Option<Value> {
    let mut cmd = hidden_tokio_command(ffprobe);
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "format=duration,size,bit_rate,format_name:stream=index,codec_type,codec_name,width,height,r_frame_rate,avg_frame_rate,bit_rate:stream_disposition=attached_pic",
        "-of",
        "json",
    ])
    .arg(path)
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    let out = tokio::time::timeout(PROBE_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

struct ParsedProbe {
    has_video: bool,
    has_audio: bool,
    has_attached_pic: bool,
    video_codec: Option<String>,
    audio_codec: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<f64>,
    duration_secs: Option<f64>,
    bitrate_kbps: Option<u32>,
}

fn parse_ffprobe_local_json(json: &Value, is_audio_ext: bool) -> ParsedProbe {
    let mut has_video = false;
    let mut has_audio = false;
    let mut has_attached_pic = false;
    let mut video_codec: Option<String> = None;
    let mut audio_codec: Option<String> = None;
    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;
    let mut fps: Option<f64> = None;

    if let Some(streams) = json.get("streams").and_then(|v| v.as_array()) {
        for s in streams {
            let codec_type = s.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
            let codec_name = s
                .get("codec_name")
                .and_then(|v| v.as_str())
                .map(|c| c.to_lowercase());
            let attached_pic = s
                .get("disposition")
                .and_then(|d| d.get("attached_pic"))
                .and_then(|v| v.as_u64())
                == Some(1);

            if codec_type == "video" {
                let is_cover_image = attached_pic
                    || (is_audio_ext
                        && matches!(
                            codec_name.as_deref(),
                            Some("mjpeg" | "png" | "bmp" | "webp" | "gif")
                        ));
                if is_cover_image {
                    has_attached_pic = true;
                } else if !has_video {
                    has_video = true;
                    video_codec = codec_name;
                    width = s.get("width").and_then(|v| v.as_u64()).map(|n| n as u32);
                    height = s.get("height").and_then(|v| v.as_u64()).map(|n| n as u32);
                    fps = s
                        .get("avg_frame_rate")
                        .and_then(|v| v.as_str())
                        .and_then(parse_ffprobe_fps)
                        .or_else(|| {
                            s.get("r_frame_rate")
                                .and_then(|v| v.as_str())
                                .and_then(parse_ffprobe_fps)
                        });
                }
            } else if codec_type == "audio" && !has_audio {
                has_audio = true;
                audio_codec = codec_name;
            }
        }
    }

    let format = json.get("format");
    let duration_secs = format
        .and_then(|f| f.get("duration"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d > 0.0);

    let bitrate_kbps = format
        .and_then(|f| f.get("bit_rate"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u64>().ok())
        .map(|bps| (bps / 1000) as u32)
        .filter(|k| *k > 0);

    ParsedProbe {
        has_video,
        has_audio,
        has_attached_pic,
        video_codec,
        audio_codec,
        width,
        height,
        fps,
        duration_secs,
        bitrate_kbps,
    }
}

fn parse_ffprobe_fps(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "0/0" {
        return None;
    }
    if let Some((num_s, den_s)) = trimmed.split_once('/') {
        let num = num_s.parse::<f64>().ok()?;
        let den = den_s.parse::<f64>().ok()?;
        if den <= 0.0 || num <= 0.0 {
            return None;
        }
        let val = num / den;
        if val.is_finite() && val > 0.5 && val <= 240.0 {
            return Some((val * 100.0).round() / 100.0);
        }
        return None;
    }
    let val = trimmed.parse::<f64>().ok()?;
    (val.is_finite() && val > 0.5 && val <= 240.0).then_some(val)
}

async fn extract_local_thumbnail_and_colors(
    ffmpeg: &Path,
    path: &Path,
    has_video: bool,
    duration_secs: Option<f64>,
) -> (Option<String>, Option<CardColors>) {
    let seek_secs = if has_video {
        duration_secs
            .map(|d| (d * 0.15).min(4.0))
            .filter(|s| *s >= 0.35)
    } else {
        None
    };

    let bytes = match extract_jpeg_frame_bytes(ffmpeg, path, seek_secs).await {
        Some(b) if !b.is_empty() => Some(b),
        _ if seek_secs.is_some() => extract_jpeg_frame_bytes(ffmpeg, path, None).await,
        _ => None,
    };

    let Some(jpeg_bytes) = bytes else {
        return (None, None);
    };

    let bytes_for_palette = jpeg_bytes.clone();
    let colors = tokio::task::spawn_blocking(move || extract_card_colors_from_bytes(&bytes_for_palette))
        .await
        .ok()
        .flatten();

    let data_url = format!("data:image/jpeg;base64,{}", base64_encode(&jpeg_bytes));
    (Some(data_url), colors)
}

pub async fn extract_jpeg_frame_bytes(
    ffmpeg: &Path,
    path: &Path,
    seek_secs: Option<f64>,
) -> Option<Vec<u8>> {
    let mut cmd = hidden_tokio_command(ffmpeg);
    cmd.args(["-v", "error", "-nostdin"]);
    if let Some(secs) = seek_secs {
        cmd.args(["-ss", &format!("{secs:.2}")]);
    }
    cmd.arg("-i")
        .arg(path)
        .args([
            "-an",
            "-sn",
            "-vframes",
            "1",
            "-vf",
            "scale='min(320,iw)':-2",
            "-f",
            "image2pipe",
            "-vcodec",
            "mjpeg",
            "-q:v",
            "6",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let out = tokio::time::timeout(THUMB_EXTRACT_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    if out.status.success() && out.stdout.len() > 64 {
        Some(out.stdout)
    } else {
        None
    }
}

pub fn quality_to_max_height(quality: &str) -> Option<u32> {
    match quality.trim().to_uppercase().as_str() {
        "8K" => Some(4320),
        "4K" => Some(2160),
        "2K" => Some(1440),
        "HD" | "1080P" => Some(1080),
        "720P" => Some(720),
        "480P" => Some(480),
        "360P" => Some(360),
        _ => None, // "Originale" / "Max" / "Auto"
    }
}

pub fn parse_audio_bitrate_kbps(bitrate: &str, default_kbps: u32) -> u32 {
    let digits: String = bitrate.chars().filter(|c| c.is_ascii_digit()).collect();
    digits
        .parse::<u32>()
        .ok()
        .filter(|k| *k >= 64 && *k <= 512)
        .unwrap_or(default_kbps)
}

fn can_copy_video_into_container(video_codec: Option<&str>, target_ext: &str) -> bool {
    let Some(vc) = video_codec.map(|s| s.to_lowercase()) else {
        return false;
    };
    match target_ext {
        "mkv" => matches!(
            vc.as_str(),
            "h264" | "hevc" | "vp8" | "vp9" | "av1" | "mpeg4" | "mpeg2video" | "prores"
        ),
        "mp4" => matches!(vc.as_str(), "h264" | "hevc" | "av1" | "mpeg4"),
        "mov" => matches!(vc.as_str(), "h264" | "hevc" | "mpeg4" | "prores"),
        "webm" => matches!(vc.as_str(), "vp8" | "vp9" | "av1"),
        _ => false,
    }
}

fn can_copy_audio_into_container(audio_codec: Option<&str>, target_ext: &str) -> bool {
    let Some(ac) = audio_codec.map(|s| s.to_lowercase()) else {
        return false;
    };
    match target_ext {
        "mkv" => true,
        "mp4" => matches!(ac.as_str(), "aac" | "mp3" | "ac3" | "eac3"),
        "mov" => matches!(ac.as_str(), "aac" | "mp3" | "alac" | "pcm_s16le" | "pcm_s24le"),
        "webm" => matches!(ac.as_str(), "opus" | "vorbis"),
        _ => false,
    }
}

/// Builds the exact FFmpeg argument list (excluding `-i <src>` and `<dst>`) for a local media conversion.
pub fn build_conversion_plan(
    req: &ConversionRequest,
    probed: Option<&LocalMediaInfo>,
    threads: u32,
    force_transcode: bool,
) -> Result<ConversionPlan, String> {
    let target_ext = req.target_format.trim().to_lowercase();
    let threads_str = threads.clamp(1, 32).to_string();
    let mut args: Vec<String> = vec!["-threads".to_string(), threads_str];

    if req.mode.eq_ignore_ascii_case("audio") {
        let has_audio = probed.map(|p| p.has_audio).unwrap_or(true);
        if !has_audio {
            return Err("Ce fichier ne contient aucune piste audio à extraire.".to_string());
        }
        args.extend(["-vn".to_string(), "-map".to_string(), "0:a:0".to_string()]);

        match target_ext.as_str() {
            "mp3" => {
                let kbps = parse_audio_bitrate_kbps(&req.audio_bitrate, 320);
                args.extend([
                    "-c:a".to_string(),
                    "libmp3lame".to_string(),
                    "-b:a".to_string(),
                    format!("{kbps}k"),
                    "-id3v2_version".to_string(),
                    "3".to_string(),
                ]);
            }
            "m4a" => {
                let kbps = parse_audio_bitrate_kbps(&req.audio_bitrate, 256);
                args.extend([
                    "-c:a".to_string(),
                    "aac".to_string(),
                    "-b:a".to_string(),
                    format!("{kbps}k"),
                    "-movflags".to_string(),
                    "+faststart".to_string(),
                ]);
            }
            "opus" => {
                let kbps = parse_audio_bitrate_kbps(&req.audio_bitrate, 192);
                args.extend([
                    "-c:a".to_string(),
                    "libopus".to_string(),
                    "-b:a".to_string(),
                    format!("{kbps}k"),
                ]);
            }
            "flac" => {
                args.extend([
                    "-c:a".to_string(),
                    "flac".to_string(),
                    "-compression_level".to_string(),
                    "5".to_string(),
                ]);
            }
            "wav" => {
                args.extend(["-c:a".to_string(), "pcm_s16le".to_string()]);
            }
            other => {
                return Err(format!("Format audio cible non pris en charge : {other}"));
            }
        }

        return Ok(ConversionPlan {
            args,
            is_fast_remux: false,
            stage_label: format!("Conversion en {}...", target_ext.to_uppercase()),
        });
    }

    // Video conversion
    let has_video = probed.map(|p| p.has_video).unwrap_or(true);
    if !has_video {
        return Err(
            "Ce fichier est uniquement audio : choisissez un format audio (MP3, M4A, WAV, FLAC, OPUS)."
                .to_string(),
        );
    }

    let max_h = quality_to_max_height(&req.video_quality);
    let needs_scale = match (max_h, probed.and_then(|p| p.height)) {
        (Some(target_h), Some(src_h)) => src_h > target_h,
        (Some(_), None) => true,
        (None, _) => false,
    };

    let src_vcodec = probed.and_then(|p| p.video_codec.as_deref());
    let src_acodec = probed.and_then(|p| p.audio_codec.as_deref());
    let has_audio = probed.map(|p| p.has_audio).unwrap_or(true);

    // Map primary video + optional primary audio (exclude attached_pic streams so encoders don't choke)
    args.extend(["-map".to_string(), "0:V:0".to_string()]);
    if has_audio {
        args.extend(["-map".to_string(), "0:a:0?".to_string()]);
    }

    let copy_video = !force_transcode
        && !needs_scale
        && can_copy_video_into_container(src_vcodec, &target_ext);
    let copy_audio =
        !force_transcode && has_audio && can_copy_audio_into_container(src_acodec, &target_ext);

    if copy_video {
        args.extend(["-c:v".to_string(), "copy".to_string()]);
        if matches!(target_ext.as_str(), "mp4" | "mov")
            && src_vcodec.is_some_and(|c| c.eq_ignore_ascii_case("hevc"))
        {
            args.extend(["-tag:v".to_string(), "hvc1".to_string()]);
        }
    } else {
        if let Some(target_h) = max_h {
            // Preserve aspect ratio, never upscale, guarantee even dimensions for yuv420p
            args.extend([
                "-vf".to_string(),
                format!("scale=-2:'min({target_h},ih)'"),
            ]);
        }
        match target_ext.as_str() {
            "mp4" | "mkv" | "mov" => {
                args.extend([
                    "-c:v".to_string(),
                    "libx264".to_string(),
                    "-preset".to_string(),
                    "medium".to_string(),
                    "-crf".to_string(),
                    "20".to_string(),
                    "-pix_fmt".to_string(),
                    "yuv420p".to_string(),
                ]);
            }
            "webm" => {
                args.extend([
                    "-c:v".to_string(),
                    "libvpx-vp9".to_string(),
                    "-crf".to_string(),
                    "30".to_string(),
                    "-b:v".to_string(),
                    "0".to_string(),
                    "-deadline".to_string(),
                    "good".to_string(),
                    "-cpu-used".to_string(),
                    "4".to_string(),
                    "-row-mt".to_string(),
                    "1".to_string(),
                    "-pix_fmt".to_string(),
                    "yuv420p".to_string(),
                ]);
            }
            other => {
                return Err(format!("Format vidéo cible non pris en charge : {other}"));
            }
        }
    }

    if has_audio {
        if copy_audio {
            args.extend(["-c:a".to_string(), "copy".to_string()]);
        } else {
            match target_ext.as_str() {
                "webm" => {
                    args.extend([
                        "-c:a".to_string(),
                        "libopus".to_string(),
                        "-b:a".to_string(),
                        "160k".to_string(),
                    ]);
                }
                _ => {
                    args.extend([
                        "-c:a".to_string(),
                        "aac".to_string(),
                        "-b:a".to_string(),
                        "192k".to_string(),
                    ]);
                }
            }
        }
    }

    if matches!(target_ext.as_str(), "mp4" | "mov") {
        args.extend(["-movflags".to_string(), "+faststart".to_string()]);
    }

    let is_fast_remux = copy_video && (!has_audio || copy_audio);
    let stage_label = if is_fast_remux {
        format!("Remuxage rapide en {}...", target_ext.to_uppercase())
    } else {
        format!("Conversion en {}...", target_ext.to_uppercase())
    };

    Ok(ConversionPlan {
        args,
        is_fast_remux,
        stage_label,
    })
}

/// Parses an FFmpeg `speed=3.42x` string into a clean multiplier (`3.42`).
pub fn parse_ffmpeg_speed_multiplier(raw: &str) -> Option<f64> {
    let cleaned = raw.trim().trim_end_matches('x').trim();
    if cleaned.is_empty() || cleaned.eq_ignore_ascii_case("n/a") {
        return None;
    }
    let val = cleaned.parse::<f64>().ok()?;
    (val.is_finite() && val > 0.01).then_some(val)
}

pub fn format_eta_seconds(seconds: f64) -> Option<String> {
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    let total = seconds.round() as u64;
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let secs = total % 60;
    if hours > 0 {
        Some(format!("{hours:02}:{mins:02}:{secs:02}"))
    } else {
        Some(format!("{mins:02}:{secs:02}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_video_info(vcodec: &str, acodec: &str, height: u32) -> LocalMediaInfo {
        LocalMediaInfo {
            path: "C:\\Videos\\sample.mkv".to_string(),
            file_name: "sample.mkv".to_string(),
            title: "sample".to_string(),
            source_ext: "MKV".to_string(),
            has_video: true,
            has_audio: true,
            video_codec: Some(vcodec.to_string()),
            audio_codec: Some(acodec.to_string()),
            width: Some(1920),
            height: Some(height),
            fps: Some(60.0),
            duration_secs: Some(120.0),
            file_size: 50_000_000,
            bitrate_kbps: Some(4000),
            aspect_ratio: Some(16.0 / 9.0),
            thumbnail: None,
            card_colors: None,
        }
    }

    #[test]
    fn validates_supported_extensions() {
        assert!(is_supported_media_extension("mp4"));
        assert!(is_supported_media_extension(".MKV"));
        assert!(is_supported_media_extension("flac"));
        assert!(is_audio_only_extension("mp3"));
        assert!(!is_audio_only_extension("mp4"));
        assert!(!is_supported_media_extension("pdf"));
        assert!(!is_supported_media_extension("exe"));
    }

    #[test]
    fn fast_remuxes_compatible_mkv_to_mp4() {
        let info = sample_video_info("h264", "aac", 1080);
        let req = ConversionRequest {
            source_path: info.path.clone(),
            mode: "video".to_string(),
            target_format: "MP4".to_string(),
            video_quality: "Originale".to_string(),
            audio_bitrate: "320 kbps".to_string(),
            save_next_to_source: false,
            probed: Some(info.clone()),
        };
        let plan = build_conversion_plan(&req, Some(&info), 8, false).unwrap();
        assert!(plan.is_fast_remux);
        assert!(plan.args.windows(2).any(|w| w == ["-c:v", "copy"]));
        assert!(plan.args.windows(2).any(|w| w == ["-c:a", "copy"]));
        assert!(plan.args.contains(&"+faststart".to_string()));
    }

    #[test]
    fn transcodes_when_downscaling_or_incompatible_container() {
        let info = sample_video_info("h264", "aac", 2160);
        let req_720 = ConversionRequest {
            source_path: info.path.clone(),
            mode: "video".to_string(),
            target_format: "MP4".to_string(),
            video_quality: "720p".to_string(),
            audio_bitrate: "320 kbps".to_string(),
            save_next_to_source: false,
            probed: Some(info.clone()),
        };
        let plan = build_conversion_plan(&req_720, Some(&info), 8, false).unwrap();
        assert!(!plan.is_fast_remux);
        assert!(plan.args.windows(2).any(|w| w == ["-c:v", "libx264"]));
        assert!(plan.args.iter().any(|a| a.contains("min(720,ih)")));

        let req_webm = ConversionRequest {
            target_format: "WEBM".to_string(),
            video_quality: "Originale".to_string(),
            ..req_720
        };
        let webm_plan = build_conversion_plan(&req_webm, Some(&info), 8, false).unwrap();
        assert!(!webm_plan.is_fast_remux);
        assert!(webm_plan.args.windows(2).any(|w| w == ["-c:v", "libvpx-vp9"]));
        assert!(webm_plan.args.windows(2).any(|w| w == ["-c:a", "libopus"]));
    }

    #[test]
    fn builds_audio_extraction_and_rejects_audio_to_video() {
        let info = sample_video_info("h264", "aac", 1080);
        let req_mp3 = ConversionRequest {
            source_path: info.path.clone(),
            mode: "audio".to_string(),
            target_format: "MP3".to_string(),
            video_quality: "Originale".to_string(),
            audio_bitrate: "320 kbps".to_string(),
            save_next_to_source: true,
            probed: Some(info.clone()),
        };
        let plan = build_conversion_plan(&req_mp3, Some(&info), 8, false).unwrap();
        assert!(plan.args.contains(&"-vn".to_string()));
        assert!(plan.args.windows(2).any(|w| w == ["-c:a", "libmp3lame"]));
        assert!(plan.args.windows(2).any(|w| w == ["-b:a", "320k"]));

        let audio_only = LocalMediaInfo {
            has_video: false,
            video_codec: None,
            source_ext: "WAV".to_string(),
            ..info
        };
        let invalid_video_req = ConversionRequest {
            source_path: "C:\\Music\\track.wav".to_string(),
            mode: "video".to_string(),
            target_format: "MP4".to_string(),
            video_quality: "Originale".to_string(),
            audio_bitrate: "320 kbps".to_string(),
            save_next_to_source: false,
            probed: Some(audio_only.clone()),
        };
        assert!(build_conversion_plan(&invalid_video_req, Some(&audio_only), 8, false).is_err());
    }

    #[test]
    fn parses_ffprobe_json_ignoring_mp3_cover_as_video() {
        let json = serde_json::json!({
            "streams": [
                { "codec_type": "audio", "codec_name": "mp3" },
                { "codec_type": "video", "codec_name": "mjpeg", "disposition": { "attached_pic": 1 } }
            ],
            "format": { "duration": "214.5", "bit_rate": "320000" }
        });
        let parsed = parse_ffprobe_local_json(&json, true);
        assert!(!parsed.has_video);
        assert!(parsed.has_audio);
        assert!(parsed.has_attached_pic);
        assert_eq!(parsed.audio_codec.as_deref(), Some("mp3"));
        assert_eq!(parsed.bitrate_kbps, Some(320));
    }

    #[test]
    fn parses_ffmpeg_speed_and_formats_eta() {
        assert_eq!(parse_ffmpeg_speed_multiplier("4.25x"), Some(4.25));
        assert_eq!(parse_ffmpeg_speed_multiplier("N/A"), None);
        assert_eq!(format_eta_seconds(75.0), Some("01:15".to_string()));
        assert_eq!(format_eta_seconds(3665.0), Some("01:01:05".to_string()));
    }
}
