use serde::{Deserialize, Serialize};
use std::collections::HashMap;

fn default_language() -> String {
    "fr".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default)]
    pub reduced_animations: bool,
    pub output_dir: String,
    pub default_video_format: String,
    pub default_audio_format: String,
    pub default_video_quality: String,
    pub default_fps: String,
    pub default_audio_bitrate: String,
    pub multithreading_enabled: bool,
    pub thread_count: u32,
    pub max_concurrent_downloads: u32,
    #[serde(default)]
    pub cookies_browser: Option<String>,
    pub custom_ytdlp_path: Option<String>,
    pub custom_ffmpeg_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardColors {
    pub bg_start: String,
    pub bg_end: String,
    pub glow: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbedEpisode {
    pub number: String,
    pub label: String,
    pub lecteur_id: String,
    pub iframe_url: String,
    #[serde(default)]
    pub stream_url: Option<String>,
    #[serde(default)]
    pub duration_secs: Option<f64>,
    #[serde(default)]
    pub estimated_bytes: Option<u64>,
    #[serde(default)]
    pub meta_probed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeEpisodeMetaEvent {
    pub url: String,
    pub lecteur_id: String,
    pub duration_secs: Option<f64>,
    pub estimated_bytes: Option<u64>,
    pub stream_url: Option<String>,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoflixServer {
    pub index: i32,
    pub source_group: i32,
    pub host: String,
    pub language: String,
    pub direct: bool,
    pub active: bool,
    pub top: bool,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub stream_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoflixEpisode {
    pub episode_id: i64,
    pub season: u32,
    pub number: u32,
    pub title: String,
    pub slug: String,
    pub url: String,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub servers: Vec<CoflixServer>,
    #[serde(default)]
    pub servers_loaded: bool,
    #[serde(default)]
    pub resolve_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoflixSeason {
    pub number: u32,
    pub episode_count: u32,
    pub episodes: Vec<CoflixEpisode>,
    #[serde(default)]
    pub ids_loaded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoflixResolveSpec {
    pub base_url: String,
    pub tmdb_id: String,
    pub media_type: String, // "movie" | "tv"
    #[serde(default)]
    pub year: Option<String>,
    #[serde(default)]
    pub post_id: i64,
    #[serde(default)]
    pub season: u32,
    #[serde(default)]
    pub episode: u32,
    #[serde(default)]
    pub tid: i64,
    #[serde(default)]
    pub server_index: Option<i32>,
    #[serde(default)]
    pub server_host: Option<String>,
    #[serde(default)]
    pub server_lang: Option<String>,
    #[serde(default)]
    pub server_src: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoflixMediaData {
    pub base_url: String,
    pub post_id: i64,
    pub tmdb_id: String,
    pub media_type: String, // "movies" | "series" | "animes" | "doramas"
    pub slug: String,
    #[serde(default)]
    pub original_title: Option<String>,
    #[serde(default)]
    pub rating: Option<f64>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub cast: Vec<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub backdrop: Option<String>,
    #[serde(default)]
    pub season_count: u32,
    #[serde(default)]
    pub episode_count: u32,
    #[serde(default)]
    pub initial_season: Option<u32>,
    #[serde(default)]
    pub initial_episode: Option<u32>,
    #[serde(default)]
    pub servers: Vec<CoflixServer>,
    #[serde(default)]
    pub seasons: Vec<CoflixSeason>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoflixEpisodeServersEvent {
    pub url: String,
    pub season: u32,
    pub episode: u32,
    pub episode_id: i64,
    pub servers: Vec<CoflixServer>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistVideoItem {
    pub id: String,
    pub index: u32,
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub duration_secs: Option<f64>,
    #[serde(default)]
    pub uploader: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistMediaData {
    pub playlist_id: String,
    pub total_count: usize,
    #[serde(default)]
    pub initial_video_id: Option<String>,
    #[serde(default)]
    pub items: Vec<PlaylistVideoItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbedMedia {
    pub url: String,
    pub title: String,
    pub thumbnail: Option<String>,
    pub meta: MediaMeta,
    pub card_colors: Option<CardColors>,
    #[serde(default)]
    pub available_qualities: Vec<String>,
    #[serde(default)]
    pub available_fps: Vec<String>,
    #[serde(default)]
    pub fps_by_quality: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub max_quality: Option<String>,
    #[serde(default)]
    pub max_fps: Option<String>,
    #[serde(default)]
    pub video_sizes: HashMap<String, u64>,
    #[serde(default)]
    pub audio_sizes: HashMap<String, u64>,
    #[serde(default)]
    pub referer: Option<String>,
    #[serde(default)]
    pub custom_filename: Option<String>,
    #[serde(default)]
    pub episodes: Vec<ProbedEpisode>,
    #[serde(default)]
    pub coflix: Option<CoflixMediaData>,
    #[serde(default)]
    pub playlist: Option<PlaylistMediaData>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbePartialEvent {
    pub url: String,
    pub title: Option<String>,
    pub thumbnail: Option<String>,
    pub uploader: Option<String>,
    pub duration_secs: Option<f64>,
    pub release_year: Option<String>,
    pub extractor: Option<String>,
    pub aspect_ratio: Option<f64>,
    pub referer: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalMediaInfo {
    pub path: String,
    pub file_name: String,
    pub title: String,
    pub source_ext: String,
    pub has_video: bool,
    pub has_audio: bool,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub duration_secs: Option<f64>,
    pub file_size: u64,
    pub bitrate_kbps: Option<u32>,
    pub aspect_ratio: Option<f64>,
    pub thumbnail: Option<String>,
    pub card_colors: Option<CardColors>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversionRequest {
    pub source_path: String,
    pub mode: String, // "video" | "audio"
    pub target_format: String,
    pub video_quality: String, // "Originale" | "4K" | "2K" | "HD" | "720p" | "480p"
    pub audio_bitrate: String, // "320 kbps" | "256 kbps" | "192 kbps" | "128 kbps" | "Lossless"
    #[serde(default)]
    pub save_next_to_source: bool,
    #[serde(default)]
    pub probed: Option<LocalMediaInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRequest {
    pub url: String,
    pub mode: String, // "video" | "audio"
    pub format: String,
    pub quality: String,
    pub fps: String,
    #[serde(default)]
    pub probed: Option<ProbedMedia>,
    #[serde(default)]
    pub playlist_id: Option<String>,
    #[serde(default)]
    pub playlist_title: Option<String>,
    #[serde(default)]
    pub playlist_index: Option<u32>,
    #[serde(default)]
    pub playlist_total: Option<u32>,
    #[serde(default)]
    pub season_number: Option<u32>,
    #[serde(default)]
    pub episode_number: Option<u32>,
    #[serde(default)]
    pub server_label: Option<String>,
    #[serde(default)]
    pub coflix: Option<CoflixResolveSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MediaMeta {
    pub uploader: Option<String>,
    pub view_count: Option<u64>,
    pub like_count: Option<u64>,
    pub duration_secs: Option<f64>,
    pub release_year: Option<String>,
    pub genre: Option<String>,
    pub extractor: Option<String>,
    pub aspect_ratio: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadItem {
    pub id: String,
    pub url: String,
    pub title: String,
    pub thumbnail: Option<String>,
    pub mode: String,
    pub format: String,
    pub quality: String,
    pub fps: String,
    pub status: String, // queued | fetching_info | downloading | encoding | completed | error | cancelled
    pub progress: f64,
    pub speed: Option<String>,
    pub eta: Option<String>,
    pub stage_label: Option<String>,
    pub output_path: Option<String>,
    pub output_dir: String,
    pub file_size: Option<u64>,
    pub error: Option<String>,
    pub meta: MediaMeta,
    #[serde(default)]
    pub card_colors: Option<CardColors>,
    #[serde(default)]
    pub referer: Option<String>,
    #[serde(default)]
    pub custom_filename: Option<String>,
    #[serde(default)]
    pub job_kind: Option<String>,
    #[serde(default)]
    pub save_next_to_source: Option<bool>,
    #[serde(default)]
    pub playlist_id: Option<String>,
    #[serde(default)]
    pub playlist_title: Option<String>,
    #[serde(default)]
    pub playlist_index: Option<u32>,
    #[serde(default)]
    pub playlist_total: Option<u32>,
    #[serde(default)]
    pub season_number: Option<u32>,
    #[serde(default)]
    pub episode_number: Option<u32>,
    #[serde(default)]
    pub server_label: Option<String>,
    #[serde(default)]
    pub coflix: Option<CoflixResolveSpec>,
    pub created_at: String,
    pub completed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub name: String,
    pub installed: bool,
    pub version: Option<String>,
    pub path: Option<String>,
    pub source: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsStatus {
    pub ytdlp: ToolInfo,
    pub ffmpeg: ToolInfo,
    pub js_runtime: ToolInfo,
    pub ffprobe_path: Option<String>,
    pub cpu_threads: u32,
    pub config_dir: String,
    pub managed_bin_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateLogEvent {
    pub tool: String,
    pub line: String,
    pub done: bool,
    pub success: Option<bool>,
}
