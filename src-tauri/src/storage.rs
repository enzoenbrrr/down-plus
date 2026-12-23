use crate::models::{AppSettings, DownloadItem};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static CONFIG_DIR: OnceLock<PathBuf> = OnceLock::new();
static BIN_DIR: OnceLock<PathBuf> = OnceLock::new();
static TMP_ROOT_DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn app_config_dir() -> PathBuf {
    let dir = CONFIG_DIR.get_or_init(|| {
        let base = dirs::config_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let dir = base.join("DOWN+");
        if !dir.exists() {
            let legacy = base.join("Kino");
            let _ = fs::create_dir_all(&dir);
            // Migrate existing settings/history smoothly if upgrading from Kino
            for fname in ["settings.json", "history.json"] {
                let src = legacy.join(fname);
                let dst = dir.join(fname);
                if src.is_file() && !dst.exists() {
                    let _ = fs::copy(&src, &dst);
                }
            }
        } else {
            let _ = fs::create_dir_all(&dir);
        }
        dir
    });
    if !dir.exists() {
        let _ = fs::create_dir_all(dir);
    }
    dir.clone()
}

pub fn managed_bin_dir() -> PathBuf {
    let dir = BIN_DIR.get_or_init(|| {
        let base = dirs::data_local_dir()
            .or_else(dirs::config_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let dir = base.join("DOWN+").join("bin");
        let _ = fs::create_dir_all(&dir);
        dir
    });
    if !dir.exists() {
        let _ = fs::create_dir_all(dir);
    }
    dir.clone()
}

pub fn temp_downloads_root() -> PathBuf {
    let dir = TMP_ROOT_DIR.get_or_init(|| {
        let base = dirs::data_local_dir()
            .or_else(dirs::config_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let dir = base.join("DOWN+").join("tmp");
        let _ = fs::create_dir_all(&dir);
        dir
    });
    if !dir.exists() {
        let _ = fs::create_dir_all(dir);
    }
    dir.clone()
}

pub fn default_downloads_dir() -> String {
    dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
        .unwrap_or_else(|| PathBuf::from("."))
        .to_string_lossy()
        .to_string()
}

pub fn detect_cpu_threads() -> u32 {
    std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(8)
}

pub fn sanitize_language(lang: &str) -> String {
    let lower = lang.trim().to_lowercase();
    if lower == "en" || lower.starts_with("en-") || lower.starts_with("en_") {
        "en".to_string()
    } else if lower == "ru" || lower.starts_with("ru-") || lower.starts_with("ru_") {
        "ru".to_string()
    } else {
        "fr".to_string()
    }
}

pub fn default_settings() -> AppSettings {
    let cpus = detect_cpu_threads();
    AppSettings {
        language: "fr".to_string(),
        reduced_animations: false,
        output_dir: default_downloads_dir(),
        default_video_format: "MP4".to_string(),
        default_audio_format: "MP3".to_string(),
        default_video_quality: "Max".to_string(),
        default_fps: "Max".to_string(),
        default_audio_bitrate: "320 kbps".to_string(),
        multithreading_enabled: true,
        thread_count: cpus.clamp(4, 16),
        max_concurrent_downloads: 3,
        cookies_browser: None,
        custom_ytdlp_path: None,
        custom_ffmpeg_path: None,
    }
}

fn settings_file() -> PathBuf {
    app_config_dir().join("settings.json")
}

fn history_file() -> PathBuf {
    app_config_dir().join("history.json")
}

/// Writes a file atomically via a sibling temporary file + rename so crashes or power loss
/// never leave a truncated 0-byte settings.json / history.json behind.
fn write_file_atomic(path: &Path, content: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp_name = format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("data"),
        uuid::Uuid::new_v4()
    );
    let tmp_path = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(tmp_name);

    fs::write(&tmp_path, content)
        .map_err(|e| format!("Impossible d'écrire le fichier temporaire : {e}"))?;

    if fs::rename(&tmp_path, path).is_err() {
        // On Windows, rename over an existing file can fail if AV transiently inspects it;
        // fall back cleanly to remove + rename, and clean up tmp on error.
        let _ = fs::remove_file(path);
        if let Err(e) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("Impossible d'enregistrer le fichier : {e}"));
        }
    }
    Ok(())
}

pub fn load_settings() -> AppSettings {
    let path = settings_file();
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(mut parsed) = serde_json::from_str::<AppSettings>(&raw) {
            parsed.language = sanitize_language(&parsed.language);
            if parsed.output_dir.trim().is_empty() {
                parsed.output_dir = default_downloads_dir();
            }
            parsed.thread_count = parsed.thread_count.clamp(1, 32);
            parsed.max_concurrent_downloads = parsed.max_concurrent_downloads.clamp(1, 6);
            return parsed;
        }
    }
    let defaults = default_settings();
    let _ = save_settings(&defaults);
    defaults
}

pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    let path = settings_file();
    let json = serde_json::to_string_pretty(settings)
        .map_err(|e| format!("Erreur de sérialisation des paramètres : {e}"))?;
    write_file_atomic(&path, json.as_bytes())
        .map_err(|e| format!("Impossible d'enregistrer les paramètres : {e}"))
}

pub fn load_history() -> Vec<DownloadItem> {
    let path = history_file();
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(mut items) = serde_json::from_str::<Vec<DownloadItem>>(&raw) {
            for item in &mut items {
                if matches!(
                    item.status.as_str(),
                    "queued" | "fetching_info" | "downloading" | "encoding"
                ) {
                    item.status = "cancelled".to_string();
                    item.stage_label = Some("Interrompu lors de la fermeture".to_string());
                }
            }
            return items;
        }
    }
    Vec::new()
}

pub fn save_history(items: &[DownloadItem]) -> Result<(), String> {
    let path = history_file();
    // Compact JSON keeps history.json ~3x smaller and faster to write/parse
    let json = serde_json::to_string(items)
        .map_err(|e| format!("Erreur de sérialisation de l'historique : {e}"))?;
    write_file_atomic(&path, json.as_bytes())
        .map_err(|e| format!("Impossible d'enregistrer l'historique : {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_language_supports_fr_en_ru_and_falls_back_to_fr() {
        assert_eq!(sanitize_language("fr"), "fr");
        assert_eq!(sanitize_language("FR-fr"), "fr");
        assert_eq!(sanitize_language("en"), "en");
        assert_eq!(sanitize_language("en-US"), "en");
        assert_eq!(sanitize_language("ru"), "ru");
        assert_eq!(sanitize_language("RU-ru"), "ru");
        assert_eq!(sanitize_language("de"), "fr");
        assert_eq!(sanitize_language(""), "fr");
    }

    #[test]
    fn legacy_settings_without_language_default_to_fr() {
        let legacy_json = r#"{
            "outputDir": "C:\\Downloads",
            "defaultVideoFormat": "MP4",
            "defaultAudioFormat": "MP3",
            "defaultVideoQuality": "Max",
            "defaultFps": "Max",
            "defaultAudioBitrate": "320 kbps",
            "multithreadingEnabled": true,
            "threadCount": 8,
            "maxConcurrentDownloads": 3,
            "cookiesBrowser": null,
            "customYtdlpPath": null,
            "customFfmpegPath": null
        }"#;
        let parsed: AppSettings = serde_json::from_str(legacy_json).expect("valid legacy JSON");
        assert_eq!(parsed.language, "fr");
    }
}
