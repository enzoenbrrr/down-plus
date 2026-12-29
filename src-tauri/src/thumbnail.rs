use crate::tools::{hidden_tokio_command, resolve_binary, shared_browser_client};
use image::codecs::jpeg::JpegEncoder;
use image::GenericImageView;
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

const MAX_COVER_DIMENSION: u32 = 1280;
const MAX_COVER_DOWNLOAD_BYTES: u64 = 12 * 1024 * 1024;
const FFMPEG_EMBED_TIMEOUT: Duration = Duration::from_secs(120);
const FASTSTART_MAX_FILE_BYTES: u64 = 250 * 1024 * 1024;

pub type PidTracker<'a> = (&'a tokio::sync::Mutex<std::collections::HashMap<String, u32>>, &'a str);

pub struct CoverMetadata<'a> {
    pub title: Option<&'a str>,
    pub artist: Option<&'a str>,
    pub referer: Option<&'a str>,
}

/// Ensures the downloaded media file has its thumbnail/poster embedded, regardless of format
/// (MP4, MOV, MKV, WEBM, MP3, M4A, FLAC, OPUS, WAV) and regardless of source (YouTube, Sharecloudy, HLS).
/// Never deletes or corrupts the original file if embedding fails.
pub async fn ensure_embedded_thumbnail(
    media_path: &Path,
    staging_dir: &Path,
    thumb_url: &str,
    ffmpeg_path: Option<&Path>,
    meta: CoverMetadata<'_>,
    pid_tracker: Option<PidTracker<'_>>,
) -> Result<bool, String> {
    if !media_path.is_file() {
        return Ok(false);
    }

    let ext = media_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();

    let ffprobe_path = resolve_ffprobe_path(ffmpeg_path);

    // Fast skip if yt-dlp already embedded a cover image into this file
    if has_embedded_thumbnail(media_path, &ext, ffprobe_path.as_deref()).await {
        return Ok(false);
    }

    // Fetch and normalize the thumbnail/poster into a clean JPEG image (handles WebP, PNG, JPEG)
    let (jpeg_bytes, width, height) = fetch_cover_as_jpeg(thumb_url, meta.referer).await?;

    embed_normalized_jpeg_into_media(
        media_path,
        staging_dir,
        &ext,
        ffmpeg_path,
        jpeg_bytes,
        width,
        height,
        meta,
        pid_tracker,
    )
    .await
}

/// Embeds raw JPEG/PNG/WebP cover bytes (already available locally, e.g. extracted frame or cover)
/// into a converted media file without any network request.
pub async fn ensure_embedded_thumbnail_from_bytes(
    media_path: &Path,
    staging_dir: &Path,
    raw_image_bytes: &[u8],
    ffmpeg_path: Option<&Path>,
    meta: CoverMetadata<'_>,
    pid_tracker: Option<PidTracker<'_>>,
) -> Result<bool, String> {
    if !media_path.is_file() || raw_image_bytes.is_empty() {
        return Ok(false);
    }

    let ext = media_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();

    let ffprobe_path = resolve_ffprobe_path(ffmpeg_path);
    if has_embedded_thumbnail(media_path, &ext, ffprobe_path.as_deref()).await {
        return Ok(false);
    }

    let owned = raw_image_bytes.to_vec();
    let (jpeg_bytes, width, height) =
        tokio::task::spawn_blocking(move || encode_image_bytes_to_jpeg(&owned))
            .await
            .map_err(|e| format!("Encodage JPEG miniature : {e}"))??;

    embed_normalized_jpeg_into_media(
        media_path,
        staging_dir,
        &ext,
        ffmpeg_path,
        jpeg_bytes,
        width,
        height,
        meta,
        pid_tracker,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn embed_normalized_jpeg_into_media(
    media_path: &Path,
    staging_dir: &Path,
    ext: &str,
    ffmpeg_path: Option<&Path>,
    jpeg_bytes: Vec<u8>,
    width: u32,
    height: u32,
    meta: CoverMetadata<'_>,
    pid_tracker: Option<PidTracker<'_>>,
) -> Result<bool, String> {
    if ext == "wav" {
        let path_buf = media_path.to_path_buf();
        let title_owned = meta.title.map(String::from);
        let artist_owned = meta.artist.map(String::from);
        tokio::task::spawn_blocking(move || {
            embed_id3v2_cover_into_wav(
                &path_buf,
                &jpeg_bytes,
                title_owned.as_deref(),
                artist_owned.as_deref(),
            )
        })
        .await
        .map_err(|e| format!("Erreur tâche WAV cover : {e}"))??;
        return Ok(true);
    }

    let Some(ffmpeg) = ffmpeg_path else {
        return Ok(false);
    };

    let cover_path = staging_dir.join(".downplus_cover.jpg");
    tokio::fs::write(&cover_path, &jpeg_bytes)
        .await
        .map_err(|e| format!("Impossible d'écrire la miniature temporaire : {e}"))?;

    let embed_res = match ext {
        "mp4" | "m4v" | "mov" => {
            embed_via_ffmpeg_video_attached_pic(
                ffmpeg,
                media_path,
                &cover_path,
                ext,
                &meta,
                pid_tracker,
            )
            .await
        }
        "mkv" => {
            embed_via_ffmpeg_matroska_attachment(
                ffmpeg,
                media_path,
                &cover_path,
                "mkv",
                false,
                pid_tracker,
            )
            .await
        }
        "webm" => {
            embed_via_ffmpeg_matroska_attachment(
                ffmpeg,
                media_path,
                &cover_path,
                "webm",
                true,
                pid_tracker,
            )
            .await
        }
        "mp3" => {
            embed_via_ffmpeg_audio_attached_pic(
                ffmpeg,
                media_path,
                &cover_path,
                "mp3",
                true,
                pid_tracker,
            )
            .await
        }
        "m4a" | "flac" => {
            embed_via_ffmpeg_audio_attached_pic(
                ffmpeg,
                media_path,
                &cover_path,
                ext,
                false,
                pid_tracker,
            )
            .await
        }
        "opus" | "ogg" => {
            embed_via_ffmpeg_opus_picture(
                ffmpeg,
                media_path,
                staging_dir,
                &jpeg_bytes,
                width,
                height,
                ext,
                pid_tracker,
            )
            .await
        }
        _ => Ok(false),
    };

    let _ = tokio::fs::remove_file(&cover_path).await;
    embed_res
}

pub(crate) fn resolve_ffprobe_path(ffmpeg_path: Option<&Path>) -> Option<PathBuf> {
    resolve_binary("ffprobe", None)
        .map(|b| b.path)
        .or_else(|| {
            ffmpeg_path.and_then(|ff| {
                let sibling = ff
                    .parent()?
                    .join(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" });
                sibling.is_file().then_some(sibling)
            })
        })
}

async fn has_embedded_thumbnail(
    media_path: &Path,
    ext: &str,
    ffprobe_path: Option<&Path>,
) -> bool {
    if ext == "wav" {
        let p = media_path.to_path_buf();
        return tokio::task::spawn_blocking(move || wav_has_id3_chunk(&p))
            .await
            .unwrap_or(false);
    }

    let Some(ffprobe) = ffprobe_path else {
        return false;
    };

    let mut cmd = hidden_tokio_command(ffprobe);
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "stream=codec_type,codec_name:stream_disposition=attached_pic:stream_tags=filename,mimetype",
        "-of",
        "json",
    ])
    .arg(media_path)
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(8), cmd.output()).await else {
        return false;
    };
    if !out.status.success() {
        return false;
    }

    let Ok(json) = serde_json::from_slice::<Value>(&out.stdout) else {
        return false;
    };
    let Some(streams) = json.get("streams").and_then(|v| v.as_array()) else {
        return false;
    };

    for s in streams {
        if s.get("disposition")
            .and_then(|d| d.get("attached_pic"))
            .and_then(|v| v.as_u64())
            == Some(1)
        {
            return true;
        }
        let codec_type = s.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
        let codec_name = s.get("codec_name").and_then(|v| v.as_str()).unwrap_or("");
        let mime = s
            .get("tags")
            .and_then(|t| t.get("mimetype"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let fname = s
            .get("tags")
            .and_then(|t| t.get("filename"))
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if codec_type == "attachment" && mime.to_lowercase().starts_with("image/") {
            return true;
        }
        if codec_type == "video"
            && matches!(codec_name, "mjpeg" | "png" | "webp")
            && (mime.to_lowercase().starts_with("image/")
                || fname.to_lowercase().starts_with("cover"))
        {
            return true;
        }
    }

    false
}

pub(crate) async fn fetch_cover_as_jpeg(
    thumb_url: &str,
    referer: Option<&str>,
) -> Result<(Vec<u8>, u32, u32), String> {
    let mut req = shared_browser_client()
        .get(thumb_url)
        .timeout(Duration::from_secs(12));
    if let Some(ref r) = referer {
        req = req.header("Referer", *r);
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("Téléchargement miniature impossible : {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Miniature HTTP {}", resp.status()));
    }
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_COVER_DOWNLOAD_BYTES)
    {
        return Err("Miniature trop volumineuse.".to_string());
    }

    let raw_bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Lecture miniature impossible : {e}"))?;
    if raw_bytes.len() as u64 > MAX_COVER_DOWNLOAD_BYTES {
        return Err("Miniature trop volumineuse.".to_string());
    }

    tokio::task::spawn_blocking(move || encode_image_bytes_to_jpeg(&raw_bytes))
        .await
        .map_err(|e| format!("Encodage JPEG miniature : {e}"))?
}

fn encode_image_bytes_to_jpeg(raw: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let img = image::load_from_memory(raw)
        .map_err(|e| format!("Format de miniature non pris en charge : {e}"))?;

    let (w, h) = img.dimensions();
    let resized = if w > MAX_COVER_DIMENSION || h > MAX_COVER_DIMENSION {
        img.thumbnail(MAX_COVER_DIMENSION, MAX_COVER_DIMENSION)
    } else {
        img
    };

    let (final_w, final_h) = resized.dimensions();
    let rgb = resized.to_rgb8();
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, 88);
    encoder
        .encode_image(&rgb)
        .map_err(|e| format!("Erreur encodage JPEG : {e}"))?;

    Ok((out, final_w, final_h))
}

fn temp_remux_path(media_path: &Path, ext: &str) -> PathBuf {
    let parent = media_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = media_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("media");
    parent.join(format!(".{stem}.cover_tmp.{ext}"))
}

fn replace_media_atomically(tmp_out: &Path, media_path: &Path) -> Result<(), String> {
    if !tmp_out.is_file() {
        return Err("Le fichier temporaire avec miniature n'a pas été créé.".to_string());
    }
    let meta = fs::metadata(tmp_out).map_err(|e| e.to_string())?;
    if meta.len() == 0 {
        let _ = fs::remove_file(tmp_out);
        return Err("Le fichier temporaire avec miniature est vide.".to_string());
    }
    let _ = fs::remove_file(media_path);
    fs::rename(tmp_out, media_path)
        .map_err(|e| format!("Impossible de remplacer le média avec miniature : {e}"))
}

async fn run_ffmpeg_embed_cmd(
    mut cmd: tokio::process::Command,
    tmp_out: &Path,
    timeout_msg: &str,
    pid_tracker: Option<PidTracker<'_>>,
) -> Result<std::process::Output, String> {
    let child = cmd.spawn().map_err(|e| e.to_string())?;
    if let Some((pids, id)) = pid_tracker {
        if let Some(pid) = child.id() {
            pids.lock().await.insert(id.to_string(), pid);
        }
    }

    let res = tokio::time::timeout(FFMPEG_EMBED_TIMEOUT, child.wait_with_output()).await;

    if let Some((pids, id)) = pid_tracker {
        pids.lock().await.remove(id);
    }

    match res {
        Ok(Ok(out)) => Ok(out),
        Ok(Err(e)) => {
            let _ = fs::remove_file(tmp_out);
            Err(e.to_string())
        }
        Err(_) => {
            let _ = fs::remove_file(tmp_out);
            Err(timeout_msg.to_string())
        }
    }
}

async fn embed_via_ffmpeg_video_attached_pic(
    ffmpeg: &Path,
    media_path: &Path,
    cover_path: &Path,
    ext: &str,
    meta: &CoverMetadata<'_>,
    pid_tracker: Option<PidTracker<'_>>,
) -> Result<bool, String> {
    let tmp_out = temp_remux_path(media_path, ext);
    let file_bytes = fs::metadata(media_path).map(|m| m.len()).unwrap_or(0);
    let mut cmd = hidden_tokio_command(ffmpeg);
    cmd.args(["-v", "error", "-nostdin", "-y", "-i"])
        .arg(media_path)
        .arg("-i")
        .arg(cover_path)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "0:a?",
            "-map",
            "0:s?",
            "-map",
            "1:v:0",
            "-c",
            "copy",
            "-c:v:1",
            "mjpeg",
            "-disposition:v:1",
            "attached_pic",
        ]);
    // Avoid a second multi-GB full-file rewrite pass on large movies (>250 MiB)
    if file_bytes <= FASTSTART_MAX_FILE_BYTES {
        cmd.args(["-movflags", "+faststart"]);
    }
    if let Some(title) = meta.title.filter(|t| !t.trim().is_empty()) {
        cmd.args(["-metadata", &format!("title={title}")]);
    }
    if let Some(artist) = meta.artist.filter(|a| !a.trim().is_empty()) {
        cmd.args(["-metadata", &format!("artist={artist}")]);
    }
    cmd.arg(&tmp_out).stdout(Stdio::null()).stderr(Stdio::piped());

    let out = run_ffmpeg_embed_cmd(
        cmd,
        &tmp_out,
        "Timeout FFmpeg lors de l'intégration de la miniature.",
        pid_tracker,
    )
    .await?;
    if out.status.success() {
        replace_media_atomically(&tmp_out, media_path)?;
        Ok(true)
    } else {
        let _ = fs::remove_file(&tmp_out);
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

async fn embed_via_ffmpeg_matroska_attachment(
    ffmpeg: &Path,
    media_path: &Path,
    cover_path: &Path,
    ext: &str,
    force_matroska_muxer: bool,
    pid_tracker: Option<PidTracker<'_>>,
) -> Result<bool, String> {
    let tmp_out = temp_remux_path(media_path, ext);
    let mut cmd = hidden_tokio_command(ffmpeg);
    cmd.args(["-v", "error", "-nostdin", "-y", "-i"])
        .arg(media_path)
        .args(["-map", "0", "-c", "copy", "-attach"])
        .arg(cover_path)
        .args([
            "-metadata:s:t",
            "mimetype=image/jpeg",
            "-metadata:s:t",
            "filename=cover.jpg",
        ]);
    if force_matroska_muxer {
        cmd.args(["-f", "matroska"]);
    }
    cmd.arg(&tmp_out).stdout(Stdio::null()).stderr(Stdio::piped());

    let out = run_ffmpeg_embed_cmd(
        cmd,
        &tmp_out,
        "Timeout FFmpeg lors de l'intégration de la miniature.",
        pid_tracker,
    )
    .await?;
    if out.status.success() {
        replace_media_atomically(&tmp_out, media_path)?;
        Ok(true)
    } else {
        let _ = fs::remove_file(&tmp_out);
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

async fn embed_via_ffmpeg_audio_attached_pic(
    ffmpeg: &Path,
    media_path: &Path,
    cover_path: &Path,
    ext: &str,
    is_mp3: bool,
    pid_tracker: Option<PidTracker<'_>>,
) -> Result<bool, String> {
    let tmp_out = temp_remux_path(media_path, ext);
    let mut cmd = hidden_tokio_command(ffmpeg);
    cmd.args(["-v", "error", "-nostdin", "-y", "-i"])
        .arg(media_path)
        .arg("-i")
        .arg(cover_path)
        .args([
            "-map",
            "0:a",
            "-map",
            "1:v",
            "-c:a",
            "copy",
            "-c:v",
            "mjpeg",
            "-disposition:v",
            "attached_pic",
        ]);
    if is_mp3 {
        cmd.args([
            "-id3v2_version",
            "3",
            "-metadata:s:v",
            "title=Cover",
            "-metadata:s:v",
            "comment=Cover (front)",
        ]);
    }
    cmd.arg(&tmp_out).stdout(Stdio::null()).stderr(Stdio::piped());

    let out = run_ffmpeg_embed_cmd(
        cmd,
        &tmp_out,
        "Timeout FFmpeg lors de l'intégration de la miniature.",
        pid_tracker,
    )
    .await?;
    if out.status.success() {
        replace_media_atomically(&tmp_out, media_path)?;
        Ok(true)
    } else {
        let _ = fs::remove_file(&tmp_out);
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

#[allow(clippy::too_many_arguments)]
async fn embed_via_ffmpeg_opus_picture(
    ffmpeg: &Path,
    media_path: &Path,
    staging_dir: &Path,
    jpeg_bytes: &[u8],
    width: u32,
    height: u32,
    ext: &str,
    pid_tracker: Option<PidTracker<'_>>,
) -> Result<bool, String> {
    let b64 = build_flac_picture_block_base64(jpeg_bytes, width, height);
    let meta_path = staging_dir.join(".downplus_opus_meta.txt");
    let meta_content = format!(";FFMETADATA1\n[STREAM]\nMETADATA_BLOCK_PICTURE={b64}\n");
    tokio::fs::write(&meta_path, meta_content.as_bytes())
        .await
        .map_err(|e| format!("Écriture ffmetadata opus impossible : {e}"))?;

    let tmp_out = temp_remux_path(media_path, ext);
    let mut cmd = hidden_tokio_command(ffmpeg);
    cmd.args(["-v", "error", "-nostdin", "-y", "-i"])
        .arg(media_path)
        .args(["-f", "ffmetadata", "-i"])
        .arg(&meta_path)
        .args(["-map", "0:a", "-map_metadata:s:a:0", "1:s:0", "-c:a", "copy"])
        .arg(&tmp_out)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let out_res = run_ffmpeg_embed_cmd(
        cmd,
        &tmp_out,
        "Timeout FFmpeg lors de l'intégration de la miniature Opus.",
        pid_tracker,
    )
    .await;
    let _ = tokio::fs::remove_file(&meta_path).await;
    let out = out_res?;

    if out.status.success() {
        replace_media_atomically(&tmp_out, media_path)?;
        Ok(true)
    } else {
        let _ = fs::remove_file(&tmp_out);
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Builds a standard RFC 7845 / FLAC METADATA_BLOCK_PICTURE base64 value for Ogg/Opus streams.
fn build_flac_picture_block_base64(jpeg_bytes: &[u8], width: u32, height: u32) -> String {
    let mime = b"image/jpeg";
    let mut buf = Vec::with_capacity(32 + mime.len() + jpeg_bytes.len());
    buf.extend_from_slice(&3u32.to_be_bytes()); // Picture type 3 = Cover (front)
    buf.extend_from_slice(&(mime.len() as u32).to_be_bytes());
    buf.extend_from_slice(mime);
    buf.extend_from_slice(&0u32.to_be_bytes()); // Description length = 0
    buf.extend_from_slice(&width.to_be_bytes());
    buf.extend_from_slice(&height.to_be_bytes());
    buf.extend_from_slice(&24u32.to_be_bytes()); // Color depth = 24-bit RGB
    buf.extend_from_slice(&0u32.to_be_bytes()); // Indexed color count = 0
    buf.extend_from_slice(&(jpeg_bytes.len() as u32).to_be_bytes());
    buf.extend_from_slice(jpeg_bytes);
    base64_encode(&buf)
}

pub(crate) fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn encode_synchsafe_u32(val: u32) -> [u8; 4] {
    [
        ((val >> 21) & 0x7F) as u8,
        ((val >> 14) & 0x7F) as u8,
        ((val >> 7) & 0x7F) as u8,
        (val & 0x7F) as u8,
    ]
}

fn push_id3v23_frame(out: &mut Vec<u8>, id: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(id);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&[0x00, 0x00]); // Flags
    out.extend_from_slice(payload);
}

fn push_id3v23_utf16_text_frame(out: &mut Vec<u8>, id: &[u8; 4], text: &str) {
    let mut payload = Vec::with_capacity(3 + text.len() * 2);
    payload.push(0x01); // UTF-16 with BOM
    payload.extend_from_slice(&[0xFF, 0xFE]); // Little-endian BOM
    for unit in text.encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    push_id3v23_frame(out, id, &payload);
}

fn build_id3v23_tag(jpeg_bytes: &[u8], title: Option<&str>, artist: Option<&str>) -> Vec<u8> {
    let mut body = Vec::with_capacity(jpeg_bytes.len() + 128);

    if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
        push_id3v23_utf16_text_frame(&mut body, b"TIT2", t);
    }
    if let Some(a) = artist.map(str::trim).filter(|s| !s.is_empty()) {
        push_id3v23_utf16_text_frame(&mut body, b"TPE1", a);
    }

    // Standard ID3v2.3 APIC frame: encoding(0x00) + "image/jpeg\0" + pic_type(0x03 Front Cover) + desc("\0") + bytes
    let mut apic = Vec::with_capacity(14 + jpeg_bytes.len());
    apic.push(0x00);
    apic.extend_from_slice(b"image/jpeg\0");
    apic.push(0x03);
    apic.push(0x00);
    apic.extend_from_slice(jpeg_bytes);
    push_id3v23_frame(&mut body, b"APIC", &apic);

    let mut tag = Vec::with_capacity(10 + body.len());
    tag.extend_from_slice(b"ID3");
    tag.extend_from_slice(&[0x03, 0x00, 0x00]); // v2.3.0, no flags
    tag.extend_from_slice(&encode_synchsafe_u32(body.len() as u32));
    tag.extend_from_slice(&body);
    tag
}

fn wav_has_id3_chunk(wav_path: &Path) -> bool {
    let Ok(mut f) = fs::File::open(wav_path) else {
        return false;
    };
    let mut header = [0u8; 12];
    if f.read_exact(&mut header).is_err() || &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return false;
    }
    let mut chunk_hdr = [0u8; 8];
    while f.read_exact(&mut chunk_hdr).is_ok() {
        let id = &chunk_hdr[0..4];
        let size = u32::from_le_bytes([chunk_hdr[4], chunk_hdr[5], chunk_hdr[6], chunk_hdr[7]]) as u64;
        if id.eq_ignore_ascii_case(b"id3 ") {
            return true;
        }
        let skip = size + (size % 2);
        if f.seek(SeekFrom::Current(skip as i64)).is_err() {
            break;
        }
    }
    false
}

/// Appends a standard RIFF `id3 ` chunk containing an ID3v2.3 APIC cover frame directly to a WAV file
/// without touching or re-encoding the lossless PCM audio data.
pub fn embed_id3v2_cover_into_wav(
    wav_path: &Path,
    jpeg_bytes: &[u8],
    title: Option<&str>,
    artist: Option<&str>,
) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(wav_path)
        .map_err(|e| format!("Ouverture WAV impossible : {e}"))?;

    let mut header = [0u8; 12];
    file.read_exact(&mut header)
        .map_err(|e| format!("En-tête WAV invalide : {e}"))?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return Err("Le fichier WAV n'est pas un conteneur RIFF/WAVE standard.".to_string());
    }

    let id3_tag = build_id3v23_tag(jpeg_bytes, title, artist);
    let current_len = file
        .seek(SeekFrom::End(0))
        .map_err(|e| format!("Lecture taille WAV impossible : {e}"))?;

    // Guard against 32-bit RIFF size overflow (> 4 GiB)
    let pad_before = current_len % 2;
    let pad_after = (id3_tag.len() as u64) % 2;
    let new_total_len = current_len + pad_before + 8 + id3_tag.len() as u64 + pad_after;
    if new_total_len > u32::MAX as u64 {
        return Err("Fichier WAV supérieur à 4 Go (limite RIFF).".to_string());
    }

    if pad_before == 1 {
        file.write_all(&[0x00]).map_err(|e| e.to_string())?;
    }
    file.write_all(b"id3 ").map_err(|e| e.to_string())?;
    file.write_all(&(id3_tag.len() as u32).to_le_bytes())
        .map_err(|e| e.to_string())?;
    file.write_all(&id3_tag).map_err(|e| e.to_string())?;
    if pad_after == 1 {
        file.write_all(&[0x00]).map_err(|e| e.to_string())?;
    }

    let new_riff_size = (new_total_len - 8) as u32;
    file.seek(SeekFrom::Start(4)).map_err(|e| e.to_string())?;
    file.write_all(&new_riff_size.to_le_bytes())
        .map_err(|e| e.to_string())?;
    file.flush().map_err(|e| e.to_string())?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};
    use uuid::Uuid;

    fn make_test_jpeg() -> (Vec<u8>, u32, u32) {
        let img = ImageBuffer::from_fn(64, 36, |x, y| {
            Rgb([(x * 4) as u8, (y * 6) as u8, 180u8])
        });
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 85)
            .encode_image(&img)
            .unwrap();
        (out, 64, 36)
    }

    #[test]
    fn encodes_base64_and_flac_picture_block() {
        assert_eq!(base64_encode(b"Man"), "TWFu");
        assert_eq!(base64_encode(b"Ma"), "TWE=");
        assert_eq!(base64_encode(b"M"), "TQ==");
        let (jpg, w, h) = make_test_jpeg();
        let b64 = build_flac_picture_block_base64(&jpg, w, h);
        assert!(!b64.is_empty());
        assert_eq!(b64.len() % 4, 0);
    }

    #[test]
    fn embeds_valid_id3v2_apic_chunk_in_wav() {
        let dir = std::env::temp_dir().join(format!("downplus_wav_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let wav_path = dir.join("sample.wav");

        // Build a minimal valid 16-bit mono PCM WAV file (44-byte header + 32 bytes silence)
        let pcm = vec![0u8; 32];
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36u32 + pcm.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // Mono
        wav.extend_from_slice(&44100u32.to_le_bytes());
        wav.extend_from_slice(&88200u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
        wav.extend_from_slice(&pcm);
        fs::write(&wav_path, &wav).unwrap();

        assert!(!wav_has_id3_chunk(&wav_path));

        let (jpg, _, _) = make_test_jpeg();
        embed_id3v2_cover_into_wav(&wav_path, &jpg, Some("Titre d'essai"), Some("Artiste"))
            .unwrap();

        assert!(wav_has_id3_chunk(&wav_path));

        let updated = fs::read(&wav_path).unwrap();
        let riff_size = u32::from_le_bytes([updated[4], updated[5], updated[6], updated[7]]) as usize;
        assert_eq!(riff_size + 8, updated.len());
        assert!(updated.windows(4).any(|w| w == b"APIC"));

        let _ = fs::remove_dir_all(&dir);
    }
}
