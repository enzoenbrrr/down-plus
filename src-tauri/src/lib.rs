pub mod coflix;
mod colors;
mod converter;
pub mod downloader;
pub mod hls;
pub mod http_range;
pub mod models;
pub mod sharecloudy;
mod storage;
mod thumbnail;
pub mod tools;

use downloader::DownloadManager;
use models::{
    AppSettings, CardColors, CoflixServer, ConversionRequest, DownloadItem, DownloadRequest,
    LocalMediaInfo, ProbedMedia, ToolsStatus,
};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, State};
use tokio::sync::RwLock;

struct AppState {
    settings: RwLock<AppSettings>,
    downloads: Arc<DownloadManager>,
}

#[tauri::command]
async fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    Ok(state.settings.read().await.clone())
}

#[tauri::command]
async fn save_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    let mut sanitized = settings;
    sanitized.language = storage::sanitize_language(&sanitized.language);
    if sanitized.output_dir.trim().is_empty() {
        sanitized.output_dir = storage::default_downloads_dir();
    }
    sanitized.thread_count = sanitized.thread_count.clamp(1, 32);
    sanitized.max_concurrent_downloads = sanitized.max_concurrent_downloads.clamp(1, 6);

    let to_save = sanitized.clone();
    tokio::task::spawn_blocking(move || storage::save_settings(&to_save))
        .await
        .map_err(|e| format!("Erreur sauvegarde paramètres : {e}"))??;

    {
        let mut current = state.settings.write().await;
        if current.max_concurrent_downloads != sanitized.max_concurrent_downloads {
            state
                .downloads
                .update_concurrency(sanitized.max_concurrent_downloads)
                .await;
        }
        if current.custom_ytdlp_path != sanitized.custom_ytdlp_path
            || current.custom_ffmpeg_path != sanitized.custom_ffmpeg_path
        {
            tools::invalidate_binary_cache();
        }
        *current = sanitized.clone();
    }
    Ok(sanitized)
}

#[tauri::command]
fn get_default_downloads_dir() -> String {
    storage::default_downloads_dir()
}

#[tauri::command]
async fn list_downloads(state: State<'_, AppState>) -> Result<Vec<DownloadItem>, String> {
    Ok(state.downloads.list().await)
}

#[tauri::command]
async fn probe_media(
    app: AppHandle,
    state: State<'_, AppState>,
    url: String,
) -> Result<ProbedMedia, String> {
    let settings = state.settings.read().await.clone();
    downloader::probe_media_before_download(Some(&app), &url, &settings).await
}

#[tauri::command]
async fn extract_thumbnail_colors(url: String) -> Option<CardColors> {
    colors::extract_card_colors_from_url(&url).await
}

#[tauri::command]
async fn start_download(
    app: AppHandle,
    state: State<'_, AppState>,
    request: DownloadRequest,
) -> Result<DownloadItem, String> {
    let settings = state.settings.read().await.clone();
    state.downloads.start_download(app, request, settings).await
}

#[tauri::command]
async fn start_playlist_downloads(
    app: AppHandle,
    state: State<'_, AppState>,
    requests: Vec<DownloadRequest>,
    playlist_title: Option<String>,
) -> Result<Vec<DownloadItem>, String> {
    let settings = state.settings.read().await.clone();
    state
        .downloads
        .start_playlist_downloads(app, requests, playlist_title, settings)
        .await
}

#[tauri::command]
async fn cancel_playlist(
    app: AppHandle,
    state: State<'_, AppState>,
    playlist_id: String,
) -> Result<(), String> {
    state.downloads.cancel_playlist(&app, &playlist_id).await
}

#[tauri::command]
async fn coflix_load_season_servers(
    app: AppHandle,
    page_url: String,
    base_url: String,
    post_id: i64,
    tmdb_id: String,
    season: u32,
    episode_numbers: Vec<u32>,
) -> Result<(), String> {
    coflix::load_season_servers_cmd(
        app,
        page_url,
        base_url,
        post_id,
        tmdb_id,
        season,
        episode_numbers,
    )
    .await
}

#[tauri::command]
async fn coflix_resolve_episode_servers(
    base_url: String,
    post_id: i64,
    tmdb_id: String,
    season: u32,
    episode: u32,
    tid: i64,
) -> Result<(i64, Vec<CoflixServer>), String> {
    coflix::resolve_single_episode_servers_cmd(base_url, post_id, tmdb_id, season, episode, tid)
        .await
}

#[tauri::command]
async fn probe_local_media(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<Vec<LocalMediaInfo>, String> {
    let settings = state.settings.read().await.clone();
    converter::probe_local_media_batch(paths, &settings).await
}

#[tauri::command]
async fn start_conversion(
    app: AppHandle,
    state: State<'_, AppState>,
    request: ConversionRequest,
) -> Result<DownloadItem, String> {
    let settings = state.settings.read().await.clone();
    state.downloads.start_conversion(app, request, settings).await
}

#[tauri::command]
async fn cancel_download(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    state.downloads.cancel_item(&app, &id).await
}

#[tauri::command]
async fn remove_download(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    state.downloads.remove_item(&app, &id).await
}

#[tauri::command]
async fn clear_completed_downloads(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.downloads.clear_completed(&app).await
}

#[tauri::command]
async fn get_tools_status(state: State<'_, AppState>) -> Result<ToolsStatus, String> {
    let settings = state.settings.read().await.clone();
    Ok(tools::get_tools_status(&settings).await)
}

#[tauri::command]
async fn check_tools_updates(state: State<'_, AppState>) -> Result<ToolsStatus, String> {
    let settings = state.settings.read().await.clone();
    tools::check_tools_updates(&settings).await
}

#[tauri::command]
async fn update_ytdlp(app: AppHandle, state: State<'_, AppState>) -> Result<ToolsStatus, String> {
    let settings = state.settings.read().await.clone();
    tools::update_ytdlp(&app, &settings).await
}

#[tauri::command]
async fn update_ffmpeg(app: AppHandle, state: State<'_, AppState>) -> Result<ToolsStatus, String> {
    let settings = state.settings.read().await.clone();
    tools::update_ffmpeg(&app, &settings).await
}

#[tauri::command]
async fn install_deno(app: AppHandle, state: State<'_, AppState>) -> Result<ToolsStatus, String> {
    let settings = state.settings.read().await.clone();
    tools::install_deno(&app, &settings).await
}

#[tauri::command]
async fn clear_ytdlp_cache(state: State<'_, AppState>) -> Result<String, String> {
    let settings = state.settings.read().await.clone();
    tools::clear_ytdlp_cache(&settings).await
}

#[tauri::command]
async fn open_media_file(app: AppHandle, path: String) -> Result<(), String> {
    let file_path = PathBuf::from(&path);
    let exists = tokio::fs::try_exists(&file_path).await.unwrap_or(false);
    if !exists {
        return Err("Le fichier est introuvable sur le disque.".to_string());
    }
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| format!("Impossible d'ouvrir le fichier : {e}"))
}

fn resolve_reveal_directory(
    target: &std::path::Path,
    fallback_dir: Option<&str>,
    configured_output_dir: &str,
) -> PathBuf {
    if target.is_dir() {
        return target.to_path_buf();
    }
    if let Some(parent) = target.parent().filter(|p| p.is_dir()) {
        return parent.to_path_buf();
    }
    if let Some(fb) = fallback_dir.map(str::trim).filter(|s| !s.is_empty()) {
        let fb_path = PathBuf::from(fb);
        if fb_path.is_dir() {
            return fb_path;
        }
    }
    let configured = configured_output_dir.trim();
    if !configured.is_empty() {
        let cfg_path = PathBuf::from(configured);
        if cfg_path.is_dir() {
            return cfg_path;
        }
    }
    if let Some(fb) = fallback_dir.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(fb);
    }
    if !configured.is_empty() {
        return PathBuf::from(configured);
    }
    PathBuf::from(storage::default_downloads_dir())
}

#[cfg(windows)]
fn normalize_windows_explorer_path(path: &std::path::Path) -> String {
    let raw = path.to_string_lossy().replace('/', "\\");
    raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_string()
}

#[tauri::command]
async fn reveal_in_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    fallback_dir: Option<String>,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;

    let target = PathBuf::from(path.trim());
    let configured_output_dir = state.settings.read().await.output_dir.clone();

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        if target.is_file() {
            let file_for_reveal = target.clone();
            let reveal_res = tokio::task::spawn_blocking(move || {
                tauri_plugin_opener::reveal_item_in_dir(&file_for_reveal)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|res| res.map_err(|e| e.to_string()));

            if reveal_res.is_ok() {
                return Ok(());
            }

            // Fallback: invoke explorer.exe with raw_arg so quotes wrap ONLY the path
            // (`/select,"C:\path\file.mp4"`). Using `.arg("/select,...")` wraps the
            // entire flag+path in quotes when spaces exist, which makes Explorer fail
            // and fall back to opening the user's Documents folder.
            let clean = normalize_windows_explorer_path(&target);
            if !clean.contains(',')
                && std::process::Command::new("explorer.exe")
                    .raw_arg(format!("/select,\"{clean}\""))
                    .spawn()
                    .is_ok()
            {
                return Ok(());
            }

            if let Some(parent) = target.parent().filter(|p| p.is_dir()) {
                let parent_clean = normalize_windows_explorer_path(parent);
                if app.opener().open_path(&parent_clean, None::<&str>).is_ok() {
                    return Ok(());
                }
            }
            return Err(format!(
                "Impossible d'ouvrir l'Explorateur : {}",
                reveal_res.unwrap_err()
            ));
        }

        let dir = resolve_reveal_directory(&target, fallback_dir.as_deref(), &configured_output_dir);
        if !dir.exists() {
            let _ = std::fs::create_dir_all(&dir);
        }
        if !dir.is_dir() {
            return Err("Le dossier est introuvable sur le disque.".to_string());
        }
        let dir_clean = normalize_windows_explorer_path(&dir);
        if app.opener().open_path(&dir_clean, None::<&str>).is_ok() {
            return Ok(());
        }
        std::process::Command::new("explorer.exe")
            .raw_arg(format!("\"{dir_clean}\""))
            .spawn()
            .map_err(|e| format!("Impossible d'ouvrir le dossier : {e}"))?;
        return Ok(());
    }

    #[cfg(not(windows))]
    {
        if target.is_file() {
            app.opener()
                .reveal_item_in_dir(&target)
                .map_err(|e| format!("Impossible d'ouvrir le dossier : {e}"))?;
            return Ok(());
        }
        let dir = resolve_reveal_directory(&target, fallback_dir.as_deref(), &configured_output_dir);
        app.opener()
            .open_path(dir.to_string_lossy().to_string(), None::<&str>)
            .map_err(|e| format!("Impossible d'ouvrir le dossier : {e}"))?;
        Ok(())
    }
}

#[tauri::command]
async fn open_external_url(app: AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| format!("Impossible d'ouvrir le lien : {e}"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let initial_settings = storage::load_settings();
    let max_concurrent = initial_settings.max_concurrent_downloads;
    let default_output_dir = initial_settings.output_dir.clone();
    let downloads = Arc::new(DownloadManager::new(max_concurrent, &default_output_dir));
    let downloads_for_exit = Arc::clone(&downloads);
    let state = AppState {
        settings: RwLock::new(initial_settings),
        downloads,
    };

    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init());

    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }

    let app = builder
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            get_default_downloads_dir,
            list_downloads,
            probe_media,
            probe_local_media,
            extract_thumbnail_colors,
            start_download,
            start_playlist_downloads,
            cancel_playlist,
            coflix_load_season_servers,
            coflix_resolve_episode_servers,
            start_conversion,
            cancel_download,
            remove_download,
            clear_completed_downloads,
            get_tools_status,
            check_tools_updates,
            update_ytdlp,
            update_ffmpeg,
            install_deno,
            clear_ytdlp_cache,
            open_media_file,
            reveal_in_folder,
            open_external_url,
        ])
        .build(tauri::generate_context!())
        .expect("error while building DOWN+");

    app.run(move |_app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            downloads_for_exit.shutdown_all_blocking();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use uuid::Uuid;

    #[test]
    fn resolve_reveal_directory_prefers_existing_parent_and_configured_dir() {
        let root = std::env::temp_dir().join(format!("downplus-reveal-{}", Uuid::new_v4()));
        let custom_dir = root.join("Mes Videos Perso");
        let fallback_dir = root.join("Autre Dossier");
        fs::create_dir_all(&custom_dir).unwrap();
        fs::create_dir_all(&fallback_dir).unwrap();

        // Missing file inside an existing custom directory -> opens that custom directory
        let missing_file = custom_dir.join("Film Complet (1080p).mp4");
        assert_eq!(
            resolve_reveal_directory(
                &missing_file,
                Some(&fallback_dir.to_string_lossy()),
                &fallback_dir.to_string_lossy()
            ),
            custom_dir
        );

        // Missing path with missing parent -> uses existing fallback_dir
        let gone_file = root.join("Deleted Folder").join("video.mp4");
        assert_eq!(
            resolve_reveal_directory(
                &gone_file,
                Some(&fallback_dir.to_string_lossy()),
                &custom_dir.to_string_lossy()
            ),
            fallback_dir
        );

        // Missing path and missing fallback -> uses configured Settings output_dir
        assert_eq!(
            resolve_reveal_directory(
                &gone_file,
                Some(&root.join("NoSuchDir").to_string_lossy()),
                &custom_dir.to_string_lossy()
            ),
            custom_dir
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn normalize_windows_explorer_path_strips_verbatim_and_fixes_slashes() {
        assert_eq!(
            normalize_windows_explorer_path(std::path::Path::new(r"\\?\D:\Mes Vidéos/Film 1.mp4")),
            r"D:\Mes Vidéos\Film 1.mp4"
        );
    }
}
