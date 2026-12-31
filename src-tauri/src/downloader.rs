use crate::colors::extract_card_colors_from_url;
use crate::converter::{
    build_conversion_plan, extract_jpeg_frame_bytes, format_eta_seconds,
    parse_ffmpeg_speed_multiplier, probe_local_media_file,
};
use crate::models::{
    AppSettings, CardColors, ConversionRequest, DownloadItem, DownloadRequest, LocalMediaInfo,
    MediaMeta, PlaylistMediaData, PlaylistVideoItem, ProbePartialEvent, ProbedMedia,
};
use crate::storage::{load_history, save_history, temp_downloads_root};
use crate::thumbnail::{
    ensure_embedded_thumbnail, ensure_embedded_thumbnail_from_bytes, CoverMetadata,
};
use crate::tools::{
    clear_ytdlp_cache, hidden_tokio_command, resolve_binary, resolve_js_runtime,
    shared_browser_client,
};
use chrono::Utc;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::sync::{mpsc, Mutex, OwnedSemaphorePermit, RwLock, Semaphore};
use uuid::Uuid;

const CROSS_DRIVE_TMP_FOLDER: &str = ".downplus-tmp";

pub struct DownloadManager {
    pub items: RwLock<Vec<DownloadItem>>,
    pub active_pids: Mutex<HashMap<String, u32>>,
    pub active_cancel_flags: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub active_staging_dirs: Mutex<HashMap<String, PathBuf>>,
    pub cancelled: Mutex<HashSet<String>>,
    pub semaphore: RwLock<Arc<Semaphore>>,
    /// Serializes playlist / series episode downloads strictly 1-by-1 so 100% of
    /// bandwidth and connection slots focus on one episode at a time and CDN tokens stay fresh.
    pub playlist_serial_lock: Arc<Mutex<()>>,
}

impl DownloadManager {
    pub fn new(max_concurrent: u32, default_output_dir: &str) -> Self {
        let initial_items = load_history();
        // Run orphan staging cleanup asynchronously off the startup path so window launch is instant
        let out_dir_owned = default_output_dir.to_string();
        let history_dirs: Vec<String> = initial_items
            .iter()
            .map(|i| i.output_dir.clone())
            .collect();
        std::thread::spawn(move || {
            cleanup_orphaned_staging_dirs_from_paths(&out_dir_owned, &history_dirs);
        });
        Self {
            items: RwLock::new(initial_items),
            active_pids: Mutex::new(HashMap::new()),
            active_cancel_flags: Mutex::new(HashMap::new()),
            active_staging_dirs: Mutex::new(HashMap::new()),
            cancelled: Mutex::new(HashSet::new()),
            semaphore: RwLock::new(Arc::new(Semaphore::new(max_concurrent.clamp(1, 6) as usize))),
            playlist_serial_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Synchronously kills active download processes and removes all staging temp folders on app exit.
    pub fn shutdown_all_blocking(&self) {
        let flags: Vec<Arc<AtomicBool>> = self
            .active_cancel_flags
            .blocking_lock()
            .drain()
            .map(|(_, flag)| flag)
            .collect();
        for flag in flags {
            flag.store(true, Ordering::Relaxed);
        }

        let pids: Vec<u32> = self
            .active_pids
            .blocking_lock()
            .drain()
            .map(|(_, pid)| pid)
            .collect();

        for pid in pids {
            kill_process_tree_blocking(pid);
        }

        let staging_dirs: Vec<PathBuf> = self
            .active_staging_dirs
            .blocking_lock()
            .drain()
            .map(|(_, dir)| dir)
            .collect();

        for dir in staging_dirs {
            cleanup_staging_dir_blocking(&dir);
        }

        let mut list = self.items.blocking_write();
        let mut changed = false;
        for item in list.iter_mut() {
            if matches!(
                item.status.as_str(),
                "queued" | "fetching_info" | "downloading" | "encoding"
            ) {
                item.status = "cancelled".to_string();
                item.stage_label = Some("Interrompu".to_string());
                item.speed = None;
                item.eta = None;
                changed = true;
            }
        }
        if changed {
            let _ = save_history(&list);
        }
    }

    pub async fn update_concurrency(&self, max_concurrent: u32) {
        let mut sem = self.semaphore.write().await;
        *sem = Arc::new(Semaphore::new(max_concurrent.clamp(1, 6) as usize));
    }

    pub async fn list(&self) -> Vec<DownloadItem> {
        self.items.read().await.clone()
    }

    async fn upsert_and_emit(&self, app: &AppHandle, item: &DownloadItem, persist: bool) {
        if self.cancelled.lock().await.contains(&item.id) {
            return;
        }
        let snapshot_to_save = {
            let mut list = self.items.write().await;
            if let Some(existing) = list.iter_mut().find(|x| x.id == item.id) {
                *existing = item.clone();
            } else {
                list.insert(0, item.clone());
            }
            if persist {
                Some(list.clone())
            } else {
                None
            }
        };
        // Emit immediately for instant UI responsiveness, then persist off-lock on blocking thread pool
        let _ = app.emit("download-updated", item);
        if let Some(snapshot) = snapshot_to_save {
            let _ = tokio::task::spawn_blocking(move || save_history(&snapshot)).await;
        }
    }

    pub async fn remove_item(&self, app: &AppHandle, id: &str) -> Result<(), String> {
        let was_active = self.cancel_item_inner(app, id, false).await?;
        let snapshot = {
            let mut list = self.items.write().await;
            list.retain(|x| x.id != id);
            list.clone()
        };
        // Keep `id` in `self.cancelled` while an active pipeline task is still unwinding so
        // it cannot skip `is_cancelled()` and resurrect a phantom error card after removal.
        if !was_active {
            self.cancelled.lock().await.remove(id);
        }
        tokio::task::spawn_blocking(move || save_history(&snapshot))
            .await
            .map_err(|e| format!("Erreur sauvegarde historique : {e}"))??;
        let _ = app.emit("download-removed", id);
        Ok(())
    }

    pub async fn clear_completed(&self, app: &AppHandle) -> Result<(), String> {
        let (snapshot, removed_ids) = {
            let mut list = self.items.write().await;
            let mut removed = Vec::new();
            list.retain(|x| {
                let keep = matches!(
                    x.status.as_str(),
                    "queued" | "fetching_info" | "downloading" | "encoding"
                );
                if !keep {
                    removed.push(x.id.clone());
                }
                keep
            });
            (list.clone(), removed)
        };
        if !removed_ids.is_empty() {
            let mut cancelled = self.cancelled.lock().await;
            for rid in removed_ids {
                cancelled.remove(&rid);
            }
        }
        tokio::task::spawn_blocking(move || save_history(&snapshot))
            .await
            .map_err(|e| format!("Erreur sauvegarde historique : {e}"))??;
        let _ = app.emit("downloads-cleared", true);
        Ok(())
    }

    pub async fn cancel_item(&self, app: &AppHandle, id: &str) -> Result<(), String> {
        let _ = self.cancel_item_inner(app, id, true).await?;
        Ok(())
    }

    pub async fn cancel_playlist(&self, app: &AppHandle, playlist_id: &str) -> Result<(), String> {
        let target_ids: Vec<String> = {
            let list = self.items.read().await;
            list.iter()
                .filter(|item| {
                    item.playlist_id.as_deref() == Some(playlist_id)
                        && matches!(
                            item.status.as_str(),
                            "queued" | "fetching_info" | "downloading" | "encoding"
                        )
                })
                .map(|item| item.id.clone())
                .collect()
        };
        for id in target_ids {
            let _ = self.cancel_item_inner(app, &id, true).await;
        }
        Ok(())
    }

    async fn cancel_item_inner(
        &self,
        app: &AppHandle,
        id: &str,
        emit_cancelled_state: bool,
    ) -> Result<bool, String> {
        {
            let mut cancelled = self.cancelled.lock().await;
            cancelled.insert(id.to_string());
        }

        if let Some(flag) = self.active_cancel_flags.lock().await.remove(id) {
            flag.store(true, Ordering::Relaxed);
        }

        let pid_opt = {
            let mut pids = self.active_pids.lock().await;
            pids.remove(id)
        };

        if let Some(pid) = pid_opt {
            kill_process_tree(pid).await;
        }

        let staging_opt = {
            let dirs = self.active_staging_dirs.lock().await;
            dirs.get(id).cloned()
        };

        let had_active_resources = pid_opt.is_some() || staging_opt.is_some();

        if let Some(staging_dir) = staging_opt {
            cleanup_staging_dir_with_retries(&staging_dir).await;
            self.active_staging_dirs.lock().await.remove(id);
        }

        let (was_active_status, updated, snapshot_to_save) = {
            let mut list = self.items.write().await;
            if let Some(item) = list.iter_mut().find(|x| x.id == id) {
                if matches!(
                    item.status.as_str(),
                    "queued" | "fetching_info" | "downloading" | "encoding"
                ) {
                    item.status = "cancelled".to_string();
                    item.stage_label = Some("Annulé".to_string());
                    item.speed = None;
                    item.eta = None;
                    let clone = item.clone();
                    (true, Some(clone), Some(list.clone()))
                } else {
                    (false, None, None)
                }
            } else {
                (false, None, None)
            }
        };

        if emit_cancelled_state {
            if let Some(item) = updated {
                let _ = app.emit("download-updated", &item);
            }
            if let Some(snapshot) = snapshot_to_save {
                let _ = tokio::task::spawn_blocking(move || save_history(&snapshot)).await;
            }
        }
        Ok(had_active_resources || was_active_status)
    }

    async fn cleanup_download_staging(&self, id: &str, staging_dir: &Path) {
        cleanup_staging_dir_with_retries(staging_dir).await;
        self.active_staging_dirs.lock().await.remove(id);
        self.cancelled.lock().await.remove(id);
    }

    pub async fn is_cancelled(&self, id: &str) -> bool {
        self.cancelled.lock().await.contains(id)
    }

    fn build_download_item_from_request(
        req: &DownloadRequest,
        settings: &AppSettings,
    ) -> Result<(DownloadItem, bool, Option<u64>), String> {
        let cleaned_url = clean_input_url(&req.url);
        if cleaned_url.is_empty() {
            return Err("Veuillez coller un lien valide.".to_string());
        }
        if !cleaned_url.starts_with("http://") && !cleaned_url.starts_with("https://") {
            return Err("Le lien doit commencer par http:// ou https://".to_string());
        }

        let fallback_title = derive_fallback_title(&cleaned_url);
        let is_hls = is_hls_url(&cleaned_url);
        let has_probed = req.probed.as_ref().is_some_and(|p| {
            // Flat-playlist items (e.g. YouTube playlists) carry pre-populated title/thumbnail/duration
            // for immediate UI display, but have no stream formats cached yet; allow Phase 1 just-in-time
            // probing so our native HTTP Range engine and exact file sizes work at full speed.
            !p.available_qualities.is_empty()
                || !p.video_sizes.is_empty()
                || !p.audio_sizes.is_empty()
                || req.coflix.is_some()
                || crate::sharecloudy::is_sharecloudy_iframe_url(&cleaned_url)
                || is_hls
        });

        let (
            initial_title,
            initial_thumb,
            initial_meta,
            initial_colors,
            initial_referer,
            initial_custom_filename,
            resolved_quality,
            resolved_fps,
            initial_file_size,
            estimated_audio_bytes,
        ) = match req.probed.clone() {
            Some(p) => {
                let q = if req.mode == "video" && req.quality.eq_ignore_ascii_case("max") {
                    p.max_quality.clone().unwrap_or_else(|| req.quality.clone())
                } else {
                    req.quality.clone()
                };
                let f = if req.mode == "video" && req.fps.eq_ignore_ascii_case("max") {
                    p.fps_by_quality
                        .get(&q)
                        .and_then(|list| list.first())
                        .cloned()
                        .or_else(|| p.max_fps.clone())
                        .unwrap_or_else(|| req.fps.clone())
                } else {
                    req.fps.clone()
                };
                let est_size = resolve_probed_estimated_size(
                    &p.video_sizes,
                    &p.audio_sizes,
                    &req.mode,
                    &q,
                    &f,
                    &req.format,
                );
                let est_audio = p.audio_sizes.get("default").copied();
                (
                    p.title,
                    p.thumbnail,
                    p.meta,
                    p.card_colors,
                    p.referer,
                    p.custom_filename,
                    q,
                    f,
                    est_size,
                    est_audio,
                )
            }
            None => (
                fallback_title,
                None,
                MediaMeta {
                    uploader: extract_domain(&cleaned_url),
                    extractor: if is_hls {
                        Some("HLS / M3U8".to_string())
                    } else {
                        None
                    },
                    ..Default::default()
                },
                None,
                None,
                None,
                req.quality.clone(),
                req.fps.clone(),
                None,
                None,
            ),
        };

        let is_playlist_item = req.playlist_id.is_some();
        let item = DownloadItem {
            id: Uuid::new_v4().to_string(),
            url: cleaned_url,
            title: initial_title,
            thumbnail: initial_thumb,
            mode: req.mode.clone(),
            format: req.format.to_uppercase(),
            quality: resolved_quality,
            fps: resolved_fps,
            status: "queued".to_string(),
            progress: 0.0,
            speed: None,
            eta: None,
            stage_label: Some(if is_playlist_item {
                "En attente dans la file...".to_string()
            } else {
                "En attente...".to_string()
            }),
            output_path: None,
            output_dir: settings.output_dir.clone(),
            file_size: initial_file_size,
            error: None,
            meta: initial_meta,
            card_colors: initial_colors,
            referer: initial_referer,
            custom_filename: initial_custom_filename,
            job_kind: Some("download".to_string()),
            save_next_to_source: None,
            playlist_id: req.playlist_id.clone(),
            playlist_title: req.playlist_title.clone(),
            playlist_index: req.playlist_index,
            playlist_total: req.playlist_total,
            season_number: req.season_number,
            episode_number: req.episode_number,
            server_label: req.server_label.clone(),
            coflix: req.coflix.clone(),
            created_at: Utc::now().to_rfc3339(),
            completed_at: None,
        };

        Ok((item, has_probed, estimated_audio_bytes))
    }

    pub async fn start_download(
        self: &Arc<Self>,
        app: AppHandle,
        req: DownloadRequest,
        settings: AppSettings,
    ) -> Result<DownloadItem, String> {
        let ytdlp_bin = resolve_binary("yt-dlp", settings.custom_ytdlp_path.as_deref())
            .ok_or_else(|| {
                "yt-dlp est introuvable sur cet ordinateur. Installez-le depuis Paramètres → Mises à jour.".to_string()
            })?;
        let ffmpeg_bin = resolve_binary("ffmpeg", settings.custom_ffmpeg_path.as_deref());

        let (item, has_probed, estimated_audio_bytes) =
            Self::build_download_item_from_request(&req, &settings)?;

        self.upsert_and_emit(&app, &item, true).await;
        let created = item.clone();

        let manager = Arc::clone(self);
        let ytdlp_path = ytdlp_bin.path;
        let ffmpeg_path = ffmpeg_bin.map(|b| b.path);
        let serialize_episode =
            item.playlist_id.is_some() || item.episode_number.is_some() || item.coflix.is_some();

        tokio::spawn(async move {
            let _serial_guard = if serialize_episode {
                Some(manager.playlist_serial_lock.lock().await)
            } else {
                None
            };
            if manager.is_cancelled(&item.id).await {
                return;
            }
            Arc::clone(&manager)
                .execute_download_pipeline(
                    app,
                    item,
                    settings,
                    ytdlp_path,
                    ffmpeg_path,
                    has_probed,
                    estimated_audio_bytes,
                    None,
                    None,
                )
                .await;
        });

        Ok(created)
    }

    /// Atomically enqueues an ordered playlist of downloads (e.g. multiple episodes/seasons),
    /// persisting once and executing episodes strictly 1-by-1 in FIFO order so each episode
    /// receives 100% of available bandwidth/connections and fresh signed CDN tokens.
    pub async fn start_playlist_downloads(
        self: &Arc<Self>,
        app: AppHandle,
        requests: Vec<DownloadRequest>,
        playlist_title: Option<String>,
        settings: AppSettings,
    ) -> Result<Vec<DownloadItem>, String> {
        if requests.is_empty() {
            return Ok(Vec::new());
        }

        let ytdlp_bin = resolve_binary("yt-dlp", settings.custom_ytdlp_path.as_deref())
            .ok_or_else(|| {
                "yt-dlp est introuvable sur cet ordinateur. Installez-le depuis Paramètres → Mises à jour.".to_string()
            })?;
        let ffmpeg_bin = resolve_binary("ffmpeg", settings.custom_ffmpeg_path.as_deref());

        let playlist_id = if requests.len() > 1 {
            Some(Uuid::new_v4().to_string())
        } else {
            None
        };
        let total = requests.len() as u32;

        let mut prepared: Vec<(DownloadItem, bool, Option<u64>)> =
            Vec::with_capacity(requests.len());

        for (idx, mut req) in requests.into_iter().enumerate() {
            if let Some(ref pid) = playlist_id {
                req.playlist_id = Some(pid.clone());
                req.playlist_title = playlist_title.clone().or(req.playlist_title);
                req.playlist_index = Some((idx + 1) as u32);
                req.playlist_total = Some(total);
            }
            let entry = Self::build_download_item_from_request(&req, &settings)?;
            prepared.push(entry);
        }

        let created_items: Vec<DownloadItem> =
            prepared.iter().map(|(item, _, _)| item.clone()).collect();

        // Insert all playlist items in one lock + persist once on disk
        let snapshot_to_save = {
            let mut list = self.items.write().await;
            for item in created_items.iter().rev() {
                list.insert(0, item.clone());
            }
            list.clone()
        };
        for item in &created_items {
            let _ = app.emit("download-updated", item);
        }
        let _ = tokio::task::spawn_blocking(move || save_history(&snapshot_to_save)).await;

        // Strictly sequential 1-by-1 FIFO queue runner with 1-ahead background pre-probing
        // for YouTube playlists & Mixes: while video N downloads, video N+1's yt-dlp metadata
        // & direct HTTP Range stream URLs are resolved in the background so N+1 starts at 0 s
        // as soon as N completes (Coflix/Sharecloudy items keep just-in-time token resolution).
        let manager = Arc::clone(self);
        let ytdlp_path = ytdlp_bin.path;
        let ffmpeg_path = ffmpeg_bin.map(|b| b.path);

        tokio::spawn(async move {
            let mut next_prefetch: Option<(
                String,
                tokio::task::JoinHandle<Option<(ProbedInfo, Option<CardColors>)>>,
            )> = None;

            let total_entries = prepared.len();
            let mut prepared_iter = prepared.into_iter().enumerate().peekable();
            // Lightweight index of upcoming `(id, url, has_probed, coflix, has_card_colors)` for 1-ahead lookup
            let mut upcoming: Vec<(String, String, bool, bool, bool)> = Vec::with_capacity(total_entries);
            // Collect into a Vec to safely peek arbitrary non-cancelled upcoming entries
            let entries: Vec<(DownloadItem, bool, Option<u64>)> =
                prepared_iter.by_ref().map(|(_, e)| e).collect();
            for (it, probed_flag, _) in &entries {
                upcoming.push((
                    it.id.clone(),
                    it.url.clone(),
                    *probed_flag,
                    it.coflix.is_some(),
                    it.card_colors.is_some(),
                ));
            }

            for (idx, (item, has_probed, estimated_audio_bytes)) in entries.into_iter().enumerate() {
                if manager.is_cancelled(&item.id).await {
                    if next_prefetch
                        .as_ref()
                        .is_some_and(|(pref_id, _)| pref_id == &item.id)
                    {
                        if let Some((_, handle)) = next_prefetch.take() {
                            handle.abort();
                        }
                    }
                    continue;
                }
                let _serial_guard = manager.playlist_serial_lock.lock().await;
                if manager.is_cancelled(&item.id).await {
                    if next_prefetch
                        .as_ref()
                        .is_some_and(|(pref_id, _)| pref_id == &item.id)
                    {
                        if let Some((_, handle)) = next_prefetch.take() {
                            handle.abort();
                        }
                    }
                    continue;
                }
                let sem = manager.semaphore.read().await.clone();
                let Ok(permit) = sem.acquire_owned().await else {
                    break;
                };
                if manager.is_cancelled(&item.id).await {
                    drop(permit);
                    if next_prefetch
                        .as_ref()
                        .is_some_and(|(pref_id, _)| pref_id == &item.id)
                    {
                        if let Some((_, handle)) = next_prefetch.take() {
                            handle.abort();
                        }
                    }
                    continue;
                }

                // Consume matching in-flight prefetch for the current item (if any)
                let current_prefetch = match next_prefetch.take() {
                    Some((pref_id, handle)) if pref_id == item.id => Some(handle),
                    Some((_, stale_handle)) => {
                        stale_handle.abort();
                        None
                    }
                    None => None,
                };

                // Look ahead to the next non-cancelled item that benefits from background pre-probing
                // (e.g. YouTube playlist / Mix items whose stream URLs aren't cached yet).
                for (next_id, next_url, next_has_probed, next_is_coflix, next_has_colors) in
                    upcoming.iter().skip(idx + 1)
                {
                    if manager.is_cancelled(next_id).await {
                        continue;
                    }
                    if should_prefetch_playlist_item(next_url, *next_has_probed, *next_is_coflix) {
                        let mgr_c = Arc::clone(&manager);
                        let id_c = next_id.clone();
                        let url_c = next_url.clone();
                        let ytdlp_c = ytdlp_path.clone();
                        let ff_c = ffmpeg_path.clone();
                        let settings_c = settings.clone();
                        let need_colors = !*next_has_colors;
                        // Slight stagger on the very first item so video #1's own yt-dlp probe
                        // gets full CPU/startup priority before video #2's background probe runs.
                        let stagger_ms = if current_prefetch.is_none() && !has_probed {
                            1200
                        } else {
                            250
                        };

                        let handle = tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(stagger_ms)).await;
                            if mgr_c.is_cancelled(&id_c).await {
                                return None;
                            }
                            let mut probe_res = probe_media_metadata_with_err(
                                &ytdlp_c,
                                ff_c.as_deref(),
                                &settings_c,
                                &url_c,
                                false,
                            )
                            .await;
                            if let Err(ref err_msg) = probe_res {
                                if is_http_403_error(err_msg) && !mgr_c.is_cancelled(&id_c).await {
                                    let _ = clear_ytdlp_cache(&settings_c).await;
                                    probe_res = probe_media_metadata_with_err(
                                        &ytdlp_c,
                                        ff_c.as_deref(),
                                        &settings_c,
                                        &url_c,
                                        true,
                                    )
                                    .await;
                                }
                            }
                            let probed = probe_res.ok()?;
                            if mgr_c.is_cancelled(&id_c).await {
                                return None;
                            }
                            let colors = if need_colors {
                                match probed.thumbnail.as_deref() {
                                    Some(thumb) => extract_card_colors_from_url(thumb).await,
                                    None => None,
                                }
                            } else {
                                None
                            };
                            Some((probed, colors))
                        });

                        next_prefetch = Some((next_id.clone(), handle));
                    }
                    break;
                }

                Arc::clone(&manager)
                    .execute_download_pipeline(
                        app.clone(),
                        item,
                        settings.clone(),
                        ytdlp_path.clone(),
                        ffmpeg_path.clone(),
                        has_probed,
                        estimated_audio_bytes,
                        Some(permit),
                        current_prefetch,
                    )
                    .await;
            }

            if let Some((_, leftover_handle)) = next_prefetch.take() {
                leftover_handle.abort();
            }
        });

        Ok(created_items)
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_download_pipeline(
        self: Arc<Self>,
        app: AppHandle,
        mut item: DownloadItem,
        settings: AppSettings,
        ytdlp_path: PathBuf,
        ffmpeg_path: Option<PathBuf>,
        already_probed: bool,
        mut estimated_audio_bytes: Option<u64>,
        pre_acquired_permit: Option<OwnedSemaphorePermit>,
        prefetched_probe: Option<
            tokio::task::JoinHandle<Option<(ProbedInfo, Option<CardColors>)>>,
        >,
    ) {
        let _permit = match pre_acquired_permit {
            Some(p) => p,
            None => {
                let sem = self.semaphore.read().await.clone();
                match sem.acquire_owned().await {
                    Ok(p) => p,
                    Err(_) => {
                        if let Some(h) = prefetched_probe {
                            h.abort();
                        }
                        return;
                    }
                }
            }
        };

        if self.is_cancelled(&item.id).await {
            if let Some(h) = prefetched_probe {
                h.abort();
            }
            return;
        }

        // Ensure output directory exists
        let output_dir_path = PathBuf::from(&settings.output_dir);
        if let Err(e) = fs::create_dir_all(&output_dir_path) {
            if let Some(h) = prefetched_probe {
                h.abort();
            }
            item.status = "error".to_string();
            item.error = Some(format!("Dossier de sortie inaccessible : {e}"));
            item.stage_label = None;
            self.upsert_and_emit(&app, &item, true).await;
            return;
        }

        // Create an isolated per-download staging directory so partial fragments (.part, .part-Frag*, .ytdl)
        // never pollute the user's output folder and can always be wiped atomically on cancel or error.
        let staging_dir = match create_staging_dir(&output_dir_path, &item.id) {
            Ok(dir) => dir,
            Err(e) => {
                if let Some(h) = prefetched_probe {
                    h.abort();
                }
                item.status = "error".to_string();
                item.error = Some(format!("Impossible de créer le dossier temporaire : {e}"));
                item.stage_label = None;
                self.upsert_and_emit(&app, &item, true).await;
                return;
            }
        };
        self.active_staging_dirs
            .lock()
            .await
            .insert(item.id.clone(), staging_dir.clone());

        // Phase 1: Probe metadata only if not already pre-probed by the input bar.
        // If a 1-ahead playlist background pre-probe is already finished, reuse it immediately
        // (0 ms wait, skipping the "Analyse du média..." phase completely).
        if !already_probed {
            let mut resolved_probe: Option<(ProbedInfo, Option<CardColors>)> = None;

            if let Some(mut handle) = prefetched_probe {
                if !handle.is_finished() {
                    item.status = "fetching_info".to_string();
                    item.stage_label = Some("Analyse du média...".to_string());
                    self.upsert_and_emit(&app, &item, false).await;
                }

                // Wait for the background prefetch while staying immediately responsive to Cancel
                loop {
                    if self.is_cancelled(&item.id).await {
                        handle.abort();
                        self.cleanup_download_staging(&item.id, &staging_dir).await;
                        return;
                    }
                    match tokio::time::timeout(Duration::from_millis(180), &mut handle).await {
                        Ok(Ok(res)) => {
                            resolved_probe = res;
                            break;
                        }
                        Ok(Err(_)) => break,
                        Err(_) => continue,
                    }
                }
            } else {
                item.status = "fetching_info".to_string();
                item.stage_label = Some("Analyse du média...".to_string());
                self.upsert_and_emit(&app, &item, false).await;

                if let Ok(probed) = probe_media_metadata_with_err(
                    &ytdlp_path,
                    ffmpeg_path.as_deref(),
                    &settings,
                    &item.url,
                    false,
                )
                .await
                {
                    resolved_probe = Some((probed, None));
                }
            }

            if let Some((probed, prefetched_colors)) = resolved_probe {
                if let Some(t) = probed.title {
                    if !t.trim().is_empty() {
                        item.title = t;
                    }
                }
                if probed.thumbnail.is_some() {
                    item.thumbnail = probed.thumbnail;
                }
                if probed.meta.uploader.is_some() {
                    item.meta.uploader = probed.meta.uploader;
                }
                item.meta.view_count = probed.meta.view_count;
                item.meta.like_count = probed.meta.like_count;
                item.meta.duration_secs = probed.meta.duration_secs;
                item.meta.release_year = probed.meta.release_year;
                item.meta.genre = probed.meta.genre;
                if probed.meta.extractor.is_some() {
                    item.meta.extractor = probed.meta.extractor;
                }
                item.meta.aspect_ratio = probed.meta.aspect_ratio;
                if item.file_size.is_none() {
                    item.file_size = resolve_probed_estimated_size(
                        &probed.video_sizes,
                        &probed.audio_sizes,
                        &item.mode,
                        &item.quality,
                        &item.fps,
                        &item.format,
                    );
                }
                if estimated_audio_bytes.is_none() {
                    estimated_audio_bytes = probed.audio_sizes.get("default").copied();
                }
                if item.card_colors.is_none() && prefetched_colors.is_some() {
                    item.card_colors = prefetched_colors;
                }
            }

            if item.card_colors.is_none() {
                if let Some(ref thumb) = item.thumbnail {
                    item.card_colors = extract_card_colors_from_url(thumb).await;
                }
            }
        } else if let Some(h) = prefetched_probe {
            h.abort();
        }

        if self.is_cancelled(&item.id).await {
            self.cleanup_download_staging(&item.id, &staging_dir).await;
            return;
        }

        // Resolve Coflix stream (just-in-time so signed M3U8 / JWT links never expire in playlist queues)
        // or Sharecloudy episode iframe URL right before download starts (keeps `item.url` stable for retries).
        let mut coflix_force_hls = false;
        let mut effective_url = if let Some(ref coflix_spec) = item.coflix.clone() {
            item.status = "fetching_info".to_string();
            item.stage_label = Some("Résolution du lecteur Coflix...".to_string());
            self.upsert_and_emit(&app, &item, false).await;

            match crate::coflix::resolve_coflix_download_stream(coflix_spec).await {
                Ok(resolved) => {
                    if !resolved.server_label.is_empty() {
                        item.server_label = Some(resolved.server_label);
                    }
                    item.referer = resolved.referer.clone();
                    if item.meta.duration_secs.is_none() && resolved.runtime_secs.is_some() {
                        item.meta.duration_secs = resolved.runtime_secs;
                    }
                    coflix_force_hls = resolved.is_hls;
                    if resolved.is_direct_http && !resolved.is_hls {
                        let mut headers = HashMap::new();
                        if let Some(ref r) = resolved.referer {
                            headers.insert("Referer".to_string(), r.clone());
                        }
                        crate::http_range::cache_probed_http_formats(
                            &resolved.stream_url,
                            vec![crate::http_range::DirectHttpFormat {
                                url: resolved.stream_url.clone(),
                                ext: "mp4".to_string(),
                                vcodec: "avc1".to_string(),
                                acodec: "mp4a".to_string(),
                                width: None,
                                height: None,
                                fps: None,
                                tbr: None,
                                abr: None,
                                filesize: None,
                                language_preference: 0,
                                http_headers: headers,
                            }],
                        );
                    }
                    resolved.stream_url
                }
                Err(err_msg) => {
                    self.cleanup_download_staging(&item.id, &staging_dir).await;
                    item.status = "error".to_string();
                    item.error = Some(err_msg);
                    item.speed = None;
                    item.eta = None;
                    item.stage_label = None;
                    self.upsert_and_emit(&app, &item, true).await;
                    return;
                }
            }
        } else if crate::sharecloudy::is_sharecloudy_iframe_url(&item.url) {
            item.status = "fetching_info".to_string();
            item.stage_label = Some("Extraction du flux Sharecloudy...".to_string());
            self.upsert_and_emit(&app, &item, false).await;

            match crate::sharecloudy::resolve_sharecloudy_iframe_stream(
                &item.url,
                item.referer.as_deref(),
            )
            .await
            {
                Ok((m3u8_url, _label)) => {
                    if item.referer.is_none() {
                        item.referer = Some("https://sharecloudy.com/".to_string());
                    }
                    m3u8_url
                }
                Err(err_msg) => {
                    self.cleanup_download_staging(&item.id, &staging_dir).await;
                    item.status = "error".to_string();
                    item.error = Some(err_msg);
                    item.speed = None;
                    item.eta = None;
                    item.stage_label = None;
                    self.upsert_and_emit(&app, &item, true).await;
                    return;
                }
            }
        } else {
            item.url.clone()
        };

        if self.is_cancelled(&item.id).await {
            self.cleanup_download_staging(&item.id, &staging_dir).await;
            return;
        }

        // Phase 2: Fast native Rust HLS segment downloader for .m3u8 / HLS streams (bypasses
        // yt-dlp Python per-fragment overhead). On Coflix, automatically refreshes the signed
        // CDN token once if a segment fails (e.g. HTTP 403) instead of falling back to yt-dlp
        // with a stale URL or ISP-blocked DNS.
        let mut native_hls_result: Option<Result<Option<String>, String>> = None;
        let mut cover_already_embedded = false;
        if coflix_force_hls || is_hls_url(&effective_url) {
            if let Some(ref ff) = ffmpeg_path {
                let max_hls_attempts: u8 = if item.coflix.is_some() { 2 } else { 1 };
                for hls_attempt in 0..max_hls_attempts {
                    if self.is_cancelled(&item.id).await {
                        self.cleanup_download_staging(&item.id, &staging_dir).await;
                        return;
                    }

                    item.status = "downloading".to_string();
                    item.stage_label = Some("Téléchargement HLS natif...".to_string());
                    self.upsert_and_emit(&app, &item, true).await;

                    let cancel_flag = Arc::new(AtomicBool::new(false));
                    self.active_cancel_flags
                        .lock()
                        .await
                        .insert(item.id.clone(), Arc::clone(&cancel_flag));

                    let concurrency = if settings.multithreading_enabled {
                        settings.thread_count.clamp(4, 24) as usize
                    } else {
                        1
                    };
                    let stem = item
                        .custom_filename
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .map(sanitize_filename)
                        .unwrap_or_else(|| sanitize_filename(&item.title));

                    let cover_spec = item.thumbnail.as_ref().map(|thumb| crate::hls::HlsCoverSpec {
                        thumb_url: thumb.clone(),
                        title: Some(item.title.clone()),
                        artist: item.meta.uploader.clone(),
                        referer: item.referer.clone(),
                    });

                    let (prog_tx, mut prog_rx) =
                        mpsc::unbounded_channel::<crate::hls::HlsProgress>();
                    let url_c = effective_url.clone();
                    let ref_c = item.referer.clone();
                    let mode_c = item.mode.clone();
                    let fmt_c = item.format.clone();
                    let qual_c = item.quality.clone();
                    let staging_c = staging_dir.clone();
                    let ff_c = ff.clone();
                    let cancel_c = Arc::clone(&cancel_flag);

                    let dl_handle = tokio::spawn(async move {
                        crate::hls::download_hls_native(
                            &url_c,
                            ref_c.as_deref(),
                            &mode_c,
                            &fmt_c,
                            &qual_c,
                            concurrency,
                            &staging_c,
                            &stem,
                            &ff_c,
                            cover_spec,
                            cancel_c,
                            move |p| {
                                let _ = prog_tx.send(p);
                            },
                        )
                        .await
                    });

                    while let Some(prog) = prog_rx.recv().await {
                        if self.is_cancelled(&item.id).await {
                            cancel_flag.store(true, Ordering::Relaxed);
                            break;
                        }
                        item.progress = prog.percent.max(item.progress);
                        if prog.stage == "remuxing" {
                            item.status = "encoding".to_string();
                            item.stage_label = Some("Assemblage FFmpeg...".to_string());
                            item.speed = None;
                            item.eta = None;
                        } else {
                            item.status = "downloading".to_string();
                            item.stage_label = Some(format!(
                                "Téléchargement HLS ({}/{})...",
                                prog.completed_segments, prog.total_segments
                            ));
                            let mib_s = prog.speed_bps / (1024.0 * 1024.0);
                            item.speed = Some(if mib_s >= 1.0 {
                                format!("{mib_s:.2} MiB/s")
                            } else {
                                format!("{:.0} KiB/s", prog.speed_bps / 1024.0)
                            });
                            item.eta = prog.eta_secs.and_then(|s| format_eta_seconds(s as f64));
                            if item.file_size.is_none() {
                                if let Some(est) = prog.total_estimated_bytes {
                                    item.file_size = Some(est);
                                }
                            }
                        }
                        self.upsert_and_emit(&app, &item, false).await;
                    }

                    let native_out = dl_handle.await;
                    self.active_cancel_flags.lock().await.remove(&item.id);

                    match native_out {
                        Ok(Ok(res)) => {
                            if item.meta.duration_secs.is_none() && res.duration_secs > 1.0 {
                                item.meta.duration_secs = Some(res.duration_secs);
                            }
                            cover_already_embedded = res.cover_embedded;
                            native_hls_result =
                                Some(Ok(Some(res.output_path.to_string_lossy().to_string())));
                            break;
                        }
                        Ok(Err(crate::hls::HlsDownloadError::Cancelled)) => {
                            self.cleanup_download_staging(&item.id, &staging_dir).await;
                            return;
                        }
                        Ok(Err(crate::hls::HlsDownloadError::Failed(err_msg))) => {
                            clear_dir_contents(&staging_dir);
                            item.progress = 0.0;
                            item.speed = None;
                            item.eta = None;

                            // For Coflix HLS streams, refresh a fresh signed URL/mirror once
                            // before giving up (avoids yt-dlp running YouTube 403 workarounds
                            // or failing on ISP-blocked DNS).
                            if let Some(ref coflix_spec) = item.coflix.clone() {
                                if hls_attempt + 1 < max_hls_attempts {
                                    item.status = "fetching_info".to_string();
                                    item.stage_label = Some(
                                        "Renouvellement du flux Coflix...".to_string(),
                                    );
                                    self.upsert_and_emit(&app, &item, false).await;

                                    if let Ok(fresh) =
                                        crate::coflix::resolve_coflix_download_stream(coflix_spec)
                                            .await
                                    {
                                        if fresh.is_hls {
                                            if !fresh.server_label.is_empty() {
                                                item.server_label = Some(fresh.server_label);
                                            }
                                            item.referer = fresh.referer.clone();
                                            effective_url = fresh.stream_url;
                                            continue;
                                        }
                                    }
                                }
                                native_hls_result = Some(Err(err_msg));
                            }
                            break;
                        }
                        Ok(Err(crate::hls::HlsDownloadError::Unsupported(_))) => {
                            clear_dir_contents(&staging_dir);
                            item.progress = 0.0;
                            item.speed = None;
                            item.eta = None;
                            break;
                        }
                        Err(_) => {
                            clear_dir_contents(&staging_dir);
                            item.progress = 0.0;
                            break;
                        }
                    }
                }
            }
        }

        // Phase 2B: Fast native Rust multi-connection HTTP Range downloader for YouTube and
        // direct HTTPS streams (reuses URLs & headers already probed by yt-dlp --dump-single-json,
        // skipping a second yt-dlp startup and downloading split video+audio in parallel 2-8 MiB
        // Range chunks over independent HTTP/1.1 sockets). Auto-recovers once on HTTP 403 by
        // refreshing URLs with yt-dlp's 403-fallback client before falling back to yt-dlp.
        let mut native_fast_result = native_hls_result;
        if native_fast_result.is_none() && !is_hls_url(&effective_url) {
            if let Some(ref ff) = ffmpeg_path {
                for http_attempt in 0..2u8 {
                    if self.is_cancelled(&item.id).await {
                        self.cleanup_download_staging(&item.id, &staging_dir).await;
                        return;
                    }
                    let cached_formats =
                        crate::http_range::get_cached_probed_http_formats(&effective_url).or_else(
                            || {
                                crate::http_range::get_cached_probed_http_formats(&clean_input_url(
                                    &effective_url,
                                ))
                            },
                        );
                    let Some(formats) = cached_formats else {
                        break;
                    };
                    let Some(selected) = crate::http_range::select_http_streams(
                        &formats,
                        &item.mode,
                        &item.quality,
                        &item.fps,
                        &item.format,
                    ) else {
                        break;
                    };

                    item.status = "downloading".to_string();
                    item.stage_label = Some("Téléchargement HTTP rapide...".to_string());
                    self.upsert_and_emit(&app, &item, true).await;

                    let cancel_flag = Arc::new(AtomicBool::new(false));
                    self.active_cancel_flags
                        .lock()
                        .await
                        .insert(item.id.clone(), Arc::clone(&cancel_flag));

                    let concurrency = if settings.multithreading_enabled {
                        settings.thread_count.clamp(4, 16) as usize
                    } else {
                        1
                    };
                    let stem = item
                        .custom_filename
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .map(sanitize_filename)
                        .unwrap_or_else(|| sanitize_filename(&item.title));

                    let cover_spec = item.thumbnail.as_ref().map(|thumb| {
                        crate::hls::HlsCoverSpec {
                            thumb_url: thumb.clone(),
                            title: Some(item.title.clone()),
                            artist: item.meta.uploader.clone(),
                            referer: item.referer.clone(),
                        }
                    });

                    let (prog_tx, mut prog_rx) =
                        mpsc::unbounded_channel::<crate::http_range::HttpRangeProgress>();
                    let mode_c = item.mode.clone();
                    let fmt_c = item.format.clone();
                    let qual_c = item.quality.clone();
                    let staging_c = staging_dir.clone();
                    let ff_c = ff.clone();
                    let cancel_c = Arc::clone(&cancel_flag);

                    let dl_handle = tokio::spawn(async move {
                        crate::http_range::download_http_range_native(
                            &selected,
                            &mode_c,
                            &fmt_c,
                            &qual_c,
                            concurrency,
                            &staging_c,
                            &stem,
                            &ff_c,
                            cover_spec,
                            cancel_c,
                            move |p| {
                                let _ = prog_tx.send(p);
                            },
                        )
                        .await
                    });

                    while let Some(prog) = prog_rx.recv().await {
                        if self.is_cancelled(&item.id).await {
                            cancel_flag.store(true, Ordering::Relaxed);
                            break;
                        }
                        item.progress = prog.percent.max(item.progress);
                        if prog.stage == "remuxing" {
                            item.status = "encoding".to_string();
                            item.stage_label = Some("Assemblage FFmpeg...".to_string());
                            item.speed = None;
                            item.eta = None;
                        } else {
                            item.status = "downloading".to_string();
                            item.stage_label = Some("Téléchargement HTTP rapide...".to_string());
                            let mib_s = prog.speed_bps / (1024.0 * 1024.0);
                            item.speed = Some(if mib_s >= 1.0 {
                                format!("{mib_s:.2} MiB/s")
                            } else {
                                format!("{:.0} KiB/s", prog.speed_bps / 1024.0)
                            });
                            item.eta = prog.eta_secs.and_then(|s| format_eta_seconds(s as f64));
                            if item.file_size.is_none() && prog.total_bytes > 0 {
                                item.file_size = Some(prog.total_bytes);
                            }
                        }
                        self.upsert_and_emit(&app, &item, false).await;
                    }

                    let native_out = dl_handle.await;
                    self.active_cancel_flags.lock().await.remove(&item.id);

                    match native_out {
                        Ok(Ok(res)) => {
                            cover_already_embedded = res.cover_embedded;
                            native_fast_result =
                                Some(Ok(Some(res.output_path.to_string_lossy().to_string())));
                            break;
                        }
                        Ok(Err(crate::http_range::HttpRangeError::Cancelled)) => {
                            self.cleanup_download_staging(&item.id, &staging_dir).await;
                            return;
                        }
                        Ok(Err(fallback_reason)) => {
                            let reason_str = fallback_reason.to_string();
                            eprintln!(
                                "[DOWN+ http_range] tentative {} échouée pour {} : {}",
                                http_attempt + 1,
                                item.title,
                                reason_str
                            );
                            clear_dir_contents(&staging_dir);
                            item.progress = 0.0;
                            item.speed = None;
                            item.eta = None;

                            // If YouTube returned 403 on stale cached URLs, refresh once via
                            // yt-dlp 403-fallback client and retry fast native HTTP Range!
                            if http_attempt == 0 && is_http_403_error(&reason_str) {
                                item.status = "fetching_info".to_string();
                                item.stage_label =
                                    Some("Actualisation du flux YouTube...".to_string());
                                self.upsert_and_emit(&app, &item, false).await;
                                let _ = clear_ytdlp_cache(&settings).await;
                                if probe_media_metadata_with_err(
                                    &ytdlp_path,
                                    ffmpeg_path.as_deref(),
                                    &settings,
                                    &effective_url,
                                    true,
                                )
                                .await
                                .is_ok()
                                {
                                    continue;
                                }
                            }
                            break;
                        }
                        Err(_) => {
                            clear_dir_contents(&staging_dir);
                            item.progress = 0.0;
                            break;
                        }
                    }
                }
            }
        }

        let mut result = match native_fast_result {
            Some(res) => res,
            None => {
                // Phase 2 (fallback / non-HLS): Download + FFmpeg encoding via yt-dlp
                item.status = "downloading".to_string();
                item.stage_label = Some("Téléchargement...".to_string());
                self.upsert_and_emit(&app, &item, true).await;

                self.run_ytdlp_download(
                    &app,
                    &mut item,
                    &effective_url,
                    &settings,
                    &staging_dir,
                    &ytdlp_path,
                    ffmpeg_path.as_deref(),
                    false,
                    estimated_audio_bytes,
                )
                .await
            }
        };

        // Automatic anti-403 recovery (YouTube / non-Coflix yt-dlp fallback only): clear stale
        // signature cache, wipe partial files, and retry once.
        if let Err(ref err_msg) = result {
            if item.coflix.is_none()
                && !self.is_cancelled(&item.id).await
                && is_http_403_error(err_msg)
            {
                clear_dir_contents(&staging_dir);
                item.status = "fetching_info".to_string();
                item.progress = 0.0;
                item.speed = None;
                item.eta = None;
                item.stage_label = Some("Erreur 403 détectée — purge du cache et nouvel essai...".to_string());
                self.upsert_and_emit(&app, &item, false).await;

                let _ = clear_ytdlp_cache(&settings).await;

                if !self.is_cancelled(&item.id).await {
                    item.status = "downloading".to_string();
                    item.stage_label = Some("Contournement 403 YouTube...".to_string());
                    self.upsert_and_emit(&app, &item, false).await;

                    result = self
                        .run_ytdlp_download(
                            &app,
                            &mut item,
                            &effective_url,
                            &settings,
                            &staging_dir,
                            &ytdlp_path,
                            ffmpeg_path.as_deref(),
                            true,
                            estimated_audio_bytes,
                        )
                        .await;
                }
            }
        }

        if self.is_cancelled(&item.id).await {
            self.cleanup_download_staging(&item.id, &staging_dir).await;
            return;
        }

        match result {
            Ok(staged_path_opt) => {
                let Some(staged_file) =
                    find_completed_file_in_staging(&staging_dir, staged_path_opt.as_deref())
                else {
                    self.cleanup_download_staging(&item.id, &staging_dir).await;
                    item.status = "error".to_string();
                    item.error = Some("Fichier téléchargé introuvable après l'encodage.".to_string());
                    item.speed = None;
                    item.eta = None;
                    item.stage_label = None;
                    self.upsert_and_emit(&app, &item, true).await;
                    return;
                };

                // Stream-native only: never re-encode downloaded video at the end.
                if self.is_cancelled(&item.id).await {
                    self.cleanup_download_staging(&item.id, &staging_dir).await;
                    return;
                }

                // Guarantee embedded thumbnail/poster across all formats (including WEBM, WAV & Sharecloudy).
                // Skipped cleanly when the native single-pass HLS muxer already embedded the cover (saves 6-7s!).
                if !cover_already_embedded {
                    if let Some(ref thumb_url) = item.thumbnail {
                        item.status = "encoding".to_string();
                        item.progress = item.progress.max(99.2);
                        item.stage_label = Some("Intégration de la miniature...".to_string());
                        self.upsert_and_emit(&app, &item, false).await;

                        let _ = ensure_embedded_thumbnail(
                            &staged_file,
                            &staging_dir,
                            thumb_url,
                            ffmpeg_path.as_deref(),
                            CoverMetadata {
                                title: Some(&item.title),
                                artist: item.meta.uploader.as_deref(),
                                referer: item.referer.as_deref(),
                            },
                            Some((&self.active_pids, &item.id)),
                        )
                        .await;
                    }
                }

                if self.is_cancelled(&item.id).await {
                    self.cleanup_download_staging(&item.id, &staging_dir).await;
                    return;
                }

                match move_final_file_to_output(&staged_file, &output_dir_path) {
                    Ok(final_path) => {
                        if let Ok(md) = fs::metadata(&final_path) {
                            item.file_size = Some(md.len());
                        }
                        item.output_path = Some(final_path.to_string_lossy().to_string());
                        item.status = "completed".to_string();
                        item.progress = 100.0;
                        item.speed = None;
                        item.eta = None;
                        item.stage_label = None;
                        item.error = None;
                        item.completed_at = Some(Utc::now().to_rfc3339());
                        self.cleanup_download_staging(&item.id, &staging_dir).await;
                        self.upsert_and_emit(&app, &item, true).await;
                    }
                    Err(move_err) => {
                        self.cleanup_download_staging(&item.id, &staging_dir).await;
                        item.status = "error".to_string();
                        item.error = Some(move_err);
                        item.speed = None;
                        item.eta = None;
                        item.stage_label = None;
                        self.upsert_and_emit(&app, &item, true).await;
                    }
                }
            }
            Err(ytdlp_err) => {
                // Wipe any partial fragments produced by yt-dlp before fallback or error exit
                clear_dir_contents(&staging_dir);

                // If it's a raw HLS/M3U8 link and FFmpeg is available, try direct FFmpeg fallback inside staging
                if is_hls_url(&effective_url) {
                    if let Some(ref ff) = ffmpeg_path {
                        item.stage_label = Some("Téléchargement direct FFmpeg (HLS)...".to_string());
                        self.upsert_and_emit(&app, &item, false).await;

                        match self
                            .run_direct_ffmpeg_hls(&app, &mut item, &effective_url, &settings, &staging_dir, ff)
                            .await
                        {
                            Ok(staged_path) => {
                                if self.is_cancelled(&item.id).await {
                                    self.cleanup_download_staging(&item.id, &staging_dir).await;
                                    return;
                                }

                                if let Some(ref thumb_url) = item.thumbnail {
                                    item.status = "encoding".to_string();
                                    item.progress = item.progress.max(99.2);
                                    item.stage_label =
                                        Some("Intégration de la miniature...".to_string());
                                    self.upsert_and_emit(&app, &item, false).await;

                                    let _ = ensure_embedded_thumbnail(
                                        &staged_path,
                                        &staging_dir,
                                        thumb_url,
                                        Some(ff.as_path()),
                                        CoverMetadata {
                                            title: Some(&item.title),
                                            artist: item.meta.uploader.as_deref(),
                                            referer: item.referer.as_deref(),
                                        },
                                        Some((&self.active_pids, &item.id)),
                                    )
                                    .await;
                                }

                                if self.is_cancelled(&item.id).await {
                                    self.cleanup_download_staging(&item.id, &staging_dir).await;
                                    return;
                                }

                                match move_final_file_to_output(&staged_path, &output_dir_path) {
                                    Ok(final_path) => {
                                        if let Ok(md) = fs::metadata(&final_path) {
                                            item.file_size = Some(md.len());
                                        }
                                        item.output_path =
                                            Some(final_path.to_string_lossy().to_string());
                                        item.status = "completed".to_string();
                                        item.progress = 100.0;
                                        item.speed = None;
                                        item.eta = None;
                                        item.stage_label = None;
                                        item.error = None;
                                        item.completed_at = Some(Utc::now().to_rfc3339());
                                        self.cleanup_download_staging(&item.id, &staging_dir).await;
                                        self.upsert_and_emit(&app, &item, true).await;
                                        return;
                                    }
                                    Err(move_err) => {
                                        self.cleanup_download_staging(&item.id, &staging_dir).await;
                                        item.status = "error".to_string();
                                        item.error = Some(move_err);
                                        item.speed = None;
                                        item.eta = None;
                                        item.stage_label = None;
                                        self.upsert_and_emit(&app, &item, true).await;
                                        return;
                                    }
                                }
                            }
                            Err(ff_err) => {
                                self.cleanup_download_staging(&item.id, &staging_dir).await;
                                if self.is_cancelled(&item.id).await {
                                    return;
                                }
                                item.status = "error".to_string();
                                item.error = Some(format!("{ytdlp_err} (Fallback FFmpeg : {ff_err})"));
                                item.speed = None;
                                item.eta = None;
                                item.stage_label = None;
                                self.upsert_and_emit(&app, &item, true).await;
                                return;
                            }
                        }
                    }
                }

                self.cleanup_download_staging(&item.id, &staging_dir).await;
                item.status = "error".to_string();
                item.error = Some(if is_http_403_error(&ytdlp_err) {
                    format!(
                        "{ytdlp_err} — Astuce : activez les cookies navigateur ou mettez à jour yt-dlp / Deno dans Paramètres."
                    )
                } else {
                    ytdlp_err
                });
                item.speed = None;
                item.eta = None;
                item.stage_label = None;
                self.upsert_and_emit(&app, &item, true).await;
            }
        }
    }

    async fn run_ytdlp_download(
        &self,
        app: &AppHandle,
        item: &mut DownloadItem,
        effective_url: &str,
        settings: &AppSettings,
        staging_dir: &Path,
        ytdlp_path: &Path,
        ffmpeg_path: Option<&Path>,
        use_403_fallback_client: bool,
        estimated_audio_bytes: Option<u64>,
    ) -> Result<Option<String>, String> {
        let mut cmd = hidden_tokio_command(ytdlp_path);
        cmd.env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONUTF8", "1");

        // Relative filename template paired with -P home:<staging> -P temp:<staging> guarantees
        // every fragment, .part, .ytdl, thumbnail, and merged file stays strictly inside staging_dir.
        let out_template = match item.custom_filename.as_deref() {
            Some(custom) if !custom.trim().is_empty() => {
                format!("{}.%(ext)s", sanitize_filename(custom))
            }
            _ => "%(title).180B.%(ext)s".to_string(),
        };
        let staging_str = staging_dir.to_string_lossy().to_string();

        cmd.args([
            "--progress",
            "--newline",
            "--no-playlist",
            "--windows-filenames",
            "--no-colors",
            "--encoding",
            "utf-8",
            "--progress-template",
            "download:KINO_PROG|%(progress.status)s|%(progress._percent_str)s|%(progress._speed_str)s|%(progress._eta_str)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.fragment_index)s|%(progress.fragment_count)s|%(progress.filename)s",
            "--progress-template",
            "postprocess:KINO_POST|%(progress.status)s|%(progress.postprocessor)s",
            "--print",
            "after_move:KINO_FILE|%(filepath)s",
            "-P",
            &format!("home:{staging_str}"),
            "-P",
            &format!("temp:{staging_str}"),
            "-o",
            &out_template,
        ]);

        if let Some(ref referer) = item.referer {
            cmd.args(["--referer", referer]);
            let origin = referer.trim_end_matches('/');
            cmd.args(["--add-header", &format!("Origin:{origin}")]);
        }

        apply_youtube_js_and_cookies(&mut cmd, settings, use_403_fallback_client);

        if let Some(ff) = ffmpeg_path {
            if let Some(parent) = ff.parent() {
                cmd.args(["--ffmpeg-location", &parent.to_string_lossy()]);
            }
        }

        let threads = if settings.multithreading_enabled {
            settings.thread_count.clamp(1, 32)
        } else {
            1
        };

        if settings.multithreading_enabled && threads > 1 {
            cmd.args(["--concurrent-fragments", &threads.to_string()]);
            cmd.args([
                "--postprocessor-args",
                &format!("ffmpeg:-nostdin -threads {threads}"),
            ]);
        } else {
            cmd.args(["--postprocessor-args", "ffmpeg:-nostdin"]);
        }

        let fmt_lower = item.format.to_lowercase();
        let has_native_ytdlp_thumb =
            matches!(fmt_lower.as_str(), "mp4" | "mov" | "mkv" | "mp3" | "m4a" | "flac" | "opus");
        if item.mode == "audio" {
            cmd.args(["-f", "bestaudio/best", "-x", "--audio-format", &fmt_lower]);
            let bitrate_digits: String = item
                .quality
                .chars()
                .filter(|c| c.is_ascii_digit())
                .collect();
            if matches!(fmt_lower.as_str(), "wav" | "flac") {
                cmd.args(["--audio-quality", "0"]);
            } else if !bitrate_digits.is_empty() {
                cmd.args(["--audio-quality", &format!("{bitrate_digits}K")]);
            } else {
                cmd.args(["--audio-quality", "0"]);
            }
            cmd.arg("--add-metadata");
            if has_native_ytdlp_thumb && ffmpeg_path.is_some() {
                cmd.args(["--embed-thumbnail", "--convert-thumbnails", "jpg"]);
            }
        } else {
            let selector = build_video_format_selector(&item.quality, &item.fps, &fmt_lower);
            cmd.args(["-f", &selector]);
            cmd.arg("--add-metadata");
            if ffmpeg_path.is_some() {
                cmd.args(["--merge-output-format", &fmt_lower]);
                cmd.args(["--remux-video", &fmt_lower]);
                if has_native_ytdlp_thumb {
                    cmd.args(["--embed-thumbnail", "--convert-thumbnails", "jpg"]);
                }
            }
        }

        cmd.arg(effective_url);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Impossible de lancer yt-dlp : {e}"))?;

        if let Some(pid) = child.id() {
            self.active_pids.lock().await.insert(item.id.clone(), pid);
        }

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let (tx, mut rx) = mpsc::unbounded_channel::<(bool, String)>();
        let out_handle = stdout.map(|s| spawn_stream_reader(s, false, tx.clone()));
        let err_handle = stderr.map(|s| spawn_stream_reader(s, true, tx.clone()));
        drop(tx);

        let mut last_errs: Vec<String> = Vec::new();
        let mut final_filepath: Option<String> = None;
        // Start in the past so the very first real progress tick emits immediately
        let mut last_emit = Instant::now() - Duration::from_millis(200);
        let mut stream_index: u32 = 0;
        let mut current_stream_file: Option<String> = None;
        let mut has_download_progress = false;
        let mut saw_structured_progress = false;
        let mut stream_totals: HashMap<u32, u64> = HashMap::new();

        while let Some((is_stderr, raw_line)) = rx.recv().await {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                continue;
            }

            if is_stderr && !trimmed.starts_with("KINO_PROG|") && !trimmed.starts_with("KINO_POST|") {
                last_errs.push(trimmed.to_string());
                if last_errs.len() > 25 {
                    last_errs.remove(0);
                }
            }

            if let Some(rest) = trimmed.strip_prefix("KINO_FILE|") {
                let path_str = rest.trim().to_string();
                if !path_str.is_empty() {
                    final_filepath = Some(path_str);
                }
            } else if let Some(rest) = trimmed.strip_prefix("KINO_POST|") {
                let parts: Vec<&str> = rest.split('|').collect();
                let post_status = parts.first().copied().unwrap_or("").trim();
                let postprocessor = parts.get(1).copied().unwrap_or("").trim();
                // CRITICAL: yt-dlp runs ThumbnailsConvertor BEFORE downloading the media when
                // --embed-thumbnail --convert-thumbnails jpg is set. Never jump progress to 99%
                // before real media download has started or for non-final auxiliary postprocessors.
                if post_status != "finished"
                    && has_download_progress
                    && is_final_media_postprocessor(postprocessor)
                {
                    item.status = "encoding".to_string();
                    item.progress = item.progress.max(99.0);
                    item.stage_label = Some("Encodage FFmpeg...".to_string());
                    item.speed = None;
                    item.eta = None;
                    self.upsert_and_emit(app, item, false).await;
                }
            } else if let Some(rest) = trimmed.strip_prefix("KINO_PROG|") {
                let parts: Vec<&str> = rest.split('|').collect();
                if parts.len() >= 9 {
                    saw_structured_progress = true;
                    has_download_progress = true;
                    let prog_status = parts[0].trim();
                    let filename_opt = parts
                        .get(9)
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("na"));

                    // Exact stream transition detection using yt-dlp's actual destination filename
                    if let Some(fname) = filename_opt {
                        match &current_stream_file {
                            None => current_stream_file = Some(fname.to_string()),
                            Some(prev) if prev != fname => {
                                stream_index += 1;
                                current_stream_file = Some(fname.to_string());
                            }
                            _ => {}
                        }
                    }

                    // Lock estimated download size once (never fluctuate mid-download); exact disk size
                    // replaces it automatically upon completion via fs::metadata(&final_path).
                    if item.file_size.is_none() {
                        if let Some(stream_bytes) = parse_stream_total_bytes(&parts) {
                            stream_totals.insert(stream_index, stream_bytes);
                            if item.mode == "video" {
                                let summed: u64 = stream_totals.values().sum();
                                let combined = if stream_totals.len() == 1 {
                                    summed.saturating_add(estimated_audio_bytes.unwrap_or(0))
                                } else {
                                    summed
                                };
                                if combined > 0 {
                                    item.file_size = Some(combined);
                                }
                            } else {
                                item.file_size = Some(stream_bytes);
                            }
                        }
                    }

                    if let Some(raw_pct) = compute_stream_percent(&parts, prog_status) {
                        let overall = compute_overall_progress(&item.mode, stream_index, raw_pct);
                        item.progress = overall.max(item.progress).clamp(0.0, 99.5);
                    }

                    item.speed = clean_metric(parts[2]);
                    item.eta = clean_metric(parts[3]);
                    let status_changed = item.status != "downloading";
                    if status_changed {
                        item.status = "downloading".to_string();
                        item.stage_label = Some("Téléchargement...".to_string());
                    }

                    // Smooth ~8 Hz IPC cadence avoids flooding React during high-speed downloads
                    if status_changed || last_emit.elapsed().as_millis() >= 120 {
                        last_emit = Instant::now();
                        self.upsert_and_emit(app, item, false).await;
                    }
                }
            } else if !saw_structured_progress && trimmed.starts_with("[download]") {
                if let Some(raw_pct) = extract_bracket_download_percent(trimmed) {
                    has_download_progress = true;
                    let overall = compute_overall_progress(&item.mode, stream_index, raw_pct);
                    item.progress = overall.max(item.progress).clamp(0.0, 99.5);
                    if last_emit.elapsed().as_millis() >= 120 {
                        last_emit = Instant::now();
                        self.upsert_and_emit(app, item, false).await;
                    }
                }
            } else if has_download_progress
                && (trimmed.starts_with("[Merger]")
                    || trimmed.starts_with("[ExtractAudio]")
                    || trimmed.starts_with("[VideoRemuxer]"))
            {
                item.status = "encoding".to_string();
                item.progress = item.progress.max(99.0);
                item.stage_label = Some("Encodage FFmpeg...".to_string());
                item.speed = None;
                item.eta = None;
                self.upsert_and_emit(app, item, false).await;
            }
        }

        let status = child
            .wait()
            .await
            .map_err(|e| format!("Erreur processus yt-dlp : {e}"))?;
        if let Some(h) = out_handle {
            let _ = h.await;
        }
        if let Some(h) = err_handle {
            let _ = h.await;
        }
        self.active_pids.lock().await.remove(&item.id);

        if status.success() {
            Ok(final_filepath)
        } else {
            let best_msg = last_errs
                .iter()
                .rev()
                .find(|l| l.contains("ERROR:"))
                .cloned()
                .or_else(|| last_errs.last().cloned())
                .unwrap_or_else(|| "Échec du téléchargement avec yt-dlp.".to_string());
            Err(best_msg.replace("ERROR:", "").trim().to_string())
        }
    }

    async fn run_direct_ffmpeg_hls(
        &self,
        app: &AppHandle,
        item: &mut DownloadItem,
        effective_url: &str,
        settings: &AppSettings,
        staging_dir: &Path,
        ffmpeg_path: &Path,
    ) -> Result<PathBuf, String> {
        let base_name = item
            .custom_filename
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&item.title);
        let safe_name = sanitize_filename(base_name);
        let ext = item.format.to_lowercase();
        let target = staging_dir.join(format!("{safe_name}.{ext}"));

        let threads = if settings.multithreading_enabled {
            settings.thread_count.clamp(1, 32)
        } else {
            1
        };

        let mut cmd = hidden_tokio_command(ffmpeg_path);
        cmd.args([
            "-y",
            "-nostdin",
            "-reconnect",
            "1",
            "-reconnect_streamed",
            "1",
            "-reconnect_delay_max",
            "5",
            "-threads",
            &threads.to_string(),
        ]);
        if let Some(ref referer) = item.referer {
            cmd.args(["-headers", &format!("Referer: {referer}\r\n")]);
        }
        cmd.args(["-i", effective_url]);

        if item.mode == "audio" {
            cmd.arg("-vn");
            match ext.as_str() {
                "mp3" => {
                    cmd.args(["-c:a", "libmp3lame", "-b:a", "320k"]);
                }
                "m4a" => {
                    cmd.args(["-c:a", "aac", "-b:a", "256k"]);
                }
                "opus" => {
                    cmd.args(["-c:a", "libopus", "-b:a", "192k"]);
                }
                "flac" => {
                    cmd.args(["-c:a", "flac"]);
                }
                "wav" => {
                    cmd.args(["-c:a", "pcm_s16le"]);
                }
                _ => {
                    cmd.args(["-c:a", "copy"]);
                }
            }
        } else {
            cmd.args(["-c", "copy"]);
            if ext == "mp4" || ext == "mov" {
                cmd.args(["-bsf:a", "aac_adtstoasc"]);
            }
        }

        cmd.args(["-loglevel", "error", "-progress", "pipe:1", "-nostats"]);
        cmd.arg(&target);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Impossible de lancer FFmpeg : {e}"))?;

        if let Some(pid) = child.id() {
            self.active_pids.lock().await.insert(item.id.clone(), pid);
        }

        let stdout = child.stdout.take();
        // Always drain stderr concurrently to prevent Windows 4 KiB OS pipe buffer deadlocks on long HLS streams
        let stderr_handle = child.stderr.take().map(|err| {
            tokio::spawn(async move {
                let mut reader = BufReader::new(err).lines();
                let mut last_line = String::new();
                while let Ok(Some(line)) = reader.next_line().await {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        last_line = trimmed.to_string();
                    }
                }
                last_line
            })
        });

        let total_secs = item.meta.duration_secs.unwrap_or(0.0);
        let mut last_emit = Instant::now() - Duration::from_millis(250);

        if let Some(out) = stdout {
            let mut reader = BufReader::new(out).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if let Some(us_str) = line.strip_prefix("out_time_us=") {
                    if let Ok(us) = us_str.trim().parse::<f64>() {
                        if total_secs > 0.0 {
                            let pct = ((us / 1_000_000.0) / total_secs * 100.0).clamp(0.0, 99.5);
                            item.progress = pct;
                            if last_emit.elapsed().as_millis() >= 180 {
                                last_emit = Instant::now();
                                self.upsert_and_emit(app, item, false).await;
                            }
                        }
                    }
                }
            }
        }

        let status = child
            .wait()
            .await
            .map_err(|e| format!("Erreur attente FFmpeg : {e}"))?;
        let stderr_tail = match stderr_handle {
            Some(h) => h.await.unwrap_or_default(),
            None => String::new(),
        };
        self.active_pids.lock().await.remove(&item.id);

        if status.success() && target.is_file() {
            Ok(target)
        } else if !stderr_tail.is_empty() {
            Err(stderr_tail)
        } else {
            Err("FFmpeg n'a pas pu télécharger le flux HLS.".to_string())
        }
    }

    pub async fn start_conversion(
        self: &Arc<Self>,
        app: AppHandle,
        req: ConversionRequest,
        settings: AppSettings,
    ) -> Result<DownloadItem, String> {
        let source_path = PathBuf::from(req.source_path.trim().trim_matches('"'));
        if !source_path.is_file() {
            return Err("Le fichier source est introuvable sur le disque.".to_string());
        }

        let ffmpeg_bin = resolve_binary("ffmpeg", settings.custom_ffmpeg_path.as_deref())
            .ok_or_else(|| {
                "FFmpeg est introuvable sur cet ordinateur. Installez-le depuis Paramètres → Mises à jour."
                    .to_string()
            })?;

        let target_fmt = req.target_format.trim().to_uppercase();
        if target_fmt.is_empty() {
            return Err("Veuillez choisir un format de conversion cible.".to_string());
        }

        let probed = req.probed.clone();
        let source_ext = probed
            .as_ref()
            .map(|p| p.source_ext.clone())
            .or_else(|| {
                source_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_uppercase())
            })
            .unwrap_or_else(|| "MÉDIA".to_string());

        let title = probed
            .as_ref()
            .map(|p| p.title.clone())
            .or_else(|| {
                source_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(String::from)
            })
            .unwrap_or_else(|| "Média local".to_string());

        let output_dir = if req.save_next_to_source {
            source_path
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| settings.output_dir.clone())
        } else {
            settings.output_dir.clone()
        };

        let is_audio_mode = req.mode.eq_ignore_ascii_case("audio");
        let is_lossless = matches!(target_fmt.as_str(), "WAV" | "FLAC");
        let quality_label = if is_audio_mode {
            if is_lossless {
                "Lossless".to_string()
            } else {
                req.audio_bitrate.clone()
            }
        } else {
            req.video_quality.clone()
        };
        let fps_label = if is_audio_mode {
            "Audio".to_string()
        } else {
            probed
                .as_ref()
                .and_then(|p| p.fps)
                .map(|f| format!("{} IPS", f.round() as u32))
                .unwrap_or_else(|| "Auto".to_string())
        };

        let meta = MediaMeta {
            uploader: Some(format!("{source_ext} → {target_fmt}")),
            duration_secs: probed.as_ref().and_then(|p| p.duration_secs),
            extractor: Some("Convertisseur".to_string()),
            aspect_ratio: probed.as_ref().and_then(|p| p.aspect_ratio),
            ..Default::default()
        };

        let item = DownloadItem {
            id: Uuid::new_v4().to_string(),
            url: source_path.to_string_lossy().to_string(),
            title,
            thumbnail: probed.as_ref().and_then(|p| p.thumbnail.clone()),
            mode: if is_audio_mode {
                "audio".to_string()
            } else {
                "video".to_string()
            },
            format: target_fmt,
            quality: quality_label,
            fps: fps_label,
            status: "queued".to_string(),
            progress: 0.0,
            speed: None,
            eta: None,
            stage_label: Some("Préparation de la conversion...".to_string()),
            output_path: None,
            output_dir,
            file_size: None,
            error: None,
            meta,
            card_colors: probed.as_ref().and_then(|p| p.card_colors.clone()),
            referer: None,
            custom_filename: None,
            job_kind: Some("convert".to_string()),
            save_next_to_source: Some(req.save_next_to_source),
            playlist_id: None,
            playlist_title: None,
            playlist_index: None,
            playlist_total: None,
            season_number: None,
            episode_number: None,
            server_label: None,
            coflix: None,
            created_at: Utc::now().to_rfc3339(),
            completed_at: None,
        };

        self.upsert_and_emit(&app, &item, true).await;
        let created = item.clone();

        let manager = Arc::clone(self);
        let ffmpeg_path = ffmpeg_bin.path;

        tokio::spawn(async move {
            manager
                .execute_conversion_pipeline(app, item, req, settings, ffmpeg_path)
                .await;
        });

        Ok(created)
    }

    async fn execute_conversion_pipeline(
        self: Arc<Self>,
        app: AppHandle,
        mut item: DownloadItem,
        req: ConversionRequest,
        settings: AppSettings,
        ffmpeg_path: PathBuf,
    ) {
        let sem = self.semaphore.read().await.clone();
        let Ok(_permit) = sem.acquire_owned().await else {
            return;
        };

        if self.is_cancelled(&item.id).await {
            self.cancelled.lock().await.remove(&item.id);
            return;
        }

        let source_path = PathBuf::from(&item.url);
        if !source_path.is_file() {
            item.status = "error".to_string();
            item.error = Some("Le fichier source n'existe plus sur le disque.".to_string());
            item.stage_label = None;
            self.upsert_and_emit(&app, &item, true).await;
            return;
        }

        let output_dir_path = PathBuf::from(&item.output_dir);
        if let Err(e) = fs::create_dir_all(&output_dir_path) {
            item.status = "error".to_string();
            item.error = Some(format!("Dossier de sortie inaccessible : {e}"));
            item.stage_label = None;
            self.upsert_and_emit(&app, &item, true).await;
            return;
        }

        let staging_dir = match create_staging_dir(&output_dir_path, &item.id) {
            Ok(dir) => dir,
            Err(e) => {
                item.status = "error".to_string();
                item.error = Some(format!("Impossible de créer le dossier temporaire : {e}"));
                item.stage_label = None;
                self.upsert_and_emit(&app, &item, true).await;
                return;
            }
        };
        self.active_staging_dirs
            .lock()
            .await
            .insert(item.id.clone(), staging_dir.clone());

        // Ensure we have probed metadata (handles retries cleanly)
        let probed: Option<LocalMediaInfo> = match req.probed.clone() {
            Some(p) => Some(p),
            None => {
                item.status = "fetching_info".to_string();
                item.stage_label = Some("Analyse du fichier local...".to_string());
                self.upsert_and_emit(&app, &item, false).await;
                match probe_local_media_file(&item.url, &settings).await {
                    Ok(info) => {
                        item.meta.duration_secs = info.duration_secs;
                        item.meta.aspect_ratio = info.aspect_ratio;
                        if item.thumbnail.is_none() {
                            item.thumbnail = info.thumbnail.clone();
                        }
                        if item.card_colors.is_none() {
                            item.card_colors = info.card_colors.clone();
                        }
                        Some(info)
                    }
                    Err(_) => None,
                }
            }
        };

        if self.is_cancelled(&item.id).await {
            self.cleanup_download_staging(&item.id, &staging_dir).await;
            return;
        }

        let threads = if settings.multithreading_enabled {
            settings.thread_count.clamp(1, 32)
        } else {
            1
        };

        let plan = match build_conversion_plan(&req, probed.as_ref(), threads, false) {
            Ok(p) => p,
            Err(err_msg) => {
                self.cleanup_download_staging(&item.id, &staging_dir).await;
                item.status = "error".to_string();
                item.error = Some(err_msg);
                item.stage_label = None;
                self.upsert_and_emit(&app, &item, true).await;
                return;
            }
        };

        let safe_stem = sanitize_filename(&item.title);
        let ext_lower = item.format.to_lowercase();
        let staged_target = staging_dir.join(format!("{safe_stem}.{ext_lower}"));

        item.status = "encoding".to_string();
        item.progress = 0.0;
        item.speed = None;
        item.eta = None;
        item.stage_label = Some(plan.stage_label.clone());
        self.upsert_and_emit(&app, &item, true).await;

        let mut result = self
            .run_ffmpeg_conversion(
                &app,
                &mut item,
                &source_path,
                &staged_target,
                &ffmpeg_path,
                &plan.args,
            )
            .await;

        // If a fast stream-copy remux fails on an exotic source bitstream, retry once with clean transcode
        if result.is_err() && plan.is_fast_remux && !self.is_cancelled(&item.id).await {
            clear_dir_contents(&staging_dir);
            if let Ok(fallback_plan) = build_conversion_plan(&req, probed.as_ref(), threads, true) {
                item.progress = 0.0;
                item.speed = None;
                item.eta = None;
                item.stage_label = Some(format!("Ré-encodage en {}...", item.format));
                self.upsert_and_emit(&app, &item, false).await;

                result = self
                    .run_ffmpeg_conversion(
                        &app,
                        &mut item,
                        &source_path,
                        &staged_target,
                        &ffmpeg_path,
                        &fallback_plan.args,
                    )
                    .await;
            }
        }

        if self.is_cancelled(&item.id).await {
            self.cleanup_download_staging(&item.id, &staging_dir).await;
            return;
        }

        match result {
            Ok(staged_file) => {
                // Embed thumbnail/cover art extracted from source video/audio into converted file
                let seek_secs = item
                    .meta
                    .duration_secs
                    .map(|d| (d * 0.15).min(4.0))
                    .filter(|s| *s >= 0.35);
                let has_source_visual = probed
                    .as_ref()
                    .map(|p| p.has_video || p.thumbnail.is_some())
                    .unwrap_or(false);

                if has_source_visual {
                    if let Some(cover_bytes) =
                        extract_jpeg_frame_bytes(&ffmpeg_path, &source_path, seek_secs).await
                    {
                        item.progress = item.progress.max(99.2);
                        item.stage_label = Some("Intégration de la miniature...".to_string());
                        self.upsert_and_emit(&app, &item, false).await;

                        let _ = ensure_embedded_thumbnail_from_bytes(
                            &staged_file,
                            &staging_dir,
                            &cover_bytes,
                            Some(ffmpeg_path.as_path()),
                            CoverMetadata {
                                title: Some(&item.title),
                                artist: None,
                                referer: None,
                            },
                            Some((&self.active_pids, &item.id)),
                        )
                        .await;
                    }
                }

                if self.is_cancelled(&item.id).await {
                    self.cleanup_download_staging(&item.id, &staging_dir).await;
                    return;
                }

                match move_final_file_to_output(&staged_file, &output_dir_path) {
                    Ok(final_path) => {
                        if let Ok(md) = fs::metadata(&final_path) {
                            item.file_size = Some(md.len());
                        }
                        item.output_path = Some(final_path.to_string_lossy().to_string());
                        item.status = "completed".to_string();
                        item.progress = 100.0;
                        item.speed = None;
                        item.eta = None;
                        item.stage_label = None;
                        item.error = None;
                        item.completed_at = Some(Utc::now().to_rfc3339());
                        self.cleanup_download_staging(&item.id, &staging_dir).await;
                        self.upsert_and_emit(&app, &item, true).await;
                    }
                    Err(move_err) => {
                        self.cleanup_download_staging(&item.id, &staging_dir).await;
                        item.status = "error".to_string();
                        item.error = Some(move_err);
                        item.speed = None;
                        item.eta = None;
                        item.stage_label = None;
                        self.upsert_and_emit(&app, &item, true).await;
                    }
                }
            }
            Err(ff_err) => {
                self.cleanup_download_staging(&item.id, &staging_dir).await;
                item.status = "error".to_string();
                item.error = Some(ff_err);
                item.speed = None;
                item.eta = None;
                item.stage_label = None;
                self.upsert_and_emit(&app, &item, true).await;
            }
        }
    }

    async fn run_ffmpeg_conversion(
        &self,
        app: &AppHandle,
        item: &mut DownloadItem,
        source_path: &Path,
        target_path: &Path,
        ffmpeg_path: &Path,
        plan_args: &[String],
    ) -> Result<PathBuf, String> {
        let mut cmd = hidden_tokio_command(ffmpeg_path);
        cmd.args(["-y", "-nostdin", "-i"])
            .arg(source_path)
            .args(plan_args)
            .args(["-loglevel", "error", "-progress", "pipe:1", "-nostats"])
            .arg(target_path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Impossible de lancer FFmpeg : {e}"))?;

        if let Some(pid) = child.id() {
            self.active_pids.lock().await.insert(item.id.clone(), pid);
        }

        let stdout = child.stdout.take();
        // Always drain stderr concurrently so Windows 4 KiB pipe buffer never deadlocks
        let stderr_handle = child.stderr.take().map(|err| {
            tokio::spawn(async move {
                let mut reader = BufReader::new(err).lines();
                let mut last_line = String::new();
                while let Ok(Some(line)) = reader.next_line().await {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        last_line = trimmed.to_string();
                    }
                }
                last_line
            })
        });

        let total_secs = item.meta.duration_secs.unwrap_or(0.0);
        let mut last_emit = Instant::now() - Duration::from_millis(200);
        let mut current_out_secs = 0.0_f64;
        let mut current_speed_mult: Option<f64> = None;

        if let Some(out) = stdout {
            let mut reader = BufReader::new(out).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if let Some(us_str) = line.strip_prefix("out_time_us=") {
                    if let Ok(us) = us_str.trim().parse::<f64>() {
                        if us >= 0.0 {
                            current_out_secs = us / 1_000_000.0;
                            if total_secs > 0.0 {
                                item.progress =
                                    ((current_out_secs / total_secs) * 100.0).clamp(0.0, 99.5);
                            }
                        }
                    }
                } else if let Some(speed_str) = line.strip_prefix("speed=") {
                    if let Some(mult) = parse_ffmpeg_speed_multiplier(speed_str) {
                        current_speed_mult = Some(mult);
                        item.speed = Some(format!("{mult:.1}x"));
                    }
                } else if line.starts_with("progress=") {
                    if total_secs > 0.0 {
                        if let Some(mult) = current_speed_mult {
                            let rem = (total_secs - current_out_secs).max(0.0) / mult;
                            item.eta = format_eta_seconds(rem);
                        }
                    }
                    if line.trim() == "progress=end" {
                        item.progress = item.progress.max(99.0);
                    }
                    if last_emit.elapsed().as_millis() >= 120 {
                        last_emit = Instant::now();
                        self.upsert_and_emit(app, item, false).await;
                    }
                }
            }
        }

        let status = child
            .wait()
            .await
            .map_err(|e| format!("Erreur attente FFmpeg : {e}"))?;
        let stderr_tail = match stderr_handle {
            Some(h) => h.await.unwrap_or_default(),
            None => String::new(),
        };
        self.active_pids.lock().await.remove(&item.id);

        if status.success() && target_path.is_file() {
            Ok(target_path.to_path_buf())
        } else if !stderr_tail.is_empty() {
            Err(stderr_tail)
        } else {
            Err("FFmpeg n'a pas pu convertir ce fichier.".to_string())
        }
    }
}

fn same_drive_prefix(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        match (a.components().next(), b.components().next()) {
            (Some(Component::Prefix(pa)), Some(Component::Prefix(pb))) => pa
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&pb.as_os_str().to_string_lossy()),
            _ => false,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (a, b);
        true
    }
}

fn create_staging_dir(output_dir: &Path, download_id: &str) -> Result<PathBuf, String> {
    let local_tmp = temp_downloads_root();
    let base = if same_drive_prefix(output_dir, &local_tmp) {
        local_tmp
    } else {
        output_dir.join(CROSS_DRIVE_TMP_FOLDER)
    };
    let dir = base.join(download_id);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn clear_dir_contents(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let _ = fs::remove_dir_all(&path);
        } else {
            let _ = fs::remove_file(&path);
        }
    }
}

fn remove_empty_cross_drive_parent(staging_dir: &Path) {
    if let Some(parent) = staging_dir.parent() {
        if parent.file_name().and_then(|n| n.to_str()) == Some(CROSS_DRIVE_TMP_FOLDER) {
            let _ = fs::remove_dir(parent);
        }
    }
}

async fn cleanup_staging_dir_with_retries(dir: &Path) {
    // Windows processes terminated via taskkill can take a short moment to release open .part handles.
    for _ in 0..16 {
        if !dir.exists() {
            break;
        }
        if fs::remove_dir_all(dir).is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    remove_empty_cross_drive_parent(dir);
}

fn cleanup_staging_dir_blocking(dir: &Path) {
    for _ in 0..12 {
        if !dir.exists() {
            break;
        }
        if fs::remove_dir_all(dir).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    remove_empty_cross_drive_parent(dir);
}

fn cleanup_orphaned_staging_dirs_from_paths(default_output_dir: &str, extra_dirs: &[String]) {
    let local_tmp = temp_downloads_root();
    clear_dir_contents(&local_tmp);

    let mut candidate_outputs: HashSet<PathBuf> = HashSet::new();
    if !default_output_dir.trim().is_empty() {
        candidate_outputs.insert(PathBuf::from(default_output_dir));
    }
    for dir in extra_dirs {
        if !dir.trim().is_empty() {
            candidate_outputs.insert(PathBuf::from(dir));
        }
    }
    for out_dir in candidate_outputs {
        let cross_tmp = out_dir.join(CROSS_DRIVE_TMP_FOLDER);
        if cross_tmp.is_dir() {
            let _ = fs::remove_dir_all(&cross_tmp);
        }
    }
}

#[cfg(test)]
fn cleanup_orphaned_staging_dirs(default_output_dir: &str, history: &[DownloadItem]) {
    let dirs: Vec<String> = history.iter().map(|i| i.output_dir.clone()).collect();
    cleanup_orphaned_staging_dirs_from_paths(default_output_dir, &dirs);
}

fn is_partial_artifact_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.ends_with(".part")
        || lower.contains(".part-frag")
        || lower.ends_with(".ytdl")
        || lower.ends_with(".tmp")
        || lower.ends_with(".downplus-moving")
        || lower.contains(".temp.")
}

fn find_completed_file_in_staging(
    staging_dir: &Path,
    reported_path: Option<&str>,
) -> Option<PathBuf> {
    if let Some(raw) = reported_path {
        let candidate = PathBuf::from(raw.trim());
        if candidate.is_file() {
            return Some(candidate);
        }
        if let Some(name) = candidate.file_name() {
            let inside = staging_dir.join(name);
            if inside.is_file() {
                return Some(inside);
            }
        }
    }

    let entries = fs::read_dir(staging_dir).ok()?;
    let mut best: Option<(u64, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if is_partial_artifact_name(name) {
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        if best.as_ref().map(|(s, _)| size >= *s).unwrap_or(true) {
            best = Some((size, path));
        }
    }
    best.map(|(_, p)| p)
}

fn unique_output_path(output_dir: &Path, file_name: &std::ffi::OsStr) -> PathBuf {
    let direct = output_dir.join(file_name);
    if !direct.exists() {
        return direct;
    }

    let path_ref = Path::new(file_name);
    let stem = path_ref
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("media");
    let ext = path_ref.extension().and_then(|e| e.to_str());

    let mut idx = 1u32;
    loop {
        let candidate_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({idx}).{e}"),
            _ => format!("{stem} ({idx})"),
        };
        let candidate = output_dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
        idx += 1;
    }
}

fn move_final_file_to_output(src: &Path, output_dir: &Path) -> Result<PathBuf, String> {
    if !src.is_file() {
        return Err(
            "Le fichier temporaire n'existe plus (téléchargement annulé ou interrompu).".to_string(),
        );
    }
    if !output_dir.is_dir() {
        fs::create_dir_all(output_dir)
            .map_err(|e| format!("Dossier de sortie inaccessible ({}) : {e}", output_dir.display()))?;
    }

    let file_name = src
        .file_name()
        .ok_or_else(|| "Nom de fichier final introuvable.".to_string())?;
    let dst = unique_output_path(output_dir, file_name);

    // Fast path: atomic O(1) rename when staging_dir and output_dir share the same volume
    if fs::rename(src, &dst).is_ok() {
        return Ok(dst);
    }

    // Cross-volume fallback: copy into a hidden temp name, rename atomically, remove temp on error
    let tmp_name = format!(
        ".{}.downplus-moving",
        dst.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("media")
    );
    let tmp_dst = output_dir.join(tmp_name);
    if let Err(e) = fs::copy(src, &tmp_dst) {
        let _ = fs::remove_file(&tmp_dst);
        return Err(format!("Impossible de copier le média vers le dossier de sortie : {e}"));
    }
    if let Err(e) = fs::rename(&tmp_dst, &dst) {
        let _ = fs::remove_file(&tmp_dst);
        return Err(format!("Impossible de finaliser le fichier dans le dossier de sortie : {e}"));
    }
    let _ = fs::remove_file(src);
    Ok(dst)
}

fn apply_youtube_js_and_cookies(
    cmd: &mut tokio::process::Command,
    settings: &AppSettings,
    use_403_fallback_client: bool,
) {
    if let Some(js_rt) = resolve_js_runtime() {
        cmd.args([
            "--js-runtimes",
            &format!("{}:{}", js_rt.runtime, js_rt.binary.path.display()),
        ]);
    }
    cmd.args(["--remote-components", "ejs:github"]);

    if let Some(ref browser) = settings.cookies_browser {
        let b = browser.trim().to_lowercase();
        if !b.is_empty() && b != "none" && b != "aucun" {
            cmd.args(["--cookies-from-browser", &b]);
        }
    }

    if use_403_fallback_client {
        cmd.args([
            "--extractor-args",
            "youtube:player_client=default,web_safari,android_vr",
        ]);
    }
}

fn is_http_403_error(msg: &str) -> bool {
    let lower = msg.to_lowercase();
    lower.contains("403") || lower.contains("forbidden")
}

fn spawn_stream_reader<R: AsyncRead + Unpin + Send + 'static>(
    mut reader: R,
    is_stderr: bool,
    tx: mpsc::UnboundedSender<(bool, String)>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut buf = [0u8; 8192];
        let mut pending: Vec<u8> = Vec::with_capacity(4096);
        loop {
            match reader.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    pending.extend_from_slice(&buf[..n]);
                    let mut start = 0;
                    while let Some(rel) = pending[start..]
                        .iter()
                        .position(|&b| b == b'\n' || b == b'\r')
                    {
                        let end = start + rel;
                        if end > start {
                            let line = String::from_utf8_lossy(&pending[start..end]).trim().to_string();
                            if !line.is_empty() {
                                let _ = tx.send((is_stderr, line));
                            }
                        }
                        start = end + 1;
                    }
                    if start > 0 {
                        pending.drain(..start);
                    }
                }
                Err(_) => break,
            }
        }
        if !pending.is_empty() {
            let line = String::from_utf8_lossy(&pending).trim().to_string();
            if !line.is_empty() {
                let _ = tx.send((is_stderr, line));
            }
        }
    })
}

/// Compute an accurate 0..100 percentage for the current yt-dlp stream.
/// Parts layout:
/// [0] status, [1] _percent_str, [2] _speed_str, [3] _eta_str,
/// [4] downloaded_bytes, [5] total_bytes, [6] total_bytes_estimate,
/// [7] fragment_index, [8] fragment_count, [9] filename
fn compute_stream_percent(parts: &[&str], status: &str) -> Option<f64> {
    if status.eq_ignore_ascii_case("finished") {
        return Some(100.0);
    }

    let frag_idx = parts.get(7).and_then(|s| s.trim().parse::<f64>().ok());
    let frag_cnt = parts.get(8).and_then(|s| s.trim().parse::<f64>().ok());

    // For HLS/DASH fragmented streams (fragment_count > 1), yt-dlp's _percent_str often starts
    // at a bogus "100.0%" on fragment 0 (downloaded=1024, total_bytes_estimate=1024).
    // Fragment ratio is linear and immune to initial size-estimate spikes.
    if let (Some(idx), Some(cnt)) = (frag_idx, frag_cnt) {
        if cnt > 1.0 {
            return Some((idx / cnt * 100.0).clamp(0.0, 99.9));
        }
    }

    let dl = parts.get(4).and_then(|s| s.trim().parse::<f64>().ok());
    let tot_exact = parts.get(5).and_then(|s| s.trim().parse::<f64>().ok());
    let tot_est = parts.get(6).and_then(|s| s.trim().parse::<f64>().ok());

    // Prefer exact byte ratio when total_bytes is known
    if let (Some(d), Some(t)) = (dl, tot_exact) {
        if t > 0.0 {
            return Some((d / t * 100.0).clamp(0.0, 100.0));
        }
    }

    // When only an estimate exists, ignore tiny initial 100% spikes while still downloading
    if let (Some(d), Some(est)) = (dl, tot_est) {
        if est > 0.0 {
            let pct = (d / est * 100.0).clamp(0.0, 100.0);
            if pct >= 99.0 && est <= 65_536.0 {
                return Some(0.0);
            }
            return Some(pct);
        }
    }

    parse_percent(parts.get(1).copied().unwrap_or(""))
}

fn is_final_media_postprocessor(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if lower.contains("thumbnail") && lower.contains("convert") {
        return false;
    }
    lower.contains("merger")
        || lower.contains("extractaudio")
        || lower.contains("remux")
        || lower.contains("videoconvertor")
        || lower.contains("embedthumbnail")
        || lower.contains("metadata")
        || lower.contains("fixup")
}

fn parse_stream_total_bytes(parts: &[&str]) -> Option<u64> {
    if let Some(exact) = parts.get(5).and_then(|s| s.trim().parse::<u64>().ok()) {
        if exact > 0 {
            return Some(exact);
        }
    }
    if let Some(est) = parts.get(6).and_then(|s| s.trim().parse::<u64>().ok()) {
        if est > 65_536 {
            return Some(est);
        }
    }
    None
}

fn compute_overall_progress(mode: &str, stream_index: u32, raw_pct: f64) -> f64 {
    let clamped = raw_pct.clamp(0.0, 100.0);
    if mode == "audio" {
        clamped * 0.95
    } else if stream_index == 0 {
        clamped * 0.88
    } else {
        88.0 + clamped * 0.10
    }
}

fn extract_bracket_download_percent(line: &str) -> Option<f64> {
    let pct_pos = line.find('%')?;
    let before = &line[..pct_pos];
    let token = before.split_whitespace().last()?;
    token.parse::<f64>().ok().map(|v| v.clamp(0.0, 100.0))
}

struct ProbedInfo {
    title: Option<String>,
    thumbnail: Option<String>,
    meta: MediaMeta,
    available_qualities: Vec<String>,
    available_fps: Vec<String>,
    fps_by_quality: HashMap<String, Vec<String>>,
    max_quality: Option<String>,
    max_fps: Option<String>,
    video_sizes: HashMap<String, u64>,
    audio_sizes: HashMap<String, u64>,
}

fn percent_encode_query_value(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for b in input.bytes() {
        let safe = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if safe {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn oembed_endpoint_for_url(url: &str) -> Option<(String, &'static str)> {
    let host = extract_domain(url)?.to_lowercase();
    let enc = percent_encode_query_value(url);
    if host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "youtu.be"
    {
        return Some((
            format!("https://www.youtube.com/oembed?url={enc}&format=json"),
            "YouTube",
        ));
    }
    if host == "tiktok.com" || host.ends_with(".tiktok.com") {
        return Some((
            format!("https://www.tiktok.com/oembed?url={enc}"),
            "TikTok",
        ));
    }
    if host == "vimeo.com" || host.ends_with(".vimeo.com") {
        return Some((
            format!("https://vimeo.com/api/oembed.json?url={enc}"),
            "Vimeo",
        ));
    }
    if host == "soundcloud.com" || host.ends_with(".soundcloud.com") {
        return Some((
            format!("https://soundcloud.com/oembed?format=json&url={enc}"),
            "SoundCloud",
        ));
    }
    if host == "dailymotion.com"
        || host.ends_with(".dailymotion.com")
        || host == "dai.ly"
    {
        return Some((
            format!("https://www.dailymotion.com/services/oembed?format=json&url={enc}"),
            "Dailymotion",
        ));
    }
    None
}

fn parse_oembed_partial(
    url: &str,
    json: &Value,
    fallback_extractor: &str,
) -> Option<ProbePartialEvent> {
    let title = json
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let thumbnail = json
        .get("thumbnail_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        .map(str::to_string);
    let uploader = json
        .get("author_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let duration_secs = json
        .get("duration")
        .and_then(|v| v.as_f64())
        .filter(|d| d.is_finite() && *d > 0.0);

    let aspect_ratio = match (
        json.get("thumbnail_width")
            .or_else(|| json.get("width"))
            .and_then(|v| v.as_f64()),
        json.get("thumbnail_height")
            .or_else(|| json.get("height"))
            .and_then(|v| v.as_f64()),
    ) {
        (Some(w), Some(h)) if w > 0.0 && h > 0.0 => Some(w / h),
        _ => None,
    };

    if title.is_none() && thumbnail.is_none() && uploader.is_none() {
        return None;
    }

    let extractor = json
        .get("provider_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| Some(fallback_extractor.to_string()));

    Some(ProbePartialEvent {
        url: url.to_string(),
        title,
        thumbnail,
        uploader,
        duration_secs,
        release_year: None,
        extractor,
        aspect_ratio,
        referer: None,
    })
}

fn decode_basic_html_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

fn extract_html_attr(tag: &str, attr_name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{attr_name}=");
    let mut search_from = 0;
    while let Some(pos) = lower[search_from..].find(&needle) {
        let abs = search_from + pos;
        let boundary_ok = abs == 0
            || lower.as_bytes()[abs - 1].is_ascii_whitespace()
            || lower.as_bytes()[abs - 1] == b'<';
        let value_start = abs + needle.len();
        if boundary_ok && value_start < tag.len() {
            let rest = &tag[value_start..];
            let first = rest.as_bytes()[0];
            if first == b'"' || first == b'\'' {
                if let Some(end) = rest[1..].find(first as char) {
                    return Some(decode_basic_html_entities(rest[1..1 + end].trim()));
                }
            } else {
                let end = rest
                    .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                    .unwrap_or(rest.len());
                return Some(decode_basic_html_entities(rest[..end].trim()));
            }
        }
        search_from = value_start;
    }
    None
}

fn parse_og_html_partial(url: &str, html: &str) -> Option<ProbePartialEvent> {
    let mut title: Option<String> = None;
    let mut thumbnail: Option<String> = None;
    let mut uploader: Option<String> = None;
    let mut duration_secs: Option<f64> = None;
    let mut extractor: Option<String> = None;

    let lower = html.to_ascii_lowercase();
    let mut cursor = 0;
    while let Some(start_rel) = lower[cursor..].find("<meta") {
        let start = cursor + start_rel;
        let Some(end_rel) = lower[start..].find('>') else {
            break;
        };
        let end = start + end_rel + 1;
        let tag = &html[start..end];
        let key = extract_html_attr(tag, "property")
            .or_else(|| extract_html_attr(tag, "name"))
            .map(|k| k.to_ascii_lowercase());
        if let (Some(k), Some(val)) = (key, extract_html_attr(tag, "content")) {
            let clean = val.trim().to_string();
            if !clean.is_empty() {
                match k.as_str() {
                    "og:title" | "twitter:title" if title.is_none() => title = Some(clean),
                    "og:image" | "twitter:image"
                        if thumbnail.is_none()
                            && (clean.starts_with("http://") || clean.starts_with("https://")) =>
                    {
                        thumbnail = Some(clean)
                    }
                    "author" | "og:video:author" if uploader.is_none() => uploader = Some(clean),
                    "og:site_name" if extractor.is_none() => extractor = Some(clean),
                    "video:duration" if duration_secs.is_none() => {
                        if let Ok(secs) = clean.parse::<f64>() {
                            if secs.is_finite() && secs > 0.0 {
                                duration_secs = Some(secs);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        cursor = end;
    }

    if title.is_none() {
        if let Some(ts) = lower.find("<title") {
            if let Some(gt) = lower[ts..].find('>') {
                let inner_start = ts + gt + 1;
                if let Some(te) = lower[inner_start..].find("</title>") {
                    let raw_title = decode_basic_html_entities(&html[inner_start..inner_start + te]);
                    let trimmed = raw_title.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !trimmed.is_empty() {
                        title = Some(trimmed);
                    }
                }
            }
        }
    }

    if title.is_none() && thumbnail.is_none() {
        return None;
    }

    Some(ProbePartialEvent {
        url: url.to_string(),
        title,
        thumbnail,
        uploader,
        duration_secs,
        release_year: None,
        extractor,
        aspect_ratio: None,
        referer: None,
    })
}

async fn fetch_fast_partial_metadata(url: &str) -> Option<ProbePartialEvent> {
    if is_hls_url(url) {
        return None;
    }
    let client = shared_browser_client();

    if let Some((endpoint, fallback_extractor)) = oembed_endpoint_for_url(url) {
        let resp = client
            .get(&endpoint)
            .timeout(Duration::from_secs(4))
            .send()
            .await
            .ok()?;
        if resp.status().is_success() {
            if let Ok(json) = resp.json::<Value>().await {
                if let Some(partial) = parse_oembed_partial(url, &json, fallback_extractor) {
                    return Some(partial);
                }
            }
        }
        return None;
    }

    // Lightweight HTML <head> preview (capped strictly at 64 KiB so media files are never pulled)
    let mut resp = client
        .get(url)
        .timeout(Duration::from_secs(4))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !content_type.contains("text/html") && !content_type.contains("application/xhtml") {
        return None;
    }

    let mut bytes = Vec::with_capacity(16 * 1024);
    while let Ok(Some(chunk)) = resp.chunk().await {
        let remaining = (64usize * 1024).saturating_sub(bytes.len());
        if remaining == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        if bytes.len() >= 64 * 1024 {
            break;
        }
        if let Ok(text) = std::str::from_utf8(&bytes) {
            if text.to_ascii_lowercase().contains("</head>") {
                break;
            }
        }
    }
    let html = String::from_utf8_lossy(&bytes);
    parse_og_html_partial(url, &html)
}

pub async fn probe_media_before_download(
    app: Option<&AppHandle>,
    raw_url: &str,
    settings: &AppSettings,
) -> Result<ProbedMedia, String> {
    let cleaned_url = clean_input_url(raw_url);
    if cleaned_url.is_empty() {
        return Err("Veuillez coller un lien valide.".to_string());
    }
    if !cleaned_url.starts_with("http://") && !cleaned_url.starts_with("https://") {
        return Err("Le lien doit commencer par http:// ou https://.".to_string());
    }

    let ffmpeg_bin = resolve_binary("ffmpeg", settings.custom_ffmpeg_path.as_deref());
    let ffmpeg_path = ffmpeg_bin.as_ref().map(|b| b.path.as_path());

    // Dedicated Coflix native extractor (coflix.red and all coflix.* mirrors: movies, series, animes, doramas, episodes)
    if crate::coflix::is_coflix_url(&cleaned_url) {
        return crate::coflix::extract_coflix_media(app, &cleaned_url, ffmpeg_path).await;
    }

    // Dedicated Sharecloudy mirror / iframe extractor (movies & series episodes)
    if crate::sharecloudy::is_sharecloudy_mirror_url(&cleaned_url)
        || crate::sharecloudy::is_sharecloudy_iframe_url(&cleaned_url)
    {
        return crate::sharecloudy::extract_sharecloudy_media(app, &cleaned_url, ffmpeg_path).await;
    }

    // Direct / proxied HLS M3U8 probe (e.g. Coflix `?u=<m3u8>&r=<referer>` or direct `.m3u8`)
    // Runs natively in Rust without spawning yt-dlp and unwraps proxy wrappers automatically.
    if let Some((inner_url, inner_ref)) = crate::hls::unwrap_hls_proxy_url(&cleaned_url) {
        if let Ok(probed_hls) =
            probe_native_hls_direct(&inner_url, inner_ref.as_deref(), ffmpeg_path).await
        {
            return Ok(probed_hls);
        }
    }

    let ytdlp_bin = resolve_binary("yt-dlp", settings.custom_ytdlp_path.as_deref())
        .ok_or_else(|| {
            "yt-dlp est introuvable sur cet ordinateur. Installez-le depuis Paramètres → Mises à jour.".to_string()
        })?;

    // YouTube playlist & Mix detection (`/playlist?list=...`, `/watch?v=...&list=PL...`, and
    // Mixes `/watch?v=...&list=RD...`): fetches a selectable checklist quickly via `--flat-playlist`.
    if let Some(yt_pl) = detect_youtube_playlist_target(&cleaned_url) {
        let fast_task = app.cloned().map(|app_handle| {
            let fast_url = cleaned_url.clone();
            let partial_target = yt_pl.playlist_url.clone();
            tokio::spawn(async move {
                if let Some(mut partial) = fetch_fast_partial_metadata(&partial_target).await {
                    partial.url = fast_url;
                    let _ = app_handle.emit("probe-partial", &partial);
                }
            })
        });

        let pl_res = probe_youtube_playlist(
            app,
            &ytdlp_bin.path,
            ffmpeg_path,
            settings,
            &cleaned_url,
            &yt_pl,
        )
        .await;

        if let Some(handle) = fast_task {
            handle.abort();
        }

        match pl_res {
            Ok(Some(probed_playlist)) => return Ok(probed_playlist),
            Ok(None) => {
                // Watch URL whose playlist had < 2 playable items: fall through to single-video probe
            }
            Err(err_msg) => {
                if yt_pl.is_explicit_playlist {
                    return Err(err_msg);
                }
                // Watch URL with private/unavailable playlist parameter: gracefully fall back to single video
            }
        }
    }

    // Run ultra-fast oEmbed / OpenGraph preview in parallel with yt-dlp so title, thumbnail,
    // and channel fill the skeleton preview card within ~150-350ms while formats resolve.
    let fast_task = app.cloned().map(|app_handle| {
        let fast_url = cleaned_url.clone();
        tokio::spawn(async move {
            if let Some(partial) = fetch_fast_partial_metadata(&fast_url).await {
                let _ = app_handle.emit("probe-partial", &partial);
            }
        })
    });

    let mut probe_res = probe_media_metadata_with_err(
        &ytdlp_bin.path,
        ffmpeg_path,
        settings,
        &cleaned_url,
        false,
    )
    .await;

    // Automatic 403 recovery during pre-probe as well
    if let Err(ref err_msg) = probe_res {
        if is_http_403_error(err_msg) {
            let _ = clear_ytdlp_cache(settings).await;
            probe_res = probe_media_metadata_with_err(
                &ytdlp_bin.path,
                ffmpeg_path,
                settings,
                &cleaned_url,
                true,
            )
            .await;
        }
    }

    if let Some(handle) = fast_task {
        handle.abort();
    }

    match probe_res {
        Ok(probed) => {
            let title = probed
                .title
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| derive_fallback_title(&cleaned_url));

            // Immediately push full metadata (including duration) into the preview card
            // before extracting the 2-color card palette from the thumbnail.
            if let Some(app_handle) = app {
                let _ = app_handle.emit(
                    "probe-partial",
                    &ProbePartialEvent {
                        url: cleaned_url.clone(),
                        title: Some(title.clone()),
                        thumbnail: probed.thumbnail.clone(),
                        uploader: probed.meta.uploader.clone(),
                        duration_secs: probed.meta.duration_secs,
                        release_year: probed.meta.release_year.clone(),
                        extractor: probed.meta.extractor.clone(),
                        aspect_ratio: probed.meta.aspect_ratio,
                        referer: None,
                    },
                );
            }

            let mut video_sizes = probed.video_sizes;
            let mut audio_sizes = probed.audio_sizes;
            let mut final_meta = probed.meta;
            if video_sizes.is_empty() && is_hls_url(&cleaned_url) {
                let (m3u8_dur, m3u8_bytes) =
                    probe_hls_manifest_size(&cleaned_url, None, final_meta.duration_secs).await;
                if final_meta.duration_secs.is_none() {
                    final_meta.duration_secs = m3u8_dur;
                }
                if let Some(est_bytes) = m3u8_bytes {
                    video_sizes.insert("Max".to_string(), est_bytes);
                    if let Some(ref q) = probed.max_quality {
                        video_sizes.insert(q.clone(), est_bytes);
                        if let Some(ref f) = probed.max_fps {
                            video_sizes.insert(format!("{q}|{f}"), est_bytes);
                        }
                    }
                }
                if audio_sizes.is_empty() && final_meta.duration_secs.is_some() {
                    audio_sizes = build_audio_size_estimates(final_meta.duration_secs, None);
                }
            }

            let card_colors = match probed.thumbnail.as_deref() {
                Some(thumb_url) => extract_card_colors_from_url(thumb_url).await,
                None => None,
            };
            Ok(ProbedMedia {
                url: cleaned_url,
                title,
                thumbnail: probed.thumbnail,
                meta: final_meta,
                card_colors,
                available_qualities: probed.available_qualities,
                available_fps: probed.available_fps,
                fps_by_quality: probed.fps_by_quality,
                max_quality: probed.max_quality,
                max_fps: probed.max_fps,
                video_sizes,
                audio_sizes,
                referer: None,
                custom_filename: None,
                episodes: Vec::new(),
                coflix: None,
                playlist: None,
            })
        }
        Err(yt_err) => {
            // For raw HLS/M3U8 streams that yt-dlp cannot inspect via JSON, validate via ffprobe + manifest
            if is_hls_url(&cleaned_url) {
                let (hls_probe_opt, (m3u8_dur, m3u8_bytes)) = tokio::join!(
                    probe_hls_via_ffprobe_with_referer(ffmpeg_path, &cleaned_url, None),
                    probe_hls_manifest_size(&cleaned_url, None, None)
                );
                if let Some(hls_probe) = hls_probe_opt {
                    let final_dur = hls_probe.duration.or(m3u8_dur);
                    let final_est = hls_probe.estimated_bytes.or(m3u8_bytes);
                    let mut fps_map = HashMap::new();
                    if let (Some(ref q), Some(ref f)) = (&hls_probe.quality, &hls_probe.fps) {
                        fps_map.insert(q.clone(), vec![f.clone()]);
                    }
                    let mut video_sizes = HashMap::new();
                    if let Some(est_bytes) = final_est {
                        video_sizes.insert("Max".to_string(), est_bytes);
                        if let Some(ref q) = hls_probe.quality {
                            video_sizes.insert(q.clone(), est_bytes);
                            if let Some(ref f) = hls_probe.fps {
                                video_sizes.insert(format!("{q}|{f}"), est_bytes);
                            }
                        }
                    }
                    let audio_sizes = build_audio_size_estimates(final_dur, None);
                    let qualities = hls_probe.quality.clone().into_iter().collect();
                    let fps_list = hls_probe.fps.clone().into_iter().collect();
                    return Ok(ProbedMedia {
                        url: cleaned_url.clone(),
                        title: derive_fallback_title(&cleaned_url),
                        thumbnail: None,
                        meta: MediaMeta {
                            uploader: extract_domain(&cleaned_url),
                            duration_secs: final_dur,
                            extractor: Some("HLS / M3U8".to_string()),
                            ..Default::default()
                        },
                        card_colors: None,
                        available_qualities: qualities,
                        available_fps: fps_list,
                        fps_by_quality: fps_map,
                        max_quality: hls_probe.quality,
                        max_fps: hls_probe.fps,
                        video_sizes,
                        audio_sizes,
                        referer: None,
                        custom_filename: None,
                        episodes: Vec::new(),
                        coflix: None,
                        playlist: None,
                    });
                }
            }
            Err(friendly_probe_error(&yt_err))
        }
    }
}

async fn probe_native_hls_direct(
    m3u8_url: &str,
    referer: Option<&str>,
    ffmpeg_path: Option<&Path>,
) -> Result<ProbedMedia, String> {
    let client = crate::hls::hls_download_client();
    let mut req = client.get(m3u8_url).timeout(Duration::from_secs(18));
    if let Some(r) = referer.filter(|s| !s.trim().is_empty()) {
        req = req.header("Referer", r);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("Impossible d'accéder au flux HLS : {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Le flux HLS a renvoyé HTTP {}.", resp.status().as_u16()));
    }
    let root_text = resp
        .text()
        .await
        .map_err(|e| format!("Impossible de lire le manifeste HLS : {e}"))?;
    if !root_text.contains("#EXTM3U") {
        return Err("Le lien ne renvoie pas une playlist M3U8 valide.".to_string());
    }

    let mut qualities: Vec<String> = Vec::new();
    let mut max_quality: Option<String> = None;
    let mut video_sizes: HashMap<String, u64> = HashMap::new();
    let mut media_url_for_probe = m3u8_url.to_string();

    if root_text.contains("#EXT-X-STREAM-INF") {
        let (variants, _) = crate::hls::parse_master_playlist(&root_text, m3u8_url, true);
        let mut sorted: Vec<_> = variants.iter().collect();
        sorted.sort_by_key(|v| std::cmp::Reverse((v.height.unwrap_or(0), v.bandwidth)));
        for v in &sorted {
            if let Some(h) = v.height {
                let eff_h = match v.width {
                    Some(w) => effective_quality_height(w as u64, h as u64),
                    None => h as u64,
                };
                let label = height_to_quality_label(eff_h).to_string();
                if !qualities.contains(&label) {
                    qualities.push(label);
                }
            }
        }
        max_quality = qualities.first().cloned();
        if let Some(best) = crate::hls::pick_hls_variant(&variants, "Max") {
            media_url_for_probe = best.url.clone();
        }
    }

    let (hls_probe, (m3u8_dur, m3u8_bytes)) = tokio::join!(
        probe_hls_via_ffprobe_with_referer(ffmpeg_path, &media_url_for_probe, referer),
        probe_hls_manifest_size(m3u8_url, referer, None)
    );

    if max_quality.is_none() {
        max_quality = hls_probe.as_ref().and_then(|p| p.quality.clone());
        if let Some(ref mq) = max_quality {
            if !qualities.contains(mq) {
                qualities.push(mq.clone());
            }
        }
    }
    let detected_fps = hls_probe.as_ref().and_then(|p| p.fps.clone());
    let final_dur = m3u8_dur.or_else(|| hls_probe.as_ref().and_then(|p| p.duration));
    let final_est = m3u8_bytes.or_else(|| hls_probe.as_ref().and_then(|p| p.estimated_bytes));

    let mut fps_map: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(ref f) = detected_fps {
        for q in &qualities {
            fps_map.insert(q.clone(), vec![f.clone()]);
        }
    }
    if let Some(est_bytes) = final_est {
        video_sizes.insert("Max".to_string(), est_bytes);
        if let Some(ref mq) = max_quality {
            video_sizes.insert(mq.clone(), est_bytes);
            if let Some(ref f) = detected_fps {
                video_sizes.insert(format!("{mq}|{f}"), est_bytes);
            }
        }
    }
    let audio_sizes = build_audio_size_estimates(final_dur, None);

    Ok(ProbedMedia {
        url: m3u8_url.to_string(),
        title: derive_fallback_title(m3u8_url),
        thumbnail: None,
        meta: MediaMeta {
            uploader: extract_domain(m3u8_url),
            duration_secs: final_dur,
            extractor: Some("HLS / M3U8".to_string()),
            ..Default::default()
        },
        card_colors: None,
        available_qualities: qualities,
        available_fps: detected_fps.clone().into_iter().collect(),
        fps_by_quality: fps_map,
        max_quality,
        max_fps: detected_fps,
        video_sizes,
        audio_sizes,
        referer: referer.map(|s| s.to_string()),
        custom_filename: None,
        episodes: Vec::new(),
        coflix: None,
        playlist: None,
    })
}

const YOUTUBE_PLAYLIST_MAX_ITEMS: usize = 500;
const YOUTUBE_MIX_MAX_ITEMS: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
struct YoutubePlaylistTarget {
    playlist_id: String,
    playlist_url: String,
    initial_video_id: Option<String>,
    is_explicit_playlist: bool,
    is_mix: bool,
}

fn is_youtube_mix_id(list_id: &str) -> bool {
    let upper = list_id.trim().to_ascii_uppercase();
    // Auto-generated infinite Mixes start with `RD` (except curated `RDCLAK...` YouTube Music playlists)
    upper.starts_with("RD") && !upper.starts_with("RDCLAK")
}

fn is_valid_youtube_list_id(list_id: &str) -> bool {
    let trimmed = list_id.trim();
    trimmed.len() >= 2
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn detect_youtube_playlist_target(raw_url: &str) -> Option<YoutubePlaylistTarget> {
    let host = extract_domain(raw_url)?.to_ascii_lowercase();
    let is_yt_host =
        host == "youtube.com" || host.ends_with(".youtube.com") || host == "youtu.be";
    if !is_yt_host {
        return None;
    }

    let without_frag = raw_url.split('#').next().unwrap_or(raw_url);
    let (before_query, query) = without_frag.split_once('?')?;

    let mut list_id: Option<String> = None;
    let mut video_id: Option<String> = None;

    for pair in query.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = crate::hls::percent_decode(v.trim());
        if val.is_empty() {
            continue;
        }
        if key.eq_ignore_ascii_case("list") && list_id.is_none() {
            list_id = Some(val);
        } else if key.eq_ignore_ascii_case("v") && video_id.is_none() {
            video_id = Some(val);
        }
    }

    let list_id = list_id?;
    if !is_valid_youtube_list_id(&list_id) {
        return None;
    }

    // Extract path component after scheme + host
    let path = before_query
        .split_once("://")
        .map(|(_, rest)| rest.split_once('/').map(|(_, p)| p).unwrap_or(""))
        .unwrap_or("")
        .trim_matches('/');

    if host == "youtu.be" && video_id.is_none() {
        let seg = path.split('/').next().unwrap_or("").trim();
        if !seg.is_empty() && !seg.eq_ignore_ascii_case("playlist") {
            video_id = Some(seg.to_string());
        }
    }

    let is_explicit_playlist = path.eq_ignore_ascii_case("playlist");
    let is_mix = is_youtube_mix_id(&list_id);

    // YouTube Mixes (`RD...`) require the seed `v=` watch URL to resolve cleanly in yt-dlp,
    // whereas regular playlists resolve faster via `/playlist?list=...`.
    let playlist_url = if is_mix {
        if let Some(ref vid) = video_id {
            format!("https://www.youtube.com/watch?v={vid}&list={list_id}")
        } else {
            raw_url.to_string()
        }
    } else {
        format!("https://www.youtube.com/playlist?list={list_id}")
    };

    Some(YoutubePlaylistTarget {
        playlist_id: list_id,
        playlist_url,
        initial_video_id: video_id,
        is_explicit_playlist,
        is_mix,
    })
}

fn is_unavailable_playlist_entry_title(title: &str) -> bool {
    let lower = title.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "[deleted video]"
            | "[private video]"
            | "[unavailable video]"
            | "deleted video"
            | "private video"
    )
}

fn pick_compact_thumbnail(val: Option<&Value>, fallback_video_id: Option<&str>) -> Option<String> {
    if let Some(arr) = val.and_then(|v| v.as_array()) {
        // Prefer a crisp compact thumbnail (~320-640px wide) for smooth list scrolling
        let mut best_small: Option<(u64, String)> = None;
        let mut last_valid: Option<String> = None;
        for t in arr {
            let Some(u) = t.get("url").and_then(|v| v.as_str()).map(str::trim) else {
                continue;
            };
            if !u.starts_with("http://") && !u.starts_with("https://") {
                continue;
            }
            last_valid = Some(u.to_string());
            if let Some(w) = t.get("width").and_then(|v| v.as_u64()) {
                if (240..=640).contains(&w) {
                    if best_small.as_ref().is_none_or(|(bw, _)| w > *bw) {
                        best_small = Some((w, u.to_string()));
                    }
                }
            }
        }
        if let Some((_, u)) = best_small {
            return Some(u);
        }
        if let Some(u) = last_valid {
            return Some(u);
        }
    }
    fallback_video_id
        .filter(|id| !id.trim().is_empty())
        .map(|id| format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"))
}

struct ParsedYoutubePlaylist {
    title: String,
    uploader: Option<String>,
    thumbnail: Option<String>,
    total_duration_secs: Option<f64>,
    total_count: usize,
    items: Vec<PlaylistVideoItem>,
}

fn parse_youtube_flat_playlist_json(json: &Value) -> ParsedYoutubePlaylist {
    let title = json
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Playlist YouTube")
        .to_string();

    let uploader = json
        .get("uploader")
        .or_else(|| json.get("channel"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut items = Vec::new();
    let mut total_dur = 0.0_f64;
    let mut any_dur = false;

    if let Some(entries) = json.get("entries").and_then(|v| v.as_array()) {
        for entry in entries {
            let Some(id) = entry
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };

            let raw_title = entry
                .get("title")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if raw_title.is_empty() || is_unavailable_playlist_entry_title(raw_title) {
                continue;
            }

            let availability = entry
                .get("availability")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(availability.as_str(), "private" | "needs_auth")
                && entry.get("duration").is_none()
            {
                continue;
            }

            let duration_secs = entry
                .get("duration")
                .and_then(|v| v.as_f64())
                .filter(|d| d.is_finite() && *d > 0.0);
            if let Some(d) = duration_secs {
                total_dur += d;
                any_dur = true;
            }

            let entry_uploader = entry
                .get("channel")
                .or_else(|| entry.get("uploader"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);

            let entry_thumb = pick_compact_thumbnail(entry.get("thumbnails"), Some(id));
            let watch_url = format!("https://www.youtube.com/watch?v={id}");

            items.push(PlaylistVideoItem {
                id: id.to_string(),
                index: (items.len() + 1) as u32,
                title: raw_title.to_string(),
                url: watch_url,
                thumbnail: entry_thumb,
                duration_secs,
                uploader: entry_uploader,
            });
        }
    }

    let reported_count = json
        .get("playlist_count")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(items.len())
        .max(items.len());

    let thumbnail = pick_compact_thumbnail(json.get("thumbnails"), None)
        .or_else(|| {
            json.get("thumbnail")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
                .map(str::to_string)
        })
        .or_else(|| items.first().and_then(|it| it.thumbnail.clone()));

    ParsedYoutubePlaylist {
        title,
        uploader,
        thumbnail,
        total_duration_secs: any_dur.then_some(total_dur),
        total_count: reported_count,
        items,
    }
}

async fn run_ytdlp_flat_playlist(
    ytdlp_path: &Path,
    ffmpeg_path: Option<&Path>,
    settings: &AppSettings,
    playlist_url: &str,
    max_items: usize,
    use_403_fallback: bool,
) -> Result<Value, String> {
    let mut cmd = hidden_tokio_command(ytdlp_path);
    cmd.env("PYTHONIOENCODING", "utf-8").env("PYTHONUTF8", "1");
    let limit_str = max_items.to_string();
    cmd.args([
        "--flat-playlist",
        "--dump-single-json",
        "--no-warnings",
        "--no-colors",
        "--skip-download",
        "--ignore-errors",
        "--socket-timeout",
        "15",
        "--playlist-end",
        &limit_str,
    ]);
    apply_youtube_js_and_cookies(&mut cmd, settings, use_403_fallback);
    if let Some(ff) = ffmpeg_path {
        if let Some(parent) = ff.parent() {
            cmd.args(["--ffmpeg-location", &parent.to_string_lossy()]);
        }
    }
    cmd.arg(playlist_url)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let output = tokio::time::timeout(Duration::from_secs(35), cmd.output())
        .await
        .map_err(|_| "Délai dépassé lors de l'analyse de la playlist YouTube.".to_string())?
        .map_err(|e| format!("Impossible d'exécuter yt-dlp : {e}"))?;

    if !output.status.success() && output.stdout.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let best_err = stderr
            .lines()
            .rev()
            .find(|l| l.contains("ERROR:"))
            .or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty()))
            .unwrap_or("Impossible de charger cette playlist YouTube.");
        return Err(best_err.trim().to_string());
    }

    serde_json::from_slice::<Value>(&output.stdout)
        .map_err(|_| "Réponse de playlist invalide renvoyée par yt-dlp.".to_string())
}

async fn probe_youtube_playlist(
    app: Option<&AppHandle>,
    ytdlp_path: &Path,
    ffmpeg_path: Option<&Path>,
    settings: &AppSettings,
    original_url: &str,
    target: &YoutubePlaylistTarget,
) -> Result<Option<ProbedMedia>, String> {
    let max_items = if target.is_mix {
        YOUTUBE_MIX_MAX_ITEMS
    } else {
        YOUTUBE_PLAYLIST_MAX_ITEMS
    };
    let mut json_res = run_ytdlp_flat_playlist(
        ytdlp_path,
        ffmpeg_path,
        settings,
        &target.playlist_url,
        max_items,
        false,
    )
    .await;

    if let Err(ref err_msg) = json_res {
        if is_http_403_error(err_msg) {
            let _ = clear_ytdlp_cache(settings).await;
            json_res = run_ytdlp_flat_playlist(
                ytdlp_path,
                ffmpeg_path,
                settings,
                &target.playlist_url,
                max_items,
                true,
            )
            .await;
        }
    }

    let json = json_res.map_err(|e| friendly_probe_error(&e))?;
    let parsed = parse_youtube_flat_playlist_json(&json);

    if parsed.items.is_empty() {
        if target.is_explicit_playlist {
            return Err("Cette playlist YouTube est vide, privée ou inaccessible.".to_string());
        }
        return Ok(None);
    }

    // If pasted from `/watch?v=...&list=...` and playlist only has 1 item, treat as a regular video
    if !target.is_explicit_playlist && parsed.items.len() < 2 {
        return Ok(None);
    }

    if let Some(app_handle) = app {
        let _ = app_handle.emit(
            "probe-partial",
            &ProbePartialEvent {
                url: original_url.to_string(),
                title: Some(parsed.title.clone()),
                thumbnail: parsed.thumbnail.clone(),
                uploader: parsed.uploader.clone(),
                duration_secs: parsed.total_duration_secs,
                release_year: None,
                extractor: Some("YouTube".to_string()),
                aspect_ratio: Some(16.0 / 9.0),
                referer: None,
            },
        );
    }

    let card_colors = match parsed.thumbnail.as_deref() {
        Some(thumb_url) => extract_card_colors_from_url(thumb_url).await,
        None => None,
    };

    Ok(Some(ProbedMedia {
        url: original_url.to_string(),
        title: parsed.title,
        thumbnail: parsed.thumbnail,
        meta: MediaMeta {
            uploader: parsed.uploader,
            view_count: None,
            like_count: None,
            duration_secs: parsed.total_duration_secs,
            release_year: None,
            genre: None,
            extractor: Some("YouTube".to_string()),
            aspect_ratio: Some(16.0 / 9.0),
        },
        card_colors,
        available_qualities: Vec::new(),
        available_fps: Vec::new(),
        fps_by_quality: HashMap::new(),
        max_quality: None,
        max_fps: None,
        video_sizes: HashMap::new(),
        audio_sizes: HashMap::new(),
        referer: None,
        custom_filename: None,
        episodes: Vec::new(),
        coflix: None,
        playlist: Some(PlaylistMediaData {
            playlist_id: target.playlist_id.clone(),
            total_count: if target.is_mix {
                parsed.items.len()
            } else {
                parsed.total_count
            },
            initial_video_id: target.initial_video_id.clone(),
            items: parsed.items,
        }),
    }))
}

pub struct HlsProbeResult {
    pub duration: Option<f64>,
    pub quality: Option<String>,
    pub fps: Option<String>,
    pub estimated_bytes: Option<u64>,
}

fn resolve_relative_url(base_url: &str, candidate: &str) -> String {
    let trimmed = candidate.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return trimmed.to_string();
    }
    let clean_base = base_url.split(['?', '#']).next().unwrap_or(base_url);
    if trimmed.starts_with("//") {
        let scheme = if clean_base.starts_with("http://") {
            "http:"
        } else {
            "https:"
        };
        return format!("{scheme}{trimmed}");
    }
    if trimmed.starts_with('/') {
        if let Some(scheme_pos) = clean_base.find("://") {
            let after_scheme = scheme_pos + 3;
            let origin_end = clean_base[after_scheme..]
                .find('/')
                .map(|off| after_scheme + off)
                .unwrap_or(clean_base.len());
            return format!("{}{trimmed}", &clean_base[..origin_end]);
        }
    }
    if let Some(last_slash) = clean_base.rfind('/') {
        return format!("{}/{trimmed}", &clean_base[..last_slash]);
    }
    trimmed.to_string()
}

fn parse_m3u8_numeric_attr(line: &str, key: &str) -> Option<u64> {
    let upper = line.to_ascii_uppercase();
    let needle = format!("{key}=");
    let mut from = 0;
    while let Some(rel) = upper[from..].find(&needle) {
        let pos = from + rel;
        let boundary_ok = pos == 0
            || matches!(
                upper.as_bytes()[pos - 1],
                b',' | b':' | b' ' | b'\t'
            );
        let val_start = pos + needle.len();
        if boundary_ok && val_start < line.len() {
            let digits: String = line[val_start..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(n) = digits.parse::<u64>() {
                if n > 0 {
                    return Some(n);
                }
            }
        }
        from = val_start;
    }
    None
}

/// Parses a master HLS playlist and returns the highest-bandwidth variant `(url, avg_bw, peak_bw)`.
fn parse_master_m3u8_best_variant(
    playlist: &str,
    base_url: &str,
) -> Option<(String, Option<u64>, Option<u64>)> {
    let mut best: Option<(u64, String, Option<u64>, Option<u64>)> = None;
    let mut pending_info: Option<(Option<u64>, Option<u64>)> = None;

    for raw_line in playlist.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("#EXT-X-STREAM-INF:") {
            let avg_bw = parse_m3u8_numeric_attr(line, "AVERAGE-BANDWIDTH");
            let bw = parse_m3u8_numeric_attr(line, "BANDWIDTH");
            pending_info = Some((avg_bw, bw));
        } else if !line.starts_with('#') {
            if let Some((avg_bw, bw)) = pending_info.take() {
                let score = avg_bw.or(bw).unwrap_or(0);
                let resolved = resolve_relative_url(base_url, line);
                let replace = best.as_ref().map(|(s, _, _, _)| score >= *s).unwrap_or(true);
                if replace {
                    best = Some((score, resolved, avg_bw, bw));
                }
            }
        }
    }

    best.map(|(_, url, avg_bw, bw)| (url, avg_bw, bw))
}

/// Parses a media HLS playlist returning `(total_duration_secs, vec of (seg_duration, seg_url))`.
fn parse_media_m3u8_segments(playlist: &str, base_url: &str) -> (f64, Vec<(f64, String)>) {
    let mut total_dur = 0.0f64;
    let mut segments: Vec<(f64, String)> = Vec::new();
    let mut pending_dur: Option<f64> = None;

    for raw_line in playlist.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let num_part = rest.split(',').next().unwrap_or("").trim();
            if let Ok(d) = num_part.parse::<f64>() {
                if d.is_finite() && d > 0.0 {
                    pending_dur = Some(d);
                }
            }
        } else if !line.starts_with('#') {
            if let Some(d) = pending_dur.take() {
                total_dur += d;
                segments.push((d, resolve_relative_url(base_url, line)));
            }
        }
    }

    (total_dur, segments)
}

async fn head_content_length(
    client: &reqwest::Client,
    url: &str,
    referer: Option<&str>,
) -> Option<u64> {
    let mut req = client.head(url).timeout(Duration::from_secs(4));
    if let Some(r) = referer {
        req = req.header("Referer", r);
        let origin = r.trim_end_matches('/');
        req = req.header("Origin", origin);
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&len| len > 0)
}

async fn fetch_m3u8_text(
    client: &reqwest::Client,
    url: &str,
    referer: Option<&str>,
) -> Option<String> {
    let mut req = client.get(url).timeout(Duration::from_secs(6));
    if let Some(r) = referer {
        req = req.header("Referer", r);
        let origin = r.trim_end_matches('/');
        req = req.header("Origin", origin);
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let text = resp.text().await.ok()?;
    text.contains("#EXTM3U").then_some(text)
}

/// Estimates total HLS/M3U8 download size and duration by reading the manifest's
/// `AVERAGE-BANDWIDTH`/`BANDWIDTH` tags and/or sampling up to 3 representative media segments
/// via lightweight HTTP `HEAD` requests (adds zero extra latency when run alongside ffprobe).
pub async fn probe_hls_manifest_size(
    m3u8_url: &str,
    referer: Option<&str>,
    known_duration: Option<f64>,
) -> (Option<f64>, Option<u64>) {
    let client = shared_browser_client();
    let Some(root_text) = fetch_m3u8_text(client, m3u8_url, referer).await else {
        return (known_duration, None);
    };

    let mut media_url = m3u8_url.to_string();
    let mut media_text = root_text.clone();
    let mut variant_avg_bw: Option<u64> = None;
    let mut variant_peak_bw: Option<u64> = None;

    if let Some((var_url, avg_bw, peak_bw)) =
        parse_master_m3u8_best_variant(&root_text, m3u8_url)
    {
        variant_avg_bw = avg_bw;
        variant_peak_bw = peak_bw;
        if let Some(sub_text) = fetch_m3u8_text(client, &var_url, referer).await {
            media_url = var_url;
            media_text = sub_text;
        }
    }

    let (playlist_dur, segments) = parse_media_m3u8_segments(&media_text, &media_url);
    let total_dur = if playlist_dur > 1.0 {
        Some(playlist_dur)
    } else {
        known_duration.filter(|&d| d.is_finite() && d > 0.0)
    };

    // Prefer accurate AVERAGE-BANDWIDTH when declared in the master manifest
    if let (Some(avg_bw), Some(dur)) = (variant_avg_bw, total_dur) {
        let est = ((avg_bw as f64) * dur / 8.0).round() as u64;
        if est > 0 {
            return (total_dur, Some(est));
        }
    }

    // Sample up to 3 spread-out segments via HTTP HEAD to measure real bytes/sec
    if !segments.is_empty() {
        let n = segments.len();
        let mut indices: Vec<usize> = if n <= 3 {
            (0..n).collect()
        } else {
            vec![n / 4, n / 2, (3 * n) / 4]
        };
        indices.dedup();

        let futs = indices.iter().map(|&idx| {
            let (seg_dur, ref seg_url) = segments[idx];
            async move {
                let bytes = head_content_length(client, seg_url, referer).await?;
                Some((seg_dur, bytes))
            }
        });
        let sampled: Vec<(f64, u64)> = futures_util::future::join_all(futs)
            .await
            .into_iter()
            .flatten()
            .collect();

        if !sampled.is_empty() {
            let sum_bytes: f64 = sampled.iter().map(|(_, b)| *b as f64).sum();
            let sum_dur: f64 = sampled.iter().map(|(d, _)| *d).sum();
            if sum_dur > 0.0 {
                if let Some(dur) = total_dur {
                    let est = (sum_bytes / sum_dur * dur).round() as u64;
                    if est > 0 {
                        return (total_dur, Some(est));
                    }
                } else {
                    let est = (sum_bytes / (sampled.len() as f64) * (n as f64)).round() as u64;
                    if est > 0 {
                        return (total_dur, Some(est));
                    }
                }
            }
        }
    }

    // Final fallback: peak BANDWIDTH adjusted by typical 0.85 avg/peak ratio
    if let (Some(peak_bw), Some(dur)) = (variant_peak_bw, total_dur) {
        let est = ((peak_bw as f64) * 0.85 * dur / 8.0).round() as u64;
        if est > 0 {
            return (total_dur, Some(est));
        }
    }

    (total_dur, None)
}

pub async fn probe_hls_via_ffprobe_with_referer(
    ffmpeg_path: Option<&Path>,
    url: &str,
    referer: Option<&str>,
) -> Option<HlsProbeResult> {
    let ffprobe_path = resolve_binary("ffprobe", None)
        .map(|b| b.path)
        .or_else(|| {
            ffmpeg_path.and_then(|ff| {
                let sibling = ff
                    .parent()?
                    .join(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" });
                sibling.is_file().then_some(sibling)
            })
        })?;

    let mut cmd = hidden_tokio_command(&ffprobe_path);
    cmd.args(["-v", "error"]);
    if let Some(r) = referer {
        cmd.args(["-headers", &format!("Referer: {r}\r\n")]);
    }
    cmd.args([
        "-show_entries",
        "format=duration,bit_rate,size:stream=codec_type,width,height,r_frame_rate,bit_rate",
        "-of",
        "json",
        url,
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    let output = tokio::time::timeout(std::time::Duration::from_secs(12), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }

    let json: Value = serde_json::from_slice(&output.stdout).ok()?;
    let duration = json
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|d| d.as_str())
        .and_then(|s| s.parse::<f64>().ok());
    let format_size = json
        .get("format")
        .and_then(|f| f.get("size"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&sz| sz > 0);
    let format_bit_rate = json
        .get("format")
        .and_then(|f| f.get("bit_rate"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|&b| b.is_finite() && b > 0.0);

    let mut best_eff_height: u64 = 0;
    let mut best_fps: f64 = 0.0;
    let mut stream_bitrate_sum: f64 = 0.0;
    if let Some(streams) = json.get("streams").and_then(|v| v.as_array()) {
        for s in streams {
            if let Some(br) = s
                .get("bit_rate")
                .and_then(|v| v.as_str())
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|&b| b.is_finite() && b > 0.0)
            {
                stream_bitrate_sum += br;
            }
            if s.get("codec_type").and_then(|v| v.as_str()) != Some("video") {
                continue;
            }
            let w = s.get("width").and_then(|v| v.as_u64()).unwrap_or(0);
            let h = s.get("height").and_then(|v| v.as_u64()).unwrap_or(0);
            let eff_h = effective_quality_height(w, h);
            if eff_h > best_eff_height {
                best_eff_height = eff_h;
            }
            if let Some(rate) = s.get("r_frame_rate").and_then(|v| v.as_str()) {
                let parts: Vec<&str> = rate.split('/').collect();
                if parts.len() == 2 {
                    if let (Ok(num), Ok(den)) = (parts[0].parse::<f64>(), parts[1].parse::<f64>()) {
                        if den > 0.0 && num / den > best_fps && num / den <= 240.0 {
                            best_fps = num / den;
                        }
                    }
                }
            }
        }
    }

    let estimated_bytes = format_size.or_else(|| {
        let dur = duration.filter(|&d| d.is_finite() && d > 0.0)?;
        let br = format_bit_rate.or_else(|| (stream_bitrate_sum > 0.0).then_some(stream_bitrate_sum))?;
        let est = (br * dur / 8.0).round();
        (est.is_finite() && est > 0.0).then_some(est as u64)
    });

    Some(HlsProbeResult {
        duration,
        quality: (best_eff_height > 0).then(|| height_to_quality_label(best_eff_height).to_string()),
        fps: (best_fps > 0.0).then(|| normalize_fps_label(best_fps)),
        estimated_bytes,
    })
}

fn friendly_probe_error(raw: &str) -> String {
    let cleaned = raw.replace("ERROR:", "").trim().to_string();
    let lower = cleaned.to_lowercase();
    if lower.contains("403") || lower.contains("forbidden") {
        "Accès refusé par le serveur (HTTP 403). Activez les cookies navigateur ou mettez à jour yt-dlp dans Paramètres.".to_string()
    } else if lower.contains("private video") || lower.contains("sign in to confirm") {
        "Cette vidéo est privée ou requiert une connexion (essayez avec les cookies navigateur dans Paramètres).".to_string()
    } else if lower.contains("video unavailable") || lower.contains("this video is not available") {
        "Cette vidéo est introuvable ou indisponible.".to_string()
    } else if lower.contains("unsupported url") {
        "Ce lien n'est pas pris en charge par yt-dlp.".to_string()
    } else if lower.contains("timed out") || lower.contains("getaddrinfo") || lower.contains("unable to download webpage") {
        "Impossible de joindre le serveur. Vérifiez votre connexion ou l'URL.".to_string()
    } else if cleaned.is_empty() {
        "Impossible de récupérer les informations de ce média.".to_string()
    } else {
        cleaned
    }
}

async fn probe_media_metadata_with_err(
    ytdlp_path: &Path,
    ffmpeg_path: Option<&Path>,
    settings: &AppSettings,
    url: &str,
    use_403_fallback: bool,
) -> Result<ProbedInfo, String> {
    let mut cmd = hidden_tokio_command(ytdlp_path);
    cmd.env("PYTHONIOENCODING", "utf-8").env("PYTHONUTF8", "1");
    cmd.args([
        "--dump-single-json",
        "--no-playlist",
        "--no-warnings",
        "--no-colors",
        "--skip-download",
        "--socket-timeout",
        "15",
    ]);
    apply_youtube_js_and_cookies(&mut cmd, settings, use_403_fallback);
    if let Some(ff) = ffmpeg_path {
        if let Some(parent) = ff.parent() {
            cmd.args(["--ffmpeg-location", &parent.to_string_lossy()]);
        }
    }
    cmd.arg(url).stdout(Stdio::piped()).stderr(Stdio::piped());

    let output = tokio::time::timeout(std::time::Duration::from_secs(25), cmd.output())
        .await
        .map_err(|_| "Délai dépassé lors de la recherche du média (timeout).".to_string())?
        .map_err(|e| format!("Impossible d'exécuter yt-dlp : {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let best_err = stderr
            .lines()
            .rev()
            .find(|l| l.contains("ERROR:"))
            .or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty()))
            .unwrap_or("Impossible de récupérer les informations du média.");
        return Err(best_err.trim().to_string());
    }

    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| "Réponse de métadonnées invalide renvoyée par yt-dlp.".to_string())?;

    // Cache direct HTTP(S) stream URLs & headers for our native multi-connection HTTP Range engine
    let direct_http_formats = crate::http_range::extract_direct_http_formats(&json);
    if !direct_http_formats.is_empty() {
        let cleaned_key = clean_input_url(url);
        crate::http_range::cache_probed_http_formats(url, direct_http_formats.clone());
        if cleaned_key != url {
            crate::http_range::cache_probed_http_formats(&cleaned_key, direct_http_formats);
        }
    }

    let title = json
        .get("title")
        .and_then(|v| v.as_str())
        .map(String::from);

    let mut thumbnail = json
        .get("thumbnail")
        .and_then(|v| v.as_str())
        .map(String::from);
    let mut aspect_ratio: Option<f64> = None;

    if let Some(thumbs) = json.get("thumbnails").and_then(|v| v.as_array()) {
        for t in thumbs.iter().rev() {
            let w = t.get("width").and_then(|v| v.as_f64());
            let h = t.get("height").and_then(|v| v.as_f64());
            if let (Some(w), Some(h)) = (w, h) {
                if w > 0.0 && h > 0.0 {
                    aspect_ratio = Some(w / h);
                    if thumbnail.is_none() {
                        thumbnail = t.get("url").and_then(|v| v.as_str()).map(String::from);
                    }
                    break;
                }
            }
        }
    }

    let uploader = json
        .get("uploader")
        .or_else(|| json.get("channel"))
        .or_else(|| json.get("artist"))
        .and_then(|v| v.as_str())
        .map(String::from);

    let view_count = json.get("view_count").and_then(|v| v.as_u64());
    let like_count = json.get("like_count").and_then(|v| v.as_u64());
    let duration_secs = json.get("duration").and_then(|v| v.as_f64());

    let release_year = json
        .get("release_year")
        .and_then(|v| v.as_u64())
        .map(|y| y.to_string())
        .or_else(|| {
            json.get("upload_date")
                .and_then(|v| v.as_str())
                .filter(|s| s.len() >= 4)
                .map(|s| s[..4].to_string())
        });

    let genre = json
        .get("genre")
        .and_then(|v| v.as_str())
        .map(String::from)
        .or_else(|| {
            json.get("categories")
                .and_then(|v| v.as_array())
                .and_then(|arr| arr.first())
                .and_then(|v| v.as_str())
                .map(String::from)
        });

    let extractor = json
        .get("extractor_key")
        .or_else(|| json.get("extractor"))
        .and_then(|v| v.as_str())
        .map(String::from);

    let (available_qualities, available_fps, fps_by_quality) =
        extract_available_video_options(&json);
    let max_quality = available_qualities.first().cloned();
    let max_fps = max_quality
        .as_ref()
        .and_then(|q| fps_by_quality.get(q))
        .and_then(|list| list.first())
        .cloned()
        .or_else(|| available_fps.first().cloned());
    let (video_sizes, audio_sizes) = extract_estimated_sizes(
        &json,
        duration_secs,
        max_quality.as_deref(),
        max_fps.as_deref(),
    );

    Ok(ProbedInfo {
        title,
        thumbnail,
        meta: MediaMeta {
            uploader,
            view_count,
            like_count,
            duration_secs,
            release_year,
            genre,
            extractor,
            aspect_ratio,
        },
        available_qualities,
        available_fps,
        fps_by_quality,
        max_quality,
        max_fps,
        video_sizes,
        audio_sizes,
    })
}

/// Computes the standard 16:9-equivalent quality height for any aspect ratio so cropped
/// widescreen/cinemascope films (e.g. 1916×956 or 1920×800 for 1080p, 3840×1600 for 4K)
/// are classified accurately instead of being mislabeled as a lower tier and re-encoded.
fn effective_quality_height(w: u64, h: u64) -> u64 {
    if w > 0 && h > 0 {
        let short = w.min(h);
        let long = w.max(h);
        short.max((long * 9 + 8) / 16)
    } else {
        h.max(w)
    }
}

fn height_to_quality_label(eff_height: u64) -> &'static str {
    if eff_height >= 3800 {
        "8K"
    } else if eff_height >= 2000 {
        "4K"
    } else if eff_height >= 1350 {
        "2K"
    } else if eff_height >= 1000 {
        "HD"
    } else if eff_height >= 680 {
        "720p"
    } else if eff_height >= 440 {
        "480p"
    } else if eff_height >= 320 {
        "360p"
    } else {
        "240p"
    }
}

fn quality_rank(label: &str) -> u32 {
    match label.to_uppercase().as_str() {
        "8K" | "4320P" => 4320,
        "4K" | "2160P" => 2160,
        "2K" | "1440P" => 1440,
        "HD" | "1080P" | "FHD" => 1080,
        "720P" => 720,
        "480P" => 480,
        "360P" => 360,
        "240P" => 240,
        _ => 0,
    }
}

fn normalize_fps_label(fps: f64) -> String {
    let rounded = if fps >= 55.0 && fps <= 65.0 {
        60
    } else if fps >= 47.0 && fps < 55.0 {
        50
    } else if fps >= 27.0 && fps <= 33.0 {
        30
    } else if fps >= 24.5 && fps < 27.0 {
        25
    } else if fps >= 22.0 && fps < 24.5 {
        24
    } else {
        fps.round().max(1.0) as u32
    };
    format!("{rounded} IPS")
}

fn fps_rank(label: &str) -> u32 {
    label
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse::<u32>()
        .unwrap_or(0)
}

fn extract_available_video_options(
    json: &Value,
) -> (Vec<String>, Vec<String>, HashMap<String, Vec<String>>) {
    let mut qualities_set: HashSet<String> = HashSet::new();
    let mut fps_set: HashSet<String> = HashSet::new();
    let mut fps_by_q: HashMap<String, HashSet<String>> = HashMap::new();

    if let Some(formats) = json.get("formats").and_then(|v| v.as_array()) {
        for f in formats {
            let vcodec = f.get("vcodec").and_then(|v| v.as_str()).unwrap_or("none");
            let ext = f.get("ext").and_then(|v| v.as_str()).unwrap_or("");
            if vcodec.eq_ignore_ascii_case("none") || ext.eq_ignore_ascii_case("mhtml") {
                continue;
            }
            let w = f.get("width").and_then(|v| v.as_u64()).unwrap_or(0);
            let h = f.get("height").and_then(|v| v.as_u64()).unwrap_or(0);
            let eff_h = effective_quality_height(w, h);
            if eff_h < 140 {
                continue;
            }
            let q_label = height_to_quality_label(eff_h).to_string();
            qualities_set.insert(q_label.clone());

            if let Some(fps) = f.get("fps").and_then(|v| v.as_f64()) {
                if fps >= 10.0 && fps <= 240.0 {
                    let f_label = normalize_fps_label(fps);
                    fps_set.insert(f_label.clone());
                    fps_by_q.entry(q_label).or_default().insert(f_label);
                }
            }
        }
    }

    // Single-format fallback (some extractors expose top-level height/fps without formats array)
    if qualities_set.is_empty() {
        let w = json.get("width").and_then(|v| v.as_u64()).unwrap_or(0);
        let h = json.get("height").and_then(|v| v.as_u64()).unwrap_or(0);
        let eff_h = effective_quality_height(w, h);
        if eff_h >= 140 {
            let q_label = height_to_quality_label(eff_h).to_string();
            qualities_set.insert(q_label.clone());
            if let Some(fps) = json.get("fps").and_then(|v| v.as_f64()) {
                if fps >= 10.0 && fps <= 240.0 {
                    let f_label = normalize_fps_label(fps);
                    fps_set.insert(f_label.clone());
                    fps_by_q.entry(q_label).or_default().insert(f_label);
                }
            }
        }
    }

    let mut qualities: Vec<String> = qualities_set.into_iter().collect();
    qualities.sort_by(|a, b| quality_rank(b).cmp(&quality_rank(a)));

    let mut all_fps: Vec<String> = fps_set.into_iter().collect();
    all_fps.sort_by(|a, b| fps_rank(b).cmp(&fps_rank(a)));

    let mut fps_by_quality: HashMap<String, Vec<String>> = HashMap::new();
    for (q, set) in fps_by_q {
        let mut list: Vec<String> = set.into_iter().collect();
        list.sort_by(|a, b| fps_rank(b).cmp(&fps_rank(a)));
        fps_by_quality.insert(q, list);
    }

    (qualities, all_fps, fps_by_quality)
}

fn estimate_format_bytes(f: &Value, duration_secs: Option<f64>) -> Option<u64> {
    if let Some(exact) = f.get("filesize").and_then(|v| v.as_u64()).filter(|&n| n > 0) {
        return Some(exact);
    }
    if let Some(approx) = f
        .get("filesize_approx")
        .and_then(|v| v.as_u64())
        .filter(|&n| n > 0)
    {
        return Some(approx);
    }
    let dur = duration_secs.filter(|&d| d.is_finite() && d > 0.0)?;
    let kbps = f
        .get("tbr")
        .and_then(|v| v.as_f64())
        .filter(|&r| r.is_finite() && r > 0.0)
        .or_else(|| {
            let v = f.get("vbr").and_then(|x| x.as_f64()).unwrap_or(0.0);
            let a = f.get("abr").and_then(|x| x.as_f64()).unwrap_or(0.0);
            let sum = v + a;
            (sum.is_finite() && sum > 0.0).then_some(sum)
        })?;
    let est = (kbps * 1000.0 / 8.0 * dur).round();
    (est.is_finite() && est > 0.0).then_some(est as u64)
}

pub fn build_audio_size_estimates(
    duration_secs: Option<f64>,
    best_source_audio_bytes: Option<u64>,
) -> HashMap<String, u64> {
    let mut map = HashMap::new();
    if let Some(dur) = duration_secs.filter(|&d| d.is_finite() && d > 0.0) {
        for (label, kbps) in [
            ("320 kbps", 320.0),
            ("256 kbps", 256.0),
            ("192 kbps", 192.0),
            ("128 kbps", 128.0),
            ("FLAC", 950.0),
            ("WAV", 1411.2),
        ] {
            let bytes = (kbps * 1000.0 / 8.0 * dur).round() as u64;
            if bytes > 0 {
                map.insert(label.to_string(), bytes);
            }
        }
    }
    if let Some(src) = best_source_audio_bytes.filter(|&n| n > 0) {
        map.insert("default".to_string(), src);
    } else if let Some(&fallback) = map.get("192 kbps") {
        map.insert("default".to_string(), fallback);
    }
    map
}

fn extract_estimated_sizes(
    json: &Value,
    duration_secs: Option<f64>,
    max_quality: Option<&str>,
    max_fps: Option<&str>,
) -> (HashMap<String, u64>, HashMap<String, u64>) {
    let mut best_audio_bytes: Option<u64> = None;
    let mut best_audio_abr: f64 = 0.0;

    if let Some(formats) = json.get("formats").and_then(|v| v.as_array()) {
        for f in formats {
            let vcodec = f.get("vcodec").and_then(|v| v.as_str()).unwrap_or("none");
            let acodec = f.get("acodec").and_then(|v| v.as_str()).unwrap_or("none");
            if !vcodec.eq_ignore_ascii_case("none") || acodec.eq_ignore_ascii_case("none") {
                continue;
            }
            if let Some(bytes) = estimate_format_bytes(f, duration_secs) {
                let abr = f
                    .get("abr")
                    .or_else(|| f.get("tbr"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                if abr >= best_audio_abr || best_audio_bytes.is_none() {
                    best_audio_abr = abr;
                    best_audio_bytes = Some(bytes);
                }
            }
        }
    }

    // Track (codec_pref_score, bytes) per quality|fps and per quality so MP4/standard streams match yt-dlp
    let mut by_qf: HashMap<String, (u8, u64)> = HashMap::new();
    let mut by_q: HashMap<String, (u32, u8, u64)> = HashMap::new();

    if let Some(formats) = json.get("formats").and_then(|v| v.as_array()) {
        for f in formats {
            let vcodec = f.get("vcodec").and_then(|v| v.as_str()).unwrap_or("none");
            let acodec = f.get("acodec").and_then(|v| v.as_str()).unwrap_or("none");
            let ext = f.get("ext").and_then(|v| v.as_str()).unwrap_or("");
            if vcodec.eq_ignore_ascii_case("none") || ext.eq_ignore_ascii_case("mhtml") {
                continue;
            }
            let w = f.get("width").and_then(|v| v.as_u64()).unwrap_or(0);
            let h = f.get("height").and_then(|v| v.as_u64()).unwrap_or(0);
            let eff_h = effective_quality_height(w, h);
            if eff_h < 140 {
                continue;
            }
            let Some(v_bytes) = estimate_format_bytes(f, duration_secs) else {
                continue;
            };
            let total_bytes = if acodec.eq_ignore_ascii_case("none") {
                v_bytes.saturating_add(best_audio_bytes.unwrap_or(0))
            } else {
                v_bytes
            };

            let q_label = height_to_quality_label(eff_h).to_string();
            let pref: u8 = if ext.eq_ignore_ascii_case("mp4") { 2 } else { 1 };

            let fps_val = f
                .get("fps")
                .and_then(|v| v.as_f64())
                .filter(|&r| (10.0..=240.0).contains(&r));

            if let Some(fps) = fps_val {
                let f_label = normalize_fps_label(fps);
                let key = format!("{q_label}|{f_label}");
                let replace_qf = match by_qf.get(&key) {
                    None => true,
                    Some(&(old_pref, old_bytes)) => {
                        pref > old_pref || (pref == old_pref && total_bytes > old_bytes)
                    }
                };
                if replace_qf {
                    by_qf.insert(key, (pref, total_bytes));
                }

                let f_rank = fps_rank(&f_label);
                let replace_q = match by_q.get(&q_label) {
                    None => true,
                    Some(&(old_f, old_pref, old_bytes)) => {
                        f_rank > old_f
                            || (f_rank == old_f && pref > old_pref)
                            || (f_rank == old_f && pref == old_pref && total_bytes > old_bytes)
                    }
                };
                if replace_q {
                    by_q.insert(q_label, (f_rank, pref, total_bytes));
                }
            } else {
                let replace_q = match by_q.get(&q_label) {
                    None => true,
                    Some(&(old_f, old_pref, old_bytes)) => {
                        old_f == 0 && (pref > old_pref || (pref == old_pref && total_bytes > old_bytes))
                    }
                };
                if replace_q {
                    by_q.insert(q_label, (0, pref, total_bytes));
                }
            }
        }
    }

    let mut video_sizes: HashMap<String, u64> = HashMap::new();
    for (k, (_, bytes)) in by_qf {
        video_sizes.insert(k, bytes);
    }
    for (q, (_, _, bytes)) in by_q {
        video_sizes.insert(q, bytes);
    }

    if let Some(mq) = max_quality {
        let max_bytes = max_fps
            .and_then(|mf| video_sizes.get(&format!("{mq}|{mf}")).copied())
            .or_else(|| video_sizes.get(mq).copied());
        if let Some(bytes) = max_bytes {
            video_sizes.insert("Max".to_string(), bytes);
        }
    }

    if video_sizes.is_empty() {
        if let Some(top_bytes) = estimate_format_bytes(json, duration_secs) {
            video_sizes.insert("Max".to_string(), top_bytes);
            if let Some(mq) = max_quality {
                video_sizes.insert(mq.to_string(), top_bytes);
            }
        }
    }

    let audio_sizes = build_audio_size_estimates(duration_secs, best_audio_bytes);
    (video_sizes, audio_sizes)
}

fn resolve_probed_estimated_size(
    video_sizes: &HashMap<String, u64>,
    audio_sizes: &HashMap<String, u64>,
    mode: &str,
    quality: &str,
    fps: &str,
    format: &str,
) -> Option<u64> {
    if mode == "audio" {
        let fmt_upper = format.trim().to_uppercase();
        if matches!(fmt_upper.as_str(), "WAV" | "FLAC") {
            if let Some(&sz) = audio_sizes.get(&fmt_upper) {
                return Some(sz);
            }
        }
        return audio_sizes
            .get(quality)
            .or_else(|| audio_sizes.get("default"))
            .copied();
    }

    if quality.eq_ignore_ascii_case("max") {
        return video_sizes.get("Max").copied();
    }

    if !fps.is_empty() && !fps.eq_ignore_ascii_case("max") {
        if let Some(&sz) = video_sizes.get(&format!("{quality}|{fps}")) {
            return Some(sz);
        }
    }
    video_sizes
        .get(quality)
        .or_else(|| video_sizes.get("Max"))
        .copied()
}

fn build_video_format_selector(quality: &str, fps: &str, ext: &str) -> String {
    let q_upper = quality.trim().to_uppercase();
    let max_h: Option<u32> = match q_upper.as_str() {
        "MAX" | "AUTO" | "" => None,
        "8K" | "4320P" => Some(4320),
        "4K" | "2160P" => Some(2160),
        "2K" | "1440P" => Some(1440),
        "HD" | "1080P" | "FHD" => Some(1080),
        "720P" => Some(720),
        "480P" => Some(480),
        "360P" => Some(360),
        "240P" => Some(240),
        _ => None,
    };

    let f_upper = fps.trim().to_uppercase();
    let max_fps: Option<u32> = if f_upper == "MAX" || f_upper == "AUTO" || f_upper.is_empty() {
        None
    } else {
        let parsed = fps_rank(&f_upper);
        (parsed > 0).then_some(parsed)
    };

    let h_filter = max_h.map(|h| format!("[height<={h}]")).unwrap_or_default();
    let f_filter = max_fps.map(|f| format!("[fps<={f}]")).unwrap_or_default();

    if ext == "mp4" {
        format!(
            "bv*{h_filter}{f_filter}[ext=mp4]+ba[ext=m4a]/bv*{h_filter}{f_filter}+ba/bv*{h_filter}+ba/b{h_filter}/bv*+ba/b"
        )
    } else {
        format!("bv*{h_filter}{f_filter}+ba/bv*{h_filter}+ba/b{h_filter}/bv*+ba/b")
    }
}

pub fn clean_input_url(raw: &str) -> String {
    raw.trim()
        .trim_matches('"')
        .trim_matches('\'')
        .replace(r"\/", "/")
        .trim()
        .to_string()
}

fn is_hls_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    lower.contains(".m3u8")
        || lower.contains("/hls/")
        || lower.contains("/hls?")
        || lower.contains("format=m3u8")
        || crate::hls::unwrap_hls_proxy_url(url).is_some()
}

fn extract_domain(url: &str) -> Option<String> {
    let without_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let host = without_scheme.split('/').next()?.split(':').next()?;
    let clean = host.strip_prefix("www.").unwrap_or(host);
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_string())
    }
}

fn derive_fallback_title(url: &str) -> String {
    let cleaned = url.split('?').next().unwrap_or(url);
    if let Some(seg) = cleaned.rsplit('/').find(|s| !s.is_empty()) {
        let stem = seg
            .strip_suffix(".m3u8")
            .or_else(|| seg.strip_suffix(".mp4"))
            .or_else(|| seg.strip_suffix(".mp3"))
            .unwrap_or(seg);
        if stem.len() > 2 && stem != "index" && stem != "master" && stem != "playlist" {
            return stem.replace(['_', '-'], " ");
        }
    }
    extract_domain(url).unwrap_or_else(|| "Flux média".to_string())
}

fn sanitize_filename(name: &str) -> String {
    let sanitized: String = name
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = sanitized.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        "kino_media".to_string()
    } else {
        trimmed.chars().take(140).collect()
    }
}

fn parse_percent(raw: &str) -> Option<f64> {
    let cleaned = raw.trim().trim_end_matches('%').trim();
    if cleaned.eq_ignore_ascii_case("na") || cleaned.eq_ignore_ascii_case("n/a") {
        return None;
    }
    cleaned.parse::<f64>().ok()
}

fn clean_metric(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty()
        || s.eq_ignore_ascii_case("na")
        || s.eq_ignore_ascii_case("n/a")
        || s.eq_ignore_ascii_case("unknown")
    {
        None
    } else {
        Some(s.to_string())
    }
}

async fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        let _ = hidden_tokio_command("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
    #[cfg(not(windows))]
    {
        let _ = hidden_tokio_command("kill")
            .args(["-9", &pid.to_string()])
            .status()
            .await;
    }
}

fn kill_process_tree_blocking(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
    }
}

/// Determines whether an upcoming playlist item should be pre-probed 1 step ahead in the
/// background while the current item downloads (enabled for YouTube playlists / Mixes and
/// other unprobed yt-dlp streams; skipped for Coflix/Sharecloudy/HLS which resolve fresh
/// signed CDN tokens strictly just-in-time).
fn should_prefetch_playlist_item(url: &str, has_probed: bool, is_coflix: bool) -> bool {
    !has_probed
        && !is_coflix
        && !crate::sharecloudy::is_sharecloudy_iframe_url(url)
        && !is_hls_url(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_escaped_hls_urls() {
        let raw = r#"  "https:\/\/hv-h.phncdn.com\/hls\/videos\/201606\/02\/test.m3u8"  "#;
        assert_eq!(
            clean_input_url(raw),
            "https://hv-h.phncdn.com/hls/videos/201606/02/test.m3u8"
        );
    }

    #[test]
    fn detects_hls_urls() {
        assert!(is_hls_url("https://cdn.example.com/live/master.m3u8?token=abc"));
        assert!(is_hls_url("https://example.com/hls/video/index.mp4"));
        assert!(!is_hls_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
    }

    #[test]
    fn builds_video_format_selectors() {
        let mp4_2k_60 = build_video_format_selector("2K", "60 IPS", "mp4");
        assert!(mp4_2k_60.contains("[height<=1440][fps<=60][ext=mp4]"));

        let mkv_4k = build_video_format_selector("4K", "Auto", "mkv");
        assert!(mkv_4k.contains("[height<=2160]"));
        assert!(!mkv_4k.contains("[ext=mp4]"));
    }

    #[test]
    fn sanitizes_windows_filenames() {
        assert_eq!(
            sanitize_filename(r#"Video: Best <Test> | 4K? "HD"..."#),
            "Video_ Best _Test_ _ 4K_ _HD_"
        );
    }

    #[test]
    fn parses_percent_and_metrics() {
        assert_eq!(parse_percent(" 73.4% "), Some(73.4));
        assert_eq!(parse_percent("NA"), None);
        assert_eq!(clean_metric(" 18.4MiB/s "), Some("18.4MiB/s".to_string()));
        assert_eq!(clean_metric("N/A"), None);
    }

    #[test]
    fn detects_http_403_errors() {
        assert!(is_http_403_error("unable to download video data: HTTP Error 403: Forbidden"));
        assert!(is_http_403_error("HTTP Error 403"));
        assert!(!is_http_403_error("Video unavailable"));
    }

    #[test]
    fn maps_multi_stream_and_bracket_progress() {
        assert_eq!(extract_bracket_download_percent("[download]  42.5% of 10.00MiB at 5.00MiB/s"), Some(42.5));
        assert!((compute_overall_progress("video", 0, 50.0) - 44.0).abs() < 0.01);
        assert!((compute_overall_progress("video", 1, 50.0) - 93.0).abs() < 0.01);
        assert!((compute_overall_progress("audio", 0, 100.0) - 95.0).abs() < 0.01);

        // Regression test: HLS fragment 0 reports bogus "100.0%" with 1024/1024 estimate
        let hls_frag0 = [
            "downloading",
            "100.0%",
            "Unknown B/s",
            "Unknown",
            "1024",
            "NA",
            "1024",
            "0",
            "123",
            "video.f628.mp4",
        ];
        assert_eq!(compute_stream_percent(&hls_frag0, "downloading"), Some(0.0));

        // Fragment 61 of 123 should be ~49.6%
        let hls_frag61 = [
            "downloading",
            "52.0%",
            "12MiB/s",
            "00:10",
            "15000000",
            "NA",
            "28000000",
            "61",
            "123",
            "video.f628.mp4",
        ];
        let p61 = compute_stream_percent(&hls_frag61, "downloading").unwrap();
        assert!((p61 - (61.0 / 123.0 * 100.0)).abs() < 0.01);

        // Exact HTTP download uses exact byte ratio
        let http_mid = [
            "downloading",
            "25.0%",
            "20MiB/s",
            "00:05",
            "50000000",
            "200000000",
            "NA",
            "NA",
            "NA",
            "video.f400.mp4",
        ];
        assert_eq!(compute_stream_percent(&http_mid, "downloading"), Some(25.0));
    }

    #[test]
    fn extracts_real_available_qualities_and_fps() {
        let json: Value = serde_json::json!({
            "formats": [
                { "vcodec": "none", "acodec": "mp4a", "ext": "m4a" },
                { "vcodec": "avc1", "width": 1280, "height": 720, "fps": 30.0, "ext": "mp4" },
                { "vcodec": "avc1", "width": 854, "height": 480, "fps": 29.97, "ext": "mp4" },
                { "vcodec": "avc1", "width": 640, "height": 360, "fps": 24.0, "ext": "mp4" }
            ]
        });
        let (qualities, fps, by_q) = extract_available_video_options(&json);
        assert_eq!(qualities, vec!["720p", "480p", "360p"]);
        assert_eq!(fps, vec!["30 IPS", "24 IPS"]);
        assert_eq!(by_q.get("720p").unwrap(), &vec!["30 IPS".to_string()]);
    }

    #[test]
    fn cleanup_wipes_partial_fragments_and_empty_parent() {
        let root = std::env::temp_dir().join(format!("downplus_test_clean_{}", Uuid::new_v4()));
        let out_dir = root.join("Downloads");
        let existing_video = out_dir.join("ExistingMovie.mp4");
        let staging_dir = out_dir.join(CROSS_DRIVE_TMP_FOLDER).join("dl-123");
        fs::create_dir_all(&staging_dir).unwrap();
        fs::write(&existing_video, b"keep me").unwrap();

        for i in 1..=25 {
            fs::write(staging_dir.join(format!("Movie.mp4.part-Frag{i}")), b"chunk").unwrap();
        }
        fs::write(staging_dir.join("Movie.mp4.part"), b"partial").unwrap();
        fs::write(staging_dir.join("Movie.mp4.ytdl"), b"{}").unwrap();
        fs::write(staging_dir.join("Movie.temp.mp4"), b"mux").unwrap();

        cleanup_staging_dir_blocking(&staging_dir);

        assert!(!staging_dir.exists());
        assert!(!out_dir.join(CROSS_DRIVE_TMP_FOLDER).exists());
        assert!(existing_video.is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn find_completed_file_ignores_partial_artifacts() {
        let dir = std::env::temp_dir().join(format!("downplus_test_find_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("clip.mp4.part"), b"1234567890").unwrap();
        fs::write(dir.join("clip.mp4.part-Frag1"), b"1234567890").unwrap();
        fs::write(dir.join("clip.mp4.ytdl"), b"{}").unwrap();
        fs::write(dir.join("clip.temp.mp4"), b"1234567890").unwrap();

        assert!(find_completed_file_in_staging(&dir, None).is_none());

        let final_file = dir.join("clip.mp4");
        fs::write(&final_file, b"real video").unwrap();
        assert_eq!(find_completed_file_in_staging(&dir, None), Some(final_file));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn move_final_file_handles_collisions_without_overwriting() {
        let root = std::env::temp_dir().join(format!("downplus_test_move_{}", Uuid::new_v4()));
        let staging = root.join("staging");
        let output = root.join("output");
        fs::create_dir_all(&staging).unwrap();
        fs::create_dir_all(&output).unwrap();

        fs::write(output.join("video.mp4"), b"old content").unwrap();
        let staged = staging.join("video.mp4");
        fs::write(&staged, b"new content").unwrap();

        let moved = move_final_file_to_output(&staged, &output).unwrap();
        assert_eq!(moved, output.join("video (1).mp4"));
        assert!(!staged.exists());
        assert_eq!(fs::read(output.join("video.mp4")).unwrap(), b"old content");
        assert_eq!(fs::read(&moved).unwrap(), b"new content");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn orphan_cleanup_removes_abandoned_cross_drive_tmp() {
        let root = std::env::temp_dir().join(format!("downplus_test_orphan_{}", Uuid::new_v4()));
        let out_dir = root.join("Videos");
        let orphan_dir = out_dir.join(CROSS_DRIVE_TMP_FOLDER).join("crashed-dl");
        fs::create_dir_all(&orphan_dir).unwrap();
        fs::write(orphan_dir.join("stream.mp4.part-Frag9"), b"orphan").unwrap();
        fs::write(out_dir.join("Finished.mp4"), b"done").unwrap();

        cleanup_orphaned_staging_dirs(&out_dir.to_string_lossy(), &[]);

        assert!(!out_dir.join(CROSS_DRIVE_TMP_FOLDER).exists());
        assert!(out_dir.join("Finished.mp4").is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_oembed_and_opengraph_partial_metadata() {
        let yt_json = serde_json::json!({
            "title": "Big Buck Bunny 4K",
            "author_name": "Blender Foundation",
            "thumbnail_url": "https://i.ytimg.com/vi/abc/hqdefault.jpg",
            "thumbnail_width": 480,
            "thumbnail_height": 360,
            "provider_name": "YouTube"
        });
        let partial = parse_oembed_partial("https://youtu.be/abc", &yt_json, "YouTube")
            .expect("oEmbed partial");
        assert_eq!(partial.title.as_deref(), Some("Big Buck Bunny 4K"));
        assert_eq!(partial.uploader.as_deref(), Some("Blender Foundation"));
        assert_eq!(
            partial.thumbnail.as_deref(),
            Some("https://i.ytimg.com/vi/abc/hqdefault.jpg")
        );
        assert!(partial.aspect_ratio.unwrap() > 1.3);

        let html = r#"<html><head>
            <meta property="og:title" content="Synthwave &amp; Chill" />
            <meta property="og:image" content="https://cdn.example.com/poster.jpg" />
            <meta property="video:duration" content="245" />
            <meta name="author" content="NightDrive" />
        </head><body></body></html>"#;
        let og = parse_og_html_partial("https://example.com/v/1", html).expect("OG partial");
        assert_eq!(og.title.as_deref(), Some("Synthwave & Chill"));
        assert_eq!(og.thumbnail.as_deref(), Some("https://cdn.example.com/poster.jpg"));
        assert_eq!(og.uploader.as_deref(), Some("NightDrive"));
        assert_eq!(og.duration_secs, Some(245.0));
    }

    #[test]
    fn ignores_pre_download_thumbnail_convertor_postprocessor() {
        assert!(!is_final_media_postprocessor("ThumbnailsConvertor"));
        assert!(!is_final_media_postprocessor(""));
        assert!(is_final_media_postprocessor("Merger"));
        assert!(is_final_media_postprocessor("FFmpegMerger"));
        assert!(is_final_media_postprocessor("FFmpegExtractAudio"));
        assert!(is_final_media_postprocessor("FFmpegVideoRemuxer"));
        assert!(is_final_media_postprocessor("EmbedThumbnail"));
    }

    #[test]
    fn extracts_estimated_video_and_audio_sizes() {
        let sample = serde_json::json!({
            "duration": 600.0,
            "formats": [
                { "vcodec": "none", "acodec": "mp4a", "ext": "m4a", "abr": 128.0, "filesize": 9_600_000 },
                { "vcodec": "avc1", "acodec": "none", "ext": "mp4", "width": 1920, "height": 1080, "fps": 60.0, "filesize": 120_000_000 },
                { "vcodec": "avc1", "acodec": "none", "ext": "mp4", "width": 1280, "height": 720, "fps": 30.0, "filesize": 50_000_000 }
            ]
        });
        let (v_sizes, a_sizes) =
            extract_estimated_sizes(&sample, Some(600.0), Some("HD"), Some("60 IPS"));
        assert_eq!(v_sizes.get("HD|60 IPS").copied(), Some(129_600_000));
        assert_eq!(v_sizes.get("720p|30 IPS").copied(), Some(59_600_000));
        assert_eq!(v_sizes.get("Max").copied(), Some(129_600_000));
        assert_eq!(a_sizes.get("320 kbps").copied(), Some(24_000_000));
        assert_eq!(a_sizes.get("default").copied(), Some(9_600_000));
    }

    #[test]
    fn classifies_cinemascope_and_standard_dimensions_into_native_tiers() {
        assert_eq!(height_to_quality_label(effective_quality_height(1916, 956)), "HD");
        assert_eq!(height_to_quality_label(effective_quality_height(1920, 800)), "HD");
        assert_eq!(height_to_quality_label(effective_quality_height(3840, 1600)), "4K");
        assert_eq!(height_to_quality_label(effective_quality_height(1280, 534)), "720p");
    }

    #[test]
    fn parses_master_and_media_m3u8_playlists_for_size_estimation() {
        let master = "#EXTM3U\n\
            #EXT-X-STREAM-INF:BANDWIDTH=1200000,RESOLUTION=854x480\n\
            480p/index.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=3400000,AVERAGE-BANDWIDTH=2800000,RESOLUTION=1920x1080\n\
            1080p/index.m3u8\n";
        let (var_url, avg_bw, peak_bw) =
            parse_master_m3u8_best_variant(master, "https://cdn.sharecloudy.com/v/abc/master.m3u8")
                .expect("best variant");
        assert_eq!(var_url, "https://cdn.sharecloudy.com/v/abc/1080p/index.m3u8");
        assert_eq!(avg_bw, Some(2_800_000));
        assert_eq!(peak_bw, Some(3_400_000));

        let media = "#EXTM3U\n#EXTINF:6.000,\nseg0.ts\n#EXTINF:5.500,\n/abs/seg1.ts\n";
        let (dur, segs) =
            parse_media_m3u8_segments(media, "https://cdn.sharecloudy.com/v/abc/1080p/index.m3u8");
        assert!((dur - 11.5).abs() < 0.01);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].1, "https://cdn.sharecloudy.com/v/abc/1080p/seg0.ts");
        assert_eq!(segs[1].1, "https://cdn.sharecloudy.com/abs/seg1.ts");
    }

    #[test]
    fn move_final_file_distinguishes_missing_temp_file_from_output_dir() {
        let root = std::env::temp_dir().join(format!("downplus-move-missing-{}", Uuid::new_v4()));
        let output = root.join("output");
        fs::create_dir_all(&output).unwrap();
        let missing_src = root.join("staging").join("deleted.mp4");

        let err = move_final_file_to_output(&missing_src, &output).unwrap_err();
        assert!(
            err.contains("temporaire"),
            "Expected missing temp file error, got: {err}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_youtube_playlist_and_mix_urls() {
        let pl = detect_youtube_playlist_target(
            "https://www.youtube.com/playlist?list=PLMC9KNkIncKtPzgY-5rmhvj7fax8fdxoj",
        )
        .expect("explicit playlist");
        assert_eq!(pl.playlist_id, "PLMC9KNkIncKtPzgY-5rmhvj7fax8fdxoj");
        assert!(pl.is_explicit_playlist);
        assert!(!pl.is_mix);
        assert_eq!(pl.initial_video_id, None);

        let watch_pl = detect_youtube_playlist_target(
            "https://www.youtube.com/watch?v=kPa7bsKwL-c&list=PLMC9KNkIncKtPzgY-5rmhvj7fax8fdxoj&index=2",
        )
        .expect("watch url with real playlist");
        assert_eq!(watch_pl.playlist_id, "PLMC9KNkIncKtPzgY-5rmhvj7fax8fdxoj");
        assert!(!watch_pl.is_explicit_playlist);
        assert!(!watch_pl.is_mix);
        assert_eq!(watch_pl.initial_video_id.as_deref(), Some("kPa7bsKwL-c"));

        let short_pl = detect_youtube_playlist_target(
            "https://youtu.be/kPa7bsKwL-c?list=OLAK5uy_k1234567890",
        )
        .expect("youtu.be with album playlist");
        assert_eq!(short_pl.playlist_id, "OLAK5uy_k1234567890");
        assert_eq!(short_pl.initial_video_id.as_deref(), Some("kPa7bsKwL-c"));

        let curated_mix = detect_youtube_playlist_target(
            "https://music.youtube.com/watch?v=abc12345678&list=RDCLAK5uy_n9Fbdw7e6ap",
        )
        .expect("curated mix");
        assert!(!curated_mix.is_mix);

        // YouTube Radio / Auto-Mixes (`RD...`) are also detected and keep their seed watch URL
        let radio_mix = detect_youtube_playlist_target(
            "https://www.youtube.com/watch?v=kPa7bsKwL-c&list=RDkPa7bsKwL-c&start_radio=1",
        )
        .expect("youtube radio mix");
        assert!(radio_mix.is_mix);
        assert_eq!(
            radio_mix.playlist_url,
            "https://www.youtube.com/watch?v=kPa7bsKwL-c&list=RDkPa7bsKwL-c"
        );
        assert_eq!(radio_mix.initial_video_id.as_deref(), Some("kPa7bsKwL-c"));

        assert!(detect_youtube_playlist_target(
            "https://www.youtube.com/watch?v=kPa7bsKwL-c"
        )
        .is_none());
    }

    #[test]
    fn parses_flat_playlist_json_and_skips_deleted_entries() {
        let sample = serde_json::json!({
            "title": "Chill Mix",
            "uploader": "DJ Test",
            "playlist_count": 4,
            "entries": [
                {
                    "id": "vid1",
                    "title": "Track One",
                    "duration": 180.0,
                    "channel": "Artist A",
                    "thumbnails": [
                        { "url": "https://i.ytimg.com/vi/vid1/hqdefault.jpg", "width": 480 }
                    ]
                },
                {
                    "id": "vid_del",
                    "title": "[Deleted video]"
                },
                {
                    "id": "vid_priv",
                    "title": "[Private video]",
                    "availability": "private"
                },
                {
                    "id": "vid2",
                    "title": "Track Two",
                    "duration": 240.0,
                    "uploader": "Artist B"
                }
            ]
        });

        let parsed = parse_youtube_flat_playlist_json(&sample);
        assert_eq!(parsed.title, "Chill Mix");
        assert_eq!(parsed.uploader.as_deref(), Some("DJ Test"));
        assert_eq!(parsed.total_count, 4);
        assert_eq!(parsed.items.len(), 2);
        assert_eq!(parsed.items[0].index, 1);
        assert_eq!(parsed.items[0].url, "https://www.youtube.com/watch?v=vid1");
        assert_eq!(parsed.items[1].index, 2);
        assert_eq!(
            parsed.items[1].thumbnail.as_deref(),
            Some("https://i.ytimg.com/vi/vid2/mqdefault.jpg")
        );
        assert!((parsed.total_duration_secs.unwrap() - 420.0).abs() < 0.01);
    }

    #[test]
    fn playlist_lookahead_only_prefetches_unprobed_non_ephemeral_items() {
        assert!(should_prefetch_playlist_item(
            "https://www.youtube.com/watch?v=kPa7bsKwL-c",
            false,
            false
        ));
        assert!(!should_prefetch_playlist_item(
            "https://www.youtube.com/watch?v=kPa7bsKwL-c",
            true,
            false
        ));
        assert!(!should_prefetch_playlist_item(
            "https://coflix.red/episode/bates-motel-1x1/",
            false,
            true
        ));
        assert!(!should_prefetch_playlist_item(
            "https://sharecloudy.com/iframe/abc123",
            false,
            false
        ));
        assert!(!should_prefetch_playlist_item(
            "https://cdn.example.com/video/master.m3u8",
            false,
            false
        ));
    }
}

