import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { getInitialLanguage } from "../i18n";
import {
  SUPPORTED_MEDIA_EXTENSIONS,
  type AppSettings,
  type CardColors,
  type CoflixEpisodeServersEvent,
  type CoflixServer,
  type ConversionRequest,
  type DownloadItem,
  type DownloadRequest,
  type LocalMediaInfo,
  type ProbeEpisodeMeta,
  type ProbePartial,
  type ProbedMedia,
  type ToolsStatus,
  type UpdateLogEvent,
} from "../types/kino";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

const DEFAULT_BROWSER_SETTINGS: AppSettings = {
  language: getInitialLanguage(),
  reducedAnimations: false,
  outputDir: "C:\\Users\\enzo1\\Downloads",
  defaultVideoFormat: "MP4",
  defaultAudioFormat: "MP3",
  defaultVideoQuality: "Max",
  defaultFps: "Max",
  defaultAudioBitrate: "320 kbps",
  multithreadingEnabled: true,
  threadCount: 8,
  maxConcurrentDownloads: 3,
  cookiesBrowser: null,
  customYtdlpPath: null,
  customFfmpegPath: null,
};

let browserSettings: AppSettings = { ...DEFAULT_BROWSER_SETTINGS };
let browserDownloads: DownloadItem[] = [];
const browserProbePartialListeners = new Set<(ev: ProbePartial) => void>();

function createPreviewDemoDownloads(): DownloadItem[] {
  return [
    {
      id: "demo-1",
      url: "https://www.youtube.com/watch?v=demo1",
      title: "48H pour sortir des BACKROOMS ! (Ft. Michou, Amine, Billy, LeGrandJD, Matt)",
      thumbnail: null,
      mode: "video",
      format: "MP4",
      quality: "2K",
      fps: "60 IPS",
      status: "downloading",
      progress: 12,
      speed: "18.4 MiB/s",
      eta: "00:34",
      stageLabel: "Téléchargement...",
      outputPath: null,
      outputDir: browserSettings.outputDir,
      fileSize: 1_420_000_000,
      error: null,
      meta: {
        uploader: "Inoxtag",
        viewCount: 21_000_000,
        likeCount: 692_000,
        durationSecs: null,
        releaseYear: null,
        genre: null,
        extractor: "Youtube",
        aspectRatio: 16 / 9,
      },
      cardColors: {
        bgStart: "rgb(31, 22, 10)",
        bgEnd: "rgb(56, 48, 22)",
        glow: "rgba(56, 48, 22, 0.45)",
      },
      createdAt: new Date().toISOString(),
      completedAt: null,
    },
    {
      id: "demo-2",
      url: "https://cdn.example.com/hls/dead-of-winter/master.m3u8",
      title: "Dead of Winter",
      thumbnail: null,
      mode: "video",
      format: "MP4",
      quality: "HD",
      fps: "24 IPS",
      status: "downloading",
      progress: 73,
      speed: "24.1 MiB/s",
      eta: "00:12",
      stageLabel: "Téléchargement...",
      outputPath: null,
      outputDir: browserSettings.outputDir,
      fileSize: 960_000_000,
      error: null,
      meta: {
        uploader: null,
        viewCount: null,
        likeCount: null,
        durationSecs: 5880,
        releaseYear: "2026",
        genre: "Thriller",
        extractor: "HLS / M3U8",
        aspectRatio: 0.66,
      },
      cardColors: {
        bgStart: "rgb(10, 24, 31)",
        bgEnd: "rgb(21, 48, 56)",
        glow: "rgba(21, 48, 56, 0.45)",
      },
      createdAt: new Date().toISOString(),
      completedAt: null,
    },
    {
      id: "demo-3",
      url: "https://www.youtube.com/watch?v=demo3",
      title: "🔥 LA GUERRE DES PIXELS ! - (ft. Squeezie, Inoxtag, Amine, Locklear...)",
      thumbnail: null,
      mode: "video",
      format: "MP4",
      quality: "HD",
      fps: "24 IPS",
      status: "completed",
      progress: 100,
      speed: null,
      eta: null,
      stageLabel: null,
      outputPath: "C:\\Users\\enzo1\\Downloads\\LA_GUERRE_DES_PIXELS.mp4",
      outputDir: browserSettings.outputDir,
      fileSize: 842_000_000,
      error: null,
      meta: {
        uploader: "Kameto",
        viewCount: 4_200_000,
        likeCount: 119_000,
        durationSecs: 3070,
        releaseYear: null,
        genre: null,
        extractor: "Youtube",
        aspectRatio: 16 / 9,
      },
      cardColors: {
        bgStart: "rgb(17, 34, 12)",
        bgEnd: "rgb(52, 43, 21)",
        glow: "rgba(52, 43, 21, 0.48)",
      },
      createdAt: new Date().toISOString(),
      completedAt: new Date().toISOString(),
    },
  ];
}

export async function getSettings(): Promise<AppSettings> {
  if (!isTauriRuntime()) return { ...browserSettings };
  return invoke<AppSettings>("get_settings");
}

export async function saveSettings(settings: AppSettings): Promise<AppSettings> {
  if (!isTauriRuntime()) {
    browserSettings = { ...settings };
    return { ...browserSettings };
  }
  return invoke<AppSettings>("save_settings", { settings });
}

export async function getDefaultDownloadsDir(): Promise<string> {
  if (!isTauriRuntime()) return DEFAULT_BROWSER_SETTINGS.outputDir;
  return invoke<string>("get_default_downloads_dir");
}

export async function pickOutputFolder(
  defaultPath?: string,
  title = "Choisir le dossier de sortie"
): Promise<string | null> {
  if (!isTauriRuntime()) return defaultPath ?? DEFAULT_BROWSER_SETTINGS.outputDir;
  const selected = await openDialog({
    directory: true,
    multiple: false,
    defaultPath,
    title,
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickLocalMediaFiles(
  title = "Choisir des médias à convertir",
  filterName = "Médias vidéo & audio"
): Promise<string[]> {
  if (!isTauriRuntime()) {
    return ["C:\\Users\\enzo1\\Videos\\Gameplay_4K_Clip.mkv"];
  }
  const selected = await openDialog({
    directory: false,
    multiple: true,
    title,
    filters: [
      {
        name: filterName,
        extensions: [...SUPPORTED_MEDIA_EXTENSIONS],
      },
    ],
  });
  if (!selected) return [];
  return Array.isArray(selected) ? selected : [selected];
}

export async function probeLocalMedia(paths: string[]): Promise<LocalMediaInfo[]> {
  if (!isTauriRuntime()) {
    await new Promise((r) => setTimeout(r, 260));
    return paths.map((raw) => {
      const fileName = raw.split(/[\\/]/).pop() || "media.mkv";
      const dotIdx = fileName.lastIndexOf(".");
      const title = dotIdx > 0 ? fileName.slice(0, dotIdx) : fileName;
      const ext = (dotIdx > 0 ? fileName.slice(dotIdx + 1) : "MKV").toUpperCase();
      const isAudio = ["MP3", "M4A", "WAV", "FLAC", "OPUS", "OGG", "AAC"].includes(ext);
      return {
        path: raw,
        fileName,
        title,
        sourceExt: ext,
        hasVideo: !isAudio,
        hasAudio: true,
        videoCodec: isAudio ? null : "h264",
        audioCodec: isAudio ? ext.toLowerCase() : "aac",
        width: isAudio ? null : 1920,
        height: isAudio ? null : 1080,
        fps: isAudio ? null : 60,
        durationSecs: 218,
        fileSize: isAudio ? 8_420_000 : 148_500_000,
        bitrateKbps: isAudio ? 320 : 5400,
        aspectRatio: isAudio ? null : 16 / 9,
        thumbnail: null,
        cardColors: {
          bgStart: "rgb(19, 28, 42)",
          bgEnd: "rgb(54, 38, 22)",
          glow: "rgba(255, 206, 137, 0.42)",
        },
      };
    });
  }
  return invoke<LocalMediaInfo[]>("probe_local_media", { paths });
}

export async function startConversion(request: ConversionRequest): Promise<DownloadItem> {
  if (!isTauriRuntime()) {
    const srcExt = request.probed?.sourceExt ?? "MKV";
    const isLossless = request.targetFormat === "WAV" || request.targetFormat === "FLAC";
    const created: DownloadItem = {
      id: `conv-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      url: request.sourcePath,
      title: request.probed?.title ?? "Média converti",
      thumbnail: request.probed?.thumbnail ?? null,
      mode: request.mode,
      format: request.targetFormat.toUpperCase(),
      quality:
        request.mode === "audio"
          ? isLossless
            ? "Lossless"
            : request.audioBitrate
          : request.videoQuality,
      fps: request.mode === "audio" ? "Audio" : "60 IPS",
      status: "encoding",
      progress: 46,
      speed: "4.8x",
      eta: "00:11",
      stageLabel: `Conversion en ${request.targetFormat.toUpperCase()}...`,
      outputPath: null,
      outputDir: browserSettings.outputDir,
      fileSize: request.probed?.fileSize ?? null,
      error: null,
      meta: {
        uploader: `${srcExt} → ${request.targetFormat.toUpperCase()}`,
        viewCount: null,
        likeCount: null,
        durationSecs: request.probed?.durationSecs ?? 218,
        releaseYear: null,
        genre: null,
        extractor: "Convertisseur",
        aspectRatio: request.probed?.aspectRatio ?? 16 / 9,
      },
      cardColors: request.probed?.cardColors ?? null,
      jobKind: "convert",
      saveNextToSource: request.saveNextToSource,
      createdAt: new Date().toISOString(),
      completedAt: null,
    };
    browserDownloads = [created, ...browserDownloads];
    return created;
  }
  return invoke<DownloadItem>("start_conversion", { request });
}

export async function listDownloads(): Promise<DownloadItem[]> {
  if (!isTauriRuntime()) {
    const params = new URLSearchParams(window.location.search);
    const demo = params.get("demo");
    if (demo === "downloads" && browserDownloads.length === 0) {
      browserDownloads = createPreviewDemoDownloads();
    } else if (demo === "history" && browserDownloads.length === 0) {
      browserDownloads = createPreviewDemoDownloads().map((item) => ({
        ...item,
        status: "completed" as const,
        progress: 100,
        speed: null,
        eta: null,
        stageLabel: null,
        outputPath: item.outputPath ?? `${browserSettings.outputDir}\\${item.id}.mp4`,
        fileSize: item.fileSize ?? 524_000_000,
        completedAt: item.completedAt ?? new Date().toISOString(),
      }));
    }
    return [...browserDownloads];
  }
  return invoke<DownloadItem[]>("list_downloads");
}

export async function probeMedia(url: string): Promise<ProbedMedia> {
  if (!isTauriRuntime()) {
    if (!url.startsWith("http://") && !url.startsWith("https://")) {
      await new Promise((r) => setTimeout(r, 250));
      throw new Error("Le lien doit commencer par http:// ou https://.");
    }
    await new Promise((r) => setTimeout(r, 450));
    for (const listener of browserProbePartialListeners) {
      listener({
        url,
        title: "Aperçu média détecté",
        uploader: "Aperçu navigateur",
        extractor: "Preview",
        aspectRatio: 16 / 9,
      });
    }
    await new Promise((r) => setTimeout(r, 650));
    return {
      url,
      title: "Aperçu média détecté",
      thumbnail: null,
      meta: {
        uploader: "Aperçu navigateur",
        viewCount: 120_000,
        likeCount: 8_400,
        durationSecs: 240,
        releaseYear: "2026",
        genre: null,
        extractor: "Preview",
        aspectRatio: 16 / 9,
      },
      cardColors: {
        bgStart: "rgb(14, 28, 42)",
        bgEnd: "rgb(48, 28, 56)",
        glow: "rgba(48, 28, 56, 0.45)",
      },
      availableQualities: ["720p", "480p", "360p"],
      availableFps: ["30 IPS", "24 IPS"],
      fpsByQuality: {
        "720p": ["30 IPS"],
        "480p": ["30 IPS"],
        "360p": ["24 IPS"],
      },
      maxQuality: "720p",
      maxFps: "30 IPS",
      videoSizes: {
        Max: 42_600_000,
        "720p|30 IPS": 42_600_000,
        "720p": 42_600_000,
        "480p|30 IPS": 21_400_000,
        "480p": 21_400_000,
        "360p|24 IPS": 12_800_000,
        "360p": 12_800_000,
      },
      audioSizes: {
        "320 kbps": 9_600_000,
        "256 kbps": 7_680_000,
        "192 kbps": 5_760_000,
        "128 kbps": 3_840_000,
        FLAC: 28_500_000,
        WAV: 42_336_000,
        default: 5_760_000,
      },
    };
  }
  return invoke<ProbedMedia>("probe_media", { url });
}

export async function subscribeProbePartial(
  onPartial: (ev: ProbePartial) => void
): Promise<() => void> {
  if (!isTauriRuntime()) {
    browserProbePartialListeners.add(onPartial);
    return () => {
      browserProbePartialListeners.delete(onPartial);
    };
  }
  const unlisten = await listen<ProbePartial>("probe-partial", (ev) => onPartial(ev.payload));
  return () => unlisten();
}

export async function subscribeProbeEpisodeMeta(
  onMeta: (ev: ProbeEpisodeMeta) => void
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  const unlisten = await listen<ProbeEpisodeMeta>("probe-episode-meta", (ev) =>
    onMeta(ev.payload)
  );
  return () => unlisten();
}

export async function subscribeCoflixEpisodeServers(
  onEvent: (ev: CoflixEpisodeServersEvent) => void
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  const unlisten = await listen<CoflixEpisodeServersEvent>("coflix-episode-servers", (ev) =>
    onEvent(ev.payload)
  );
  return () => unlisten();
}

export async function coflixLoadSeasonServers(params: {
  pageUrl: string;
  baseUrl: string;
  postId: number;
  tmdbId: string;
  season: number;
  episodeNumbers: number[];
}): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke("coflix_load_season_servers", params);
}

export async function coflixResolveEpisodeServers(params: {
  baseUrl: string;
  postId: number;
  tmdbId: string;
  season: number;
  episode: number;
  tid: number;
}): Promise<[number, CoflixServer[]]> {
  if (!isTauriRuntime()) return [params.tid, []];
  return invoke<[number, CoflixServer[]]>("coflix_resolve_episode_servers", params);
}

export async function extractThumbnailColors(url: string): Promise<CardColors | null> {
  if (!isTauriRuntime()) return null;
  return invoke<CardColors | null>("extract_thumbnail_colors", { url });
}

export async function startDownload(request: DownloadRequest): Promise<DownloadItem> {
  if (!isTauriRuntime()) {
    const created: DownloadItem = {
      id: `web-${Date.now()}`,
      url: request.url,
      title: request.probed?.title ?? request.url,
      thumbnail: request.probed?.thumbnail ?? null,
      mode: request.mode,
      format: request.format,
      quality: request.quality,
      fps: request.fps,
      status: "downloading",
      progress: 24,
      speed: "12.8 MiB/s",
      eta: "00:18",
      stageLabel: "Téléchargement...",
      outputPath: null,
      outputDir: browserSettings.outputDir,
      fileSize:
        request.mode === "audio"
          ? request.probed?.audioSizes?.[request.format.toUpperCase()] ??
            request.probed?.audioSizes?.[request.quality] ??
            request.probed?.audioSizes?.default ??
            null
          : request.probed?.videoSizes?.[`${request.quality}|${request.fps}`] ??
            request.probed?.videoSizes?.[request.quality] ??
            request.probed?.videoSizes?.Max ??
            null,
      error: null,
      meta: request.probed?.meta ?? {
        uploader: "Aperçu navigateur",
        viewCount: null,
        likeCount: null,
        durationSecs: 240,
        releaseYear: "2026",
        genre: null,
        extractor: "Preview",
        aspectRatio: 16 / 9,
      },
      cardColors: request.probed?.cardColors ?? null,
      createdAt: new Date().toISOString(),
      completedAt: null,
    };
    browserDownloads = [created, ...browserDownloads];
    return created;
  }
  return invoke<DownloadItem>("start_download", { request });
}

export async function startPlaylistDownloads(
  requests: DownloadRequest[],
  playlistTitle?: string | null
): Promise<DownloadItem[]> {
  if (requests.length === 0) return [];
  if (!isTauriRuntime()) {
    const playlistId = requests.length > 1 ? `pl-${Date.now()}` : null;
    const total = requests.length;
    const created: DownloadItem[] = requests.map((req, idx) => ({
      id: `web-${Date.now()}-${idx}`,
      url: req.url,
      title: req.probed?.title ?? req.url,
      thumbnail: req.probed?.thumbnail ?? null,
      mode: req.mode,
      format: req.format,
      quality: req.quality,
      fps: req.fps,
      status: idx < browserSettings.maxConcurrentDownloads ? "downloading" : "queued",
      progress: idx < browserSettings.maxConcurrentDownloads ? 22 : 0,
      speed: idx < browserSettings.maxConcurrentDownloads ? "18.4 MiB/s" : null,
      eta: idx < browserSettings.maxConcurrentDownloads ? "00:24" : null,
      stageLabel:
        idx < browserSettings.maxConcurrentDownloads
          ? "Téléchargement HLS natif..."
          : "En attente dans la file...",
      outputPath: null,
      outputDir: browserSettings.outputDir,
      fileSize: null,
      error: null,
      meta: req.probed?.meta ?? {
        uploader: null,
        viewCount: null,
        likeCount: null,
        durationSecs: null,
        releaseYear: null,
        genre: null,
        extractor: "Coflix",
        aspectRatio: 2 / 3,
      },
      cardColors: req.probed?.cardColors ?? null,
      referer: req.probed?.referer ?? null,
      customFilename: req.probed?.customFilename ?? null,
      playlistId,
      playlistTitle: playlistTitle ?? req.playlistTitle ?? null,
      playlistIndex: idx + 1,
      playlistTotal: total,
      seasonNumber: req.seasonNumber ?? null,
      episodeNumber: req.episodeNumber ?? null,
      serverLabel: req.serverLabel ?? null,
      coflix: req.coflix ?? null,
      createdAt: new Date().toISOString(),
      completedAt: null,
    }));
    browserDownloads = [...created, ...browserDownloads];
    return created;
  }
  return invoke<DownloadItem[]>("start_playlist_downloads", {
    requests,
    playlistTitle: playlistTitle ?? null,
  });
}

export async function cancelPlaylist(playlistId: string): Promise<void> {
  if (!isTauriRuntime()) {
    browserDownloads = browserDownloads.map((item) =>
      item.playlistId === playlistId &&
      ["queued", "fetching_info", "downloading", "encoding"].includes(item.status)
        ? { ...item, status: "cancelled", stageLabel: "Annulé" }
        : item
    );
    return;
  }
  return invoke("cancel_playlist", { playlistId });
}

export async function cancelDownload(id: string): Promise<void> {
  if (!isTauriRuntime()) {
    browserDownloads = browserDownloads.map((item) =>
      item.id === id ? { ...item, status: "cancelled", stageLabel: "Annulé" } : item
    );
    return;
  }
  return invoke("cancel_download", { id });
}

export async function removeDownload(id: string): Promise<void> {
  if (!isTauriRuntime()) {
    browserDownloads = browserDownloads.filter((item) => item.id !== id);
    return;
  }
  return invoke("remove_download", { id });
}

export async function clearCompletedDownloads(): Promise<void> {
  if (!isTauriRuntime()) {
    browserDownloads = browserDownloads.filter((item) =>
      ["queued", "fetching_info", "downloading", "encoding"].includes(item.status)
    );
    return;
  }
  return invoke("clear_completed_downloads");
}

export async function getToolsStatus(): Promise<ToolsStatus> {
  if (!isTauriRuntime()) {
    const params = new URLSearchParams(window.location.search);
    if (params.get("demo") === "setup") {
      return {
        ytdlp: {
          name: "yt-dlp",
          installed: false,
          version: null,
          path: null,
          source: "Introuvable",
          latestVersion: null,
          updateAvailable: false,
        },
        ffmpeg: {
          name: "FFmpeg",
          installed: false,
          version: null,
          path: null,
          source: "Introuvable",
          latestVersion: null,
          updateAvailable: false,
        },
        jsRuntime: {
          name: "Deno / Node.js",
          installed: false,
          version: null,
          path: null,
          source: "Introuvable",
          latestVersion: null,
          updateAvailable: false,
        },
        ffprobePath: null,
        cpuThreads: 16,
        configDir: "C:\\Users\\enzo1\\AppData\\Roaming\\DOWN+",
        managedBinDir: "C:\\Users\\enzo1\\AppData\\Local\\DOWN+\\bin",
      };
    }
    return {
      ytdlp: {
        name: "yt-dlp",
        installed: true,
        version: "2026.12.12",
        path: "C:\\Program Files\\yt-dlp\\yt-dlp.exe",
        source: "Système",
        latestVersion: null,
        updateAvailable: false,
      },
      ffmpeg: {
        name: "FFmpeg",
        installed: true,
        version: "8.0.1",
        path: "C:\\Users\\enzo1\\AppData\\Local\\Microsoft\\WinGet\\Links\\ffmpeg.exe",
        source: "WinGet",
        latestVersion: null,
        updateAvailable: false,
      },
      jsRuntime: {
        name: "Deno",
        installed: true,
        version: "2.3.1",
        path: "C:\\Users\\enzo1\\AppData\\Local\\DOWN+\\bin\\deno.exe",
        source: "DOWN+ Local",
        latestVersion: null,
        updateAvailable: false,
      },
      ffprobePath: "C:\\Users\\enzo1\\AppData\\Local\\Microsoft\\WinGet\\Links\\ffprobe.exe",
      cpuThreads: 16,
      configDir: "C:\\Users\\enzo1\\AppData\\Roaming\\DOWN+",
      managedBinDir: "C:\\Users\\enzo1\\AppData\\Local\\DOWN+\\bin",
    };
  }
  return invoke<ToolsStatus>("get_tools_status");
}

export async function checkToolsUpdates(): Promise<ToolsStatus> {
  if (!isTauriRuntime()) {
    const base = await getToolsStatus();
    base.ytdlp.latestVersion = "2026.12.22";
    base.ytdlp.updateAvailable = true;
    base.ffmpeg.latestVersion = "8.0.1";
    base.ffmpeg.updateAvailable = false;
    base.jsRuntime.latestVersion = "2.3.1";
    base.jsRuntime.updateAvailable = false;
    return base;
  }
  return invoke<ToolsStatus>("check_tools_updates");
}

export async function updateYtdlp(): Promise<ToolsStatus> {
  if (!isTauriRuntime()) return getToolsStatus();
  return invoke<ToolsStatus>("update_ytdlp");
}

export async function updateFfmpeg(): Promise<ToolsStatus> {
  if (!isTauriRuntime()) return getToolsStatus();
  return invoke<ToolsStatus>("update_ffmpeg");
}

export async function installDeno(): Promise<ToolsStatus> {
  if (!isTauriRuntime()) return getToolsStatus();
  return invoke<ToolsStatus>("install_deno");
}

export async function clearYtdlpCache(): Promise<string> {
  if (!isTauriRuntime()) return "Cache yt-dlp vidé avec succès.";
  return invoke<string>("clear_ytdlp_cache");
}

export async function openMediaFile(path: string): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke("open_media_file", { path });
}

export async function revealInFolder(path: string, fallbackDir?: string): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke("reveal_in_folder", { path, fallbackDir: fallbackDir ?? null });
}

export async function openExternalUrl(url: string): Promise<void> {
  if (!isTauriRuntime()) {
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  return invoke("open_external_url", { url });
}

export async function subscribeDownloadEvents(handlers: {
  onUpdated: (item: DownloadItem) => void;
  onRemoved: (id: string) => void;
  onCleared: () => void;
}): Promise<() => void> {
  if (!isTauriRuntime()) return () => {};
  const unlisteners: UnlistenFn[] = await Promise.all([
    listen<DownloadItem>("download-updated", (ev) => handlers.onUpdated(ev.payload)),
    listen<string>("download-removed", (ev) => handlers.onRemoved(ev.payload)),
    listen<boolean>("downloads-cleared", () => handlers.onCleared()),
  ]);
  return () => {
    for (const unlisten of unlisteners) {
      unlisten();
    }
  };
}

export async function subscribeUpdateLogs(
  onLog: (ev: UpdateLogEvent) => void
): Promise<() => void> {
  if (!isTauriRuntime()) return () => {};
  const unlisten = await listen<UpdateLogEvent>("tool-update-log", (ev) => onLog(ev.payload));
  return () => unlisten();
}

export async function subscribeFileDragDrop(handlers: {
  onEnter?: (paths: string[]) => void;
  onDrop: (paths: string[]) => void;
  onLeave?: () => void;
}): Promise<() => void> {
  if (!isTauriRuntime()) return () => {};
  const unlisten = await getCurrentWebview().onDragDropEvent((event) => {
    const payload = event.payload;
    if (payload.type === "enter") {
      handlers.onEnter?.(payload.paths);
    } else if (payload.type === "drop") {
      handlers.onDrop(payload.paths);
    } else if (payload.type === "leave") {
      handlers.onLeave?.();
    }
  });
  return () => unlisten();
}
