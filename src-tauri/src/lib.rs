mod colors;
mod converter;
mod downloader;
mod models;
mod sharecloudy;
mod storage;
mod thumbnail;
mod tools;

use downloader::DownloadManager;
use models::{
    AppSettings, CardColors, ConversionRequest, DownloadItem, DownloadRequest, LocalMediaInfo,
    ProbedMedia, ToolsStatus,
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

#[tauri::command]
async fn reveal_in_folder(path: String, fallback_dir: Option<String>) -> Result<(), String> {
    let target = PathBuf::from(&path);
    #[cfg(windows)]
    {
        if target.is_file() {
            std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", target.display()))
                .spawn()
                .map_err(|e| format!("Impossible d'ouvrir l'Explorateur : {e}"))?;
            return Ok(());
        }
        let dir = if target.is_dir() {
            target
        } else if let Some(fb) = fallback_dir.filter(|s| !s.trim().is_empty()) {
            PathBuf::from(fb)
        } else {
            target
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(storage::default_downloads_dir()))
        };
        if !dir.exists() {
            let _ = std::fs::create_dir_all(&dir);
        }
        if !dir.is_dir() {
            return Err("Le dossier est introuvable sur le disque.".to_string());
        }
        std::process::Command::new("explorer.exe")
            .arg(dir)
            .spawn()
            .map_err(|e| format!("Impossible d'ouvrir le dossier : {e}"))?;
        return Ok(());
    }

    #[cfg(not(windows))]
    {
        let _ = (target, fallback_dir);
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
