use crate::models::{AppSettings, ToolInfo, ToolsStatus, UpdateLogEvent};
use crate::storage::{app_config_dir, detect_cpu_threads, managed_bin_dir};
use futures_util::StreamExt;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{OnceLock, RwLock as StdRwLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, BufWriter};
use tokio::process::Command;

#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(6);
const APP_UA: &str = "DOWN+-Desktop/1.0 (+https://github.com/enzoenbrrr/down-plus)";
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

static SHARED_APP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static SHARED_BROWSER_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static BINARY_CACHE: OnceLock<StdRwLock<HashMap<String, Option<ResolvedBinary>>>> = OnceLock::new();

/// Global pooled HTTP client for GitHub API & binary downloads (reuses TLS root store & connections).
pub fn shared_http_client() -> &'static reqwest::Client {
    SHARED_APP_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(APP_UA)
            .connect_timeout(Duration::from_secs(12))
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .expect("failed to build shared HTTP client")
    })
}

/// Global pooled HTTP client with desktop browser UA for thumbnails & web pages.
pub fn shared_browser_client() -> &'static reqwest::Client {
    SHARED_BROWSER_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(BROWSER_UA)
            .connect_timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .expect("failed to build shared browser HTTP client")
    })
}

pub fn invalidate_binary_cache() {
    if let Some(cache) = BINARY_CACHE.get() {
        if let Ok(mut map) = cache.write() {
            map.clear();
        }
    }
}

pub fn hidden_tokio_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    // Never inherit stdin (prevents interactive FFmpeg/yt-dlp hangs) and always terminate
    // child processes immediately when a future/timeout is dropped.
    cmd.stdin(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[derive(Debug, Clone)]
pub struct ResolvedBinary {
    pub path: PathBuf,
    pub source: String,
}

pub fn resolve_binary(name: &str, custom_path: Option<&str>) -> Option<ResolvedBinary> {
    let trimmed_custom = custom_path.map(str::trim).filter(|s| !s.is_empty());
    let cache_key = match trimmed_custom {
        Some(c) => format!("{name}|{c}"),
        None => name.to_string(),
    };

    let cache = BINARY_CACHE.get_or_init(|| StdRwLock::new(HashMap::new()));
    if let Ok(guard) = cache.read() {
        if let Some(cached) = guard.get(&cache_key) {
            // Fast verification that cached path still exists on disk (1 stat instead of 40+)
            if match cached {
                Some(bin) => bin.path.is_file(),
                None => false,
            } {
                return cached.clone();
            }
        }
    }

    let resolved = resolve_binary_uncached(name, trimmed_custom);
    if let Ok(mut guard) = cache.write() {
        guard.insert(cache_key, resolved.clone());
    }
    resolved
}

fn resolve_binary_uncached(name: &str, custom_path: Option<&str>) -> Option<ResolvedBinary> {
    if let Some(custom) = custom_path {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Some(ResolvedBinary {
                path: p,
                source: "Personnalisé".to_string(),
            });
        }
    }

    let exe_name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };

    // 1. DOWN+ managed local binaries take top priority so updates always apply immediately
    let local_candidate = managed_bin_dir().join(&exe_name);
    if local_candidate.is_file() {
        return Some(ResolvedBinary {
            path: local_candidate,
            source: "DOWN+ Local".to_string(),
        });
    }

    // 2. Scan PATH
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(&exe_name);
            if candidate.is_file() {
                let source = classify_source(&candidate);
                return Some(ResolvedBinary {
                    path: candidate,
                    source,
                });
            }
        }
    }

    // 3. Common Windows installation locations
    let mut fallbacks: Vec<PathBuf> = Vec::with_capacity(8);
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        fallbacks.push(
            PathBuf::from(&local_app_data)
                .join("Microsoft")
                .join("WinGet")
                .join("Links")
                .join(&exe_name),
        );
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let profile_path = PathBuf::from(&profile);
        fallbacks.push(profile_path.join("scoop").join("shims").join(&exe_name));
        fallbacks.push(profile_path.join(".deno").join("bin").join(&exe_name));
        fallbacks.push(profile_path.join(".bun").join("bin").join(&exe_name));
    }
    fallbacks.push(PathBuf::from(r"C:\Program Files\yt-dlp").join(&exe_name));
    fallbacks.push(PathBuf::from(r"C:\Program Files\nodejs").join(&exe_name));
    fallbacks.push(PathBuf::from(r"C:\ffmpeg\bin").join(&exe_name));
    fallbacks.push(PathBuf::from(r"C:\ProgramData\chocolatey\bin").join(&exe_name));

    for candidate in fallbacks {
        if candidate.is_file() {
            let source = classify_source(&candidate);
            return Some(ResolvedBinary {
                path: candidate,
                source,
            });
        }
    }

    None
}

#[derive(Debug, Clone)]
pub struct ResolvedJsRuntime {
    pub runtime: String, // "deno" | "node" | "bun" | "quickjs"
    pub display_name: String,
    pub binary: ResolvedBinary,
}

pub fn resolve_js_runtime() -> Option<ResolvedJsRuntime> {
    let candidates = [
        ("deno", "deno", "Deno"),
        ("node", "node", "Node.js"),
        ("bun", "bun", "Bun"),
        ("qjs", "quickjs", "QuickJS"),
    ];
    for (bin_name, runtime_id, label) in candidates {
        if let Some(binary) = resolve_binary(bin_name, None) {
            return Some(ResolvedJsRuntime {
                runtime: runtime_id.to_string(),
                display_name: label.to_string(),
                binary,
            });
        }
    }
    None
}

pub async fn get_js_runtime_version(rt: &ResolvedJsRuntime) -> Option<String> {
    let arg = if rt.runtime == "quickjs" { "--help" } else { "--version" };
    let mut cmd = hidden_tokio_command(&rt.binary.path);
    cmd.arg(arg).stdout(Stdio::piped()).stderr(Stdio::null());
    let out = tokio::time::timeout(VERSION_PROBE_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let first = stdout.lines().next()?.trim();
    if rt.runtime == "deno" {
        first
            .strip_prefix("deno ")
            .and_then(|s| s.split_whitespace().next())
            .map(|s| s.to_string())
    } else {
        Some(first.trim_start_matches('v').to_string())
    }
}

pub async fn clear_ytdlp_cache(settings: &AppSettings) -> Result<String, String> {
    let ytdlp = resolve_binary("yt-dlp", settings.custom_ytdlp_path.as_deref())
        .ok_or_else(|| "yt-dlp est introuvable sur cet ordinateur.".to_string())?;
    let mut cmd = hidden_tokio_command(&ytdlp.path);
    cmd.arg("--rm-cache-dir")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = tokio::time::timeout(Duration::from_secs(15), cmd.output())
        .await
        .map_err(|_| "Délai dépassé lors de la purge du cache yt-dlp.".to_string())?
        .map_err(|e| format!("Impossible de vider le cache yt-dlp : {e}"))?;

    if out.status.success() {
        let msg = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok(if msg.is_empty() {
            "Cache yt-dlp vidé avec succès.".to_string()
        } else {
            msg
        })
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            "Échec de la suppression du cache yt-dlp.".to_string()
        } else {
            err
        })
    }
}

fn classify_source(path: &Path) -> String {
    let lower = path.to_string_lossy().to_lowercase();
    if lower.contains("winget") {
        "WinGet".to_string()
    } else if lower.contains("scoop") {
        "Scoop".to_string()
    } else if lower.contains("chocolatey") {
        "Chocolatey".to_string()
    } else if lower.contains("\\down+\\bin") || lower.contains("\\kino\\bin") {
        "DOWN+ Local".to_string()
    } else {
        "Système".to_string()
    }
}

pub async fn get_ytdlp_version(path: &Path) -> Option<String> {
    let mut cmd = hidden_tokio_command(path);
    cmd.arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let out = tokio::time::timeout(VERSION_PROBE_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

pub async fn get_ffmpeg_version(path: &Path) -> Option<String> {
    let mut cmd = hidden_tokio_command(path);
    cmd.arg("-version")
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let out = tokio::time::timeout(VERSION_PROBE_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let first_line = stdout.lines().next()?.trim();
    // Example: "ffmpeg version 8.0.1-full_build-www.gyan.dev Copyright ..."
    let after = first_line.strip_prefix("ffmpeg version ")?;
    let raw_token = after.split_whitespace().next()?;
    let clean = raw_token.split('-').next().unwrap_or(raw_token);
    Some(clean.trim_start_matches('n').to_string())
}

pub async fn get_tools_status(settings: &AppSettings) -> ToolsStatus {
    let ytdlp_res = resolve_binary("yt-dlp", settings.custom_ytdlp_path.as_deref());
    let ffmpeg_res = resolve_binary("ffmpeg", settings.custom_ffmpeg_path.as_deref());
    let ffprobe_res = resolve_binary("ffprobe", None).or_else(|| {
        ffmpeg_res.as_ref().and_then(|f| {
            let sibling = f
                .path
                .parent()?
                .join(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" });
            if sibling.is_file() {
                Some(ResolvedBinary {
                    path: sibling,
                    source: f.source.clone(),
                })
            } else {
                None
            }
        })
    });

    let js_res = resolve_js_runtime();

    let (ytdlp_ver, ffmpeg_ver, js_ver) = tokio::join!(
        async {
            match &ytdlp_res {
                Some(r) => get_ytdlp_version(&r.path).await,
                None => None,
            }
        },
        async {
            match &ffmpeg_res {
                Some(r) => get_ffmpeg_version(&r.path).await,
                None => None,
            }
        },
        async {
            match &js_res {
                Some(r) => get_js_runtime_version(r).await,
                None => None,
            }
        }
    );

    let js_runtime = match js_res {
        Some(r) => ToolInfo {
            name: r.display_name,
            installed: true,
            version: js_ver,
            path: Some(r.binary.path.to_string_lossy().to_string()),
            source: r.binary.source,
            latest_version: None,
            update_available: false,
        },
        None => ToolInfo {
            name: "Deno / Node.js".to_string(),
            installed: false,
            version: None,
            path: None,
            source: "Introuvable".to_string(),
            latest_version: None,
            update_available: false,
        },
    };

    ToolsStatus {
        ytdlp: ToolInfo {
            name: "yt-dlp".to_string(),
            installed: ytdlp_res.is_some(),
            version: ytdlp_ver,
            path: ytdlp_res.as_ref().map(|r| r.path.to_string_lossy().to_string()),
            source: ytdlp_res
                .map(|r| r.source)
                .unwrap_or_else(|| "Introuvable".to_string()),
            latest_version: None,
            update_available: false,
        },
        ffmpeg: ToolInfo {
            name: "FFmpeg".to_string(),
            installed: ffmpeg_res.is_some(),
            version: ffmpeg_ver,
            path: ffmpeg_res.as_ref().map(|r| r.path.to_string_lossy().to_string()),
            source: ffmpeg_res
                .map(|r| r.source)
                .unwrap_or_else(|| "Introuvable".to_string()),
            latest_version: None,
            update_available: false,
        },
        js_runtime,
        ffprobe_path: ffprobe_res.map(|r| r.path.to_string_lossy().to_string()),
        cpu_threads: detect_cpu_threads(),
        config_dir: app_config_dir().to_string_lossy().to_string(),
        managed_bin_dir: managed_bin_dir().to_string_lossy().to_string(),
    }
}

fn parse_numeric_parts(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches(['v', 'V', 'n', 'N'])
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u64>().ok())
        .collect()
}

pub fn is_newer_version(current: Option<&str>, latest: Option<&str>) -> bool {
    let (Some(cur), Some(lat)) = (current, latest) else {
        return latest.is_some() && current.is_none();
    };
    let c_parts = parse_numeric_parts(cur);
    let l_parts = parse_numeric_parts(lat);
    if c_parts.is_empty() || l_parts.is_empty() {
        return cur.trim() != lat.trim();
    }
    let max_len = c_parts.len().max(l_parts.len());
    for i in 0..max_len {
        let cv = *c_parts.get(i).unwrap_or(&0);
        let lv = *l_parts.get(i).unwrap_or(&0);
        if lv > cv {
            return true;
        }
        if lv < cv {
            return false;
        }
    }
    false
}

async fn fetch_github_latest_tag(repo: &str) -> Option<String> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let resp = shared_http_client()
        .get(&url)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: Value = resp.json().await.ok()?;
    json.get("tag_name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().trim_start_matches('v').to_string())
}

pub async fn check_tools_updates(settings: &AppSettings) -> Result<ToolsStatus, String> {
    let (mut status, ytdlp_latest, ffmpeg_latest, deno_latest) = tokio::join!(
        get_tools_status(settings),
        fetch_github_latest_tag("yt-dlp/yt-dlp"),
        fetch_github_latest_tag("GyanD/codexffmpeg"),
        fetch_github_latest_tag("denoland/deno")
    );

    status.ytdlp.latest_version = ytdlp_latest.clone();
    status.ytdlp.update_available =
        is_newer_version(status.ytdlp.version.as_deref(), ytdlp_latest.as_deref());

    status.ffmpeg.latest_version = ffmpeg_latest.clone();
    status.ffmpeg.update_available =
        is_newer_version(status.ffmpeg.version.as_deref(), ffmpeg_latest.as_deref());

    if !status.js_runtime.installed || status.js_runtime.name.eq_ignore_ascii_case("Deno") {
        status.js_runtime.latest_version = deno_latest.clone();
        status.js_runtime.update_available =
            is_newer_version(status.js_runtime.version.as_deref(), deno_latest.as_deref());
    } else {
        // Non-Deno system runtime (Node.js / Bun / QuickJS) is managed externally
        status.js_runtime.latest_version = status.js_runtime.version.clone();
        status.js_runtime.update_available = false;
    }

    Ok(status)
}

fn emit_log(
    app: &AppHandle,
    tool: &str,
    line: impl Into<String>,
    done: bool,
    success: Option<bool>,
) {
    let _ = app.emit(
        "tool-update-log",
        UpdateLogEvent {
            tool: tool.to_string(),
            line: line.into(),
            done,
            success,
        },
    );
}

async fn run_and_stream(app: &AppHandle, tool: &str, mut cmd: Command) -> Result<bool, String> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Impossible de lancer la commande : {e}"))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let app_out = app.clone();
    let tool_out = tool.to_string();
    let out_handle = tokio::spawn(async move {
        if let Some(out) = stdout {
            let mut reader = BufReader::new(out).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    emit_log(&app_out, &tool_out, trimmed.to_string(), false, None);
                }
            }
        }
    });

    let app_err = app.clone();
    let tool_err = tool.to_string();
    let err_handle = tokio::spawn(async move {
        if let Some(err) = stderr {
            let mut reader = BufReader::new(err).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    emit_log(&app_err, &tool_err, trimmed.to_string(), false, None);
                }
            }
        }
    });

    let status = child
        .wait()
        .await
        .map_err(|e| format!("Erreur d'attente du processus : {e}"))?;
    let _ = tokio::join!(out_handle, err_handle);
    Ok(status.success())
}

fn is_path_writable(path: &Path) -> bool {
    if let Some(parent) = path.parent() {
        let probe = parent.join(".downplus_write_test");
        if fs::write(&probe, b"ok").is_ok() {
            let _ = fs::remove_file(&probe);
            return true;
        }
    }
    false
}

/// Replaces an existing executable cleanly on Windows, tolerating transient antivirus locks.
fn replace_binary_with_retries(tmp: &Path, dest: &Path) -> Result<(), String> {
    let mut last_err = None;
    for _ in 0..8 {
        let _ = fs::remove_file(dest);
        match fs::rename(tmp, dest) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(Duration::from_millis(120));
            }
        }
    }
    let _ = fs::remove_file(tmp);
    Err(format!(
        "Impossible de finaliser {} : {}",
        dest.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("le binaire"),
        last_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| "accès refusé".to_string())
    ))
}

/// Async buffered downloader with progress log buckets and guaranteed temp-file cleanup on failure.
async fn download_to_path_with_progress(
    app: &AppHandle,
    tool: &str,
    url: &str,
    dest_path: &Path,
    timeout: Duration,
    step_percent: u64,
) -> Result<(), String> {
    let resp = shared_http_client()
        .get(url)
        .timeout(timeout)
        .send()
        .await
        .map_err(|e| format!("Échec du téléchargement {tool} : {e}"))?;

    if !resp.status().is_success() {
        let msg = format!("Erreur serveur ({}) lors du téléchargement de {tool}", resp.status());
        emit_log(app, tool, &msg, true, Some(false));
        return Err(msg);
    }

    let total = resp.content_length().unwrap_or(0);
    let raw_file = tokio::fs::File::create(dest_path)
        .await
        .map_err(|e| format!("Impossible de créer le fichier temporaire : {e}"))?;
    let mut writer = BufWriter::with_capacity(256 * 1024, raw_file);

    let mut downloaded: u64 = 0;
    let mut last_bucket: u64 = 0;
    let mut stream = resp.bytes_stream();

    while let Some(chunk) = stream.next().await {
        let bytes = match chunk {
            Ok(b) => b,
            Err(e) => {
                drop(writer);
                let _ = tokio::fs::remove_file(dest_path).await;
                return Err(format!("Erreur flux réseau : {e}"));
            }
        };
        if let Err(e) = writer.write_all(&bytes).await {
            drop(writer);
            let _ = tokio::fs::remove_file(dest_path).await;
            return Err(format!("Erreur écriture disque : {e}"));
        }
        downloaded += bytes.len() as u64;
        if total > 0 && step_percent > 0 {
            let pct = (downloaded * 100) / total;
            let bucket = pct / step_percent;
            if bucket > last_bucket {
                last_bucket = bucket;
                emit_log(
                    app,
                    tool,
                    format!(
                        "Téléchargement : {}% ({:.1} Mo / {:.1} Mo)",
                        pct,
                        downloaded as f64 / 1_048_576.0,
                        total as f64 / 1_048_576.0
                    ),
                    false,
                    None,
                );
            }
        }
    }

    if let Err(e) = writer.flush().await {
        drop(writer);
        let _ = tokio::fs::remove_file(dest_path).await;
        return Err(format!("Erreur finalisation disque : {e}"));
    }
    drop(writer);
    Ok(())
}

pub async fn update_ytdlp(app: &AppHandle, settings: &AppSettings) -> Result<ToolsStatus, String> {
    emit_log(app, "yt-dlp", "Démarrage de la mise à jour de yt-dlp...", false, None);

    let resolved = resolve_binary("yt-dlp", settings.custom_ytdlp_path.as_deref());
    let mut updated_in_place = false;

    if let Some(bin) = &resolved {
        if is_path_writable(&bin.path) {
            emit_log(
                app,
                "yt-dlp",
                format!("Mise à jour directe via {} -U", bin.path.display()),
                false,
                None,
            );
            let mut cmd = hidden_tokio_command(&bin.path);
            cmd.arg("-U");
            if let Ok(true) = run_and_stream(app, "yt-dlp", cmd).await {
                updated_in_place = true;
            }
        } else if bin.source == "WinGet" {
            emit_log(app, "yt-dlp", "Mise à jour système via WinGet...", false, None);
            let mut cmd = hidden_tokio_command("winget");
            cmd.args([
                "upgrade",
                "--id",
                "yt-dlp.yt-dlp",
                "--accept-source-agreements",
                "--accept-package-agreements",
            ]);
            if let Ok(true) = run_and_stream(app, "yt-dlp", cmd).await {
                updated_in_place = true;
            }
        } else {
            emit_log(
                app,
                "yt-dlp",
                format!(
                    "Le binaire système ({}) est protégé en écriture. Installation de la dernière version dans le dossier local DOWN+...",
                    bin.path.display()
                ),
                false,
                None,
            );
        }
    }

    if !updated_in_place {
        emit_log(
            app,
            "yt-dlp",
            "Téléchargement de la dernière release officielle yt-dlp.exe depuis GitHub...",
            false,
            None,
        );
        let target_dir = managed_bin_dir();
        let tmp_path = target_dir.join("yt-dlp.exe.tmp");
        let final_path = target_dir.join("yt-dlp.exe");

        download_to_path_with_progress(
            app,
            "yt-dlp",
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe",
            &tmp_path,
            Duration::from_secs(180),
            20,
        )
        .await?;

        let tmp_clone = tmp_path.clone();
        let final_clone = final_path.clone();
        tokio::task::spawn_blocking(move || replace_binary_with_retries(&tmp_clone, &final_clone))
            .await
            .map_err(|e| format!("Erreur finalisation yt-dlp : {e}"))??;

        emit_log(
            app,
            "yt-dlp",
            format!("yt-dlp installé dans {}", final_path.display()),
            false,
            None,
        );
    }

    invalidate_binary_cache();

    let status = match check_tools_updates(settings).await {
        Ok(s) => s,
        Err(_) => get_tools_status(settings).await,
    };

    emit_log(
        app,
        "yt-dlp",
        format!(
            "yt-dlp prêt — version {}",
            status.ytdlp.version.as_deref().unwrap_or("inconnue")
        ),
        true,
        Some(true),
    );
    Ok(status)
}

pub async fn update_ffmpeg(app: &AppHandle, settings: &AppSettings) -> Result<ToolsStatus, String> {
    emit_log(app, "FFmpeg", "Démarrage de la mise à jour de FFmpeg...", false, None);

    let resolved = resolve_binary("ffmpeg", settings.custom_ffmpeg_path.as_deref());
    let mut updated_via_winget = false;

    if let Some(bin) = &resolved {
        if bin.source == "WinGet" {
            emit_log(
                app,
                "FFmpeg",
                "FFmpeg détecté via WinGet — tentative de mise à jour (winget upgrade Gyan.FFmpeg)...",
                false,
                None,
            );
            let mut cmd = hidden_tokio_command("winget");
            cmd.args([
                "upgrade",
                "--id",
                "Gyan.FFmpeg",
                "--accept-source-agreements",
                "--accept-package-agreements",
            ]);
            if let Ok(true) = run_and_stream(app, "FFmpeg", cmd).await {
                updated_via_winget = true;
            } else {
                emit_log(
                    app,
                    "FFmpeg",
                    "WinGet n'a pas appliqué de nouvelle mise à jour, bascule sur la release officielle Gyan.dev...",
                    false,
                    None,
                );
            }
        }
    }

    if !updated_via_winget {
        emit_log(
            app,
            "FFmpeg",
            "Recherche de la dernière build officielle Windows (GyanD/codexffmpeg)...",
            false,
            None,
        );

        let github_download_url = match shared_http_client()
            .get("https://api.github.com/repos/GyanD/codexffmpeg/releases/latest")
            .timeout(Duration::from_secs(15))
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => resp
                .json::<Value>()
                .await
                .ok()
                .and_then(|release| {
                    release
                        .get("assets")
                        .and_then(|a| a.as_array())
                        .and_then(|assets| {
                            assets.iter().find_map(|asset| {
                                let name = asset.get("name")?.as_str()?;
                                if name.ends_with("essentials_build.zip") {
                                    asset.get("browser_download_url")?.as_str().map(String::from)
                                } else {
                                    None
                                }
                            })
                        })
                }),
            _ => None,
        };

        // Fall back to official permanent gyan.dev URL if GitHub API is rate-limited
        let download_url = github_download_url.unwrap_or_else(|| {
            "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip".to_string()
        });

        emit_log(
            app,
            "FFmpeg",
            "Téléchargement de l'archive FFmpeg essentials (~95 Mo)...",
            false,
            None,
        );

        let bin_dir = managed_bin_dir();
        let zip_path = bin_dir.join("ffmpeg-download.zip");
        download_to_path_with_progress(
            app,
            "FFmpeg",
            &download_url,
            &zip_path,
            Duration::from_secs(300),
            10,
        )
        .await?;

        emit_log(app, "FFmpeg", "Extraction de ffmpeg.exe et ffprobe.exe...", false, None);
        let zip_path_clone = zip_path.clone();
        let bin_dir_clone = bin_dir.clone();
        let extract_res = tokio::task::spawn_blocking(move || -> Result<(), String> {
            let result = (|| -> Result<(), String> {
                let f = fs::File::open(&zip_path_clone)
                    .map_err(|e| format!("Impossible d'ouvrir le zip : {e}"))?;
                let mut archive = zip::ZipArchive::new(f)
                    .map_err(|e| format!("Archive zip corrompue : {e}"))?;
                let mut extracted_ffmpeg = false;
                for i in 0..archive.len() {
                    let mut entry = archive
                        .by_index(i)
                        .map_err(|e| format!("Erreur lecture zip : {e}"))?;
                    let name = entry.name().to_string();
                    if name.ends_with("/bin/ffmpeg.exe")
                        || name.ends_with("/bin/ffprobe.exe")
                        || name == "ffmpeg.exe"
                        || name == "ffprobe.exe"
                    {
                        let file_name = Path::new(&name)
                            .file_name()
                            .ok_or_else(|| "Nom de fichier invalide".to_string())?;
                        let dest = bin_dir_clone.join(file_name);
                        let tmp = bin_dir_clone.join(format!("{}.tmp", file_name.to_string_lossy()));
                        let mut out = fs::File::create(&tmp)
                            .map_err(|e| format!("Erreur création binaire : {e}"))?;
                        if let Err(e) = std::io::copy(&mut entry, &mut out) {
                            drop(out);
                            let _ = fs::remove_file(&tmp);
                            return Err(format!("Erreur extraction : {e}"));
                        }
                        drop(out);
                        replace_binary_with_retries(&tmp, &dest)?;
                        if file_name.eq_ignore_ascii_case("ffmpeg.exe") {
                            extracted_ffmpeg = true;
                        }
                    }
                }
                if !extracted_ffmpeg {
                    return Err("ffmpeg.exe introuvable dans l'archive téléchargée.".to_string());
                }
                Ok(())
            })();
            // Always remove the downloaded archive, even if extraction failed mid-way
            let _ = fs::remove_file(&zip_path_clone);
            result
        })
        .await
        .map_err(|e| format!("Erreur tâche extraction : {e}"))?;

        extract_res?;

        emit_log(
            app,
            "FFmpeg",
            format!("FFmpeg et FFprobe installés dans {}", bin_dir.display()),
            false,
            None,
        );
    }

    invalidate_binary_cache();

    let status = match check_tools_updates(settings).await {
        Ok(s) => s,
        Err(_) => get_tools_status(settings).await,
    };
    emit_log(
        app,
        "FFmpeg",
        format!(
            "FFmpeg prêt — version {}",
            status.ffmpeg.version.as_deref().unwrap_or("inconnue")
        ),
        true,
        Some(true),
    );
    Ok(status)
}

pub async fn install_deno(app: &AppHandle, settings: &AppSettings) -> Result<ToolsStatus, String> {
    emit_log(
        app,
        "Deno",
        "Téléchargement de la dernière version officielle de Deno pour Windows (YouTube EJS)...",
        false,
        None,
    );

    let bin_dir = managed_bin_dir();
    let zip_path = bin_dir.join("deno-download.zip");
    download_to_path_with_progress(
        app,
        "Deno",
        "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip",
        &zip_path,
        Duration::from_secs(180),
        20,
    )
    .await?;

    emit_log(app, "Deno", "Extraction de deno.exe...", false, None);
    let zip_clone = zip_path.clone();
    let dir_clone = bin_dir.clone();
    let extract_res = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let result = (|| -> Result<(), String> {
            let f = fs::File::open(&zip_clone)
                .map_err(|e| format!("Impossible d'ouvrir l'archive Deno : {e}"))?;
            let mut archive = zip::ZipArchive::new(f)
                .map_err(|e| format!("Archive zip Deno invalide : {e}"))?;
            let mut extracted_deno = false;
            for i in 0..archive.len() {
                let mut entry = archive
                    .by_index(i)
                    .map_err(|e| format!("Erreur lecture zip : {e}"))?;
                let name = entry.name().to_string();
                if name == "deno.exe" || name.ends_with("/deno.exe") {
                    let dest = dir_clone.join("deno.exe");
                    let tmp = dir_clone.join("deno.exe.tmp");
                    let mut out = fs::File::create(&tmp)
                        .map_err(|e| format!("Erreur création deno.exe : {e}"))?;
                    if let Err(e) = std::io::copy(&mut entry, &mut out) {
                        drop(out);
                        let _ = fs::remove_file(&tmp);
                        return Err(format!("Erreur extraction deno.exe : {e}"));
                    }
                    drop(out);
                    replace_binary_with_retries(&tmp, &dest)?;
                    extracted_deno = true;
                    break;
                }
            }
            if !extracted_deno {
                return Err("deno.exe introuvable dans l'archive téléchargée.".to_string());
            }
            Ok(())
        })();
        // Always clean up zip archive, even if extraction failed
        let _ = fs::remove_file(&zip_clone);
        result
    })
    .await
    .map_err(|e| format!("Erreur tâche extraction : {e}"))?;

    extract_res?;
    invalidate_binary_cache();

    let status = get_tools_status(settings).await;
    emit_log(
        app,
        "Deno",
        format!(
            "Deno installé dans {} (v{})",
            bin_dir.display(),
            status.js_runtime.version.as_deref().unwrap_or("?")
        ),
        true,
        Some(true),
    );
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_date_and_semver_versions() {
        assert!(is_newer_version(Some("2026.12.12"), Some("2026.12.20")));
        assert!(!is_newer_version(Some("2026.12.20"), Some("2026.12.12")));
        assert!(!is_newer_version(Some("2026.12.12"), Some("2026.12.12")));
        assert!(is_newer_version(Some("8.0.1"), Some("8.1.0")));
        assert!(!is_newer_version(Some("8.0.1"), Some("8.0.1")));
        assert!(is_newer_version(None, Some("2026.12.22")));
    }
}

