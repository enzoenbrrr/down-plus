import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ErrorToast, type ToastItem } from "./components/ErrorToast";
import { HistoryView } from "./components/HistoryView";
import { HomeView } from "./components/HomeView";
import { ReleaseNotesModal } from "./components/ReleaseNotesModal";
import { SettingsView } from "./components/SettingsView";
import { SetupModal } from "./components/SetupModal";
import { Sidebar } from "./components/Sidebar";
import { UiIcon } from "./components/UiIcon";
import { getReleaseNoteForVersion, normalizeReleaseVersion } from "./data/releaseNotes";
import { I18nProvider, getInitialLanguage, normalizeLanguage } from "./i18n";
import { TRANSLATIONS } from "./i18n/translations";
import {
  isAudioFormat,
  type AppSettings,
  type ConversionRequest,
  type DownloadItem,
  type DownloadRequest,
  type LocalMediaInfo,
  type MediaMode,
  type NavSection,
  type ToolsStatus,
  type UpdateLogEvent,
} from "./types/kino";
import { isActiveStatus } from "./utils/formatters";
import {
  cancelDownload,
  cancelPlaylist,
  checkToolsUpdates,
  clearCompletedDownloads,
  clearYtdlpCache,
  getDefaultDownloadsDir,
  getSettings,
  getToolsStatus,
  installDeno,
  isTauriRuntime,
  listDownloads,
  openExternalUrl,
  openMediaFile,
  pickLocalMediaFiles,
  pickOutputFolder,
  probeLocalMedia,
  removeDownload,
  revealInFolder,
  saveSettings,
  startConversion,
  startDownload,
  startPlaylistDownloads,
  subscribeDownloadEvents,
  subscribeFileDragDrop,
  subscribeUpdateLogs,
  updateFfmpeg,
  updateYtdlp,
} from "./utils/tauriBridge";
import {
  APP_VERSION,
  checkForAppUpdate,
  getCurrentAppVersion,
  type AppUpdateProgress,
  type AvailableAppUpdate,
} from "./utils/updater";

const FALLBACK_SETTINGS: AppSettings = {
  language: getInitialLanguage(),
  reducedAnimations: false,
  outputDir: "",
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

function pickRandomHeroTitleIndex(prev: number, count: number): number {
  if (count <= 1) return 0;
  if (prev < 0) return Math.floor(Math.random() * count);
  const offset = 1 + Math.floor(Math.random() * (count - 1));
  return (prev + offset) % count;
}

const HERO_TITLE_COUNT = TRANSLATIONS.fr.home.heroTitles.length;

export function App() {
  const [section, setSection] = useState<NavSection>(() => {
    const params = new URLSearchParams(window.location.search);
    const tab = params.get("tab");
    if (tab === "history" || tab === "settings") return tab;
    return "home";
  });

  const [heroTitleIndex, setHeroTitleIndex] = useState<number>(() =>
    pickRandomHeroTitleIndex(-1, HERO_TITLE_COUNT)
  );

  const [sidebarCollapsed, setSidebarCollapsed] = useState<boolean>(() => {
    const params = new URLSearchParams(window.location.search);
    if (params.get("collapsed") === "1") return true;
    try {
      return localStorage.getItem("downplus-sidebar-collapsed") === "1";
    } catch {
      return false;
    }
  });

  const handleToggleSidebar = useCallback(() => {
    setSidebarCollapsed((prev) => {
      const next = !prev;
      try {
        localStorage.setItem("downplus-sidebar-collapsed", next ? "1" : "0");
      } catch {
        // Ignore storage errors
      }
      return next;
    });
  }, []);

  const [settings, setSettings] = useState<AppSettings>(FALLBACK_SETTINGS);
  const activeLang = normalizeLanguage(settings.language);
  const t = TRANSLATIONS[activeLang];
  const tRef = useRef(t);
  tRef.current = t;
  const [downloads, setDownloads] = useState<DownloadItem[]>([]);
  // Only downloads started during the current app session appear on Accueil;
  // persisted past downloads stay cleanly inside Historique.
  const [sessionDownloadIds, setSessionDownloadIds] = useState<string[]>([]);
  const [toolsStatus, setToolsStatus] = useState<ToolsStatus | null>(null);
  const [toasts, setToasts] = useState<ToastItem[]>([]);

  const toastTimersRef = useRef<
    Map<string, { timerId: number; startedAt: number; remainingMs: number }>
  >(new Map());

  const finalizeRemoveToast = useCallback((id: string) => {
    const entry = toastTimersRef.current.get(id);
    if (entry) {
      window.clearTimeout(entry.timerId);
      toastTimersRef.current.delete(id);
    }
    setToasts((prev) => prev.map((t) => (t.id === id ? { ...t, closing: true } : t)));
    window.setTimeout(() => {
      setToasts((prev) => prev.filter((t) => t.id !== id));
    }, 420);
  }, []);

  const scheduleToastDismiss = useCallback(
    (id: string, delayMs: number) => {
      const existing = toastTimersRef.current.get(id);
      if (existing) window.clearTimeout(existing.timerId);
      const timerId = window.setTimeout(() => {
        finalizeRemoveToast(id);
      }, delayMs);
      toastTimersRef.current.set(id, {
        timerId,
        startedAt: Date.now(),
        remainingMs: delayMs,
      });
    },
    [finalizeRemoveToast]
  );

  const pushErrorToast = useCallback(
    (title: string, message: string) => {
      const durationMs = 6000;
      const id = `toast-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
      setToasts((prev) => [...prev.filter((t) => !t.closing).slice(-2), { id, title, message, durationMs }]);
      scheduleToastDismiss(id, durationMs);
    },
    [scheduleToastDismiss]
  );

  const pauseToast = useCallback((id: string) => {
    const entry = toastTimersRef.current.get(id);
    if (!entry) return;
    window.clearTimeout(entry.timerId);
    const elapsed = Date.now() - entry.startedAt;
    entry.remainingMs = Math.max(900, entry.remainingMs - elapsed);
  }, []);

  const resumeToast = useCallback(
    (id: string) => {
      const entry = toastTimersRef.current.get(id);
      if (!entry) return;
      scheduleToastDismiss(id, entry.remainingMs);
    },
    [scheduleToastDismiss]
  );

  const dismissToast = useCallback(
    (id: string) => {
      finalizeRemoveToast(id);
    },
    [finalizeRemoveToast]
  );

  useEffect(() => {
    const timers = toastTimersRef.current;
    return () => {
      for (const entry of timers.values()) {
        window.clearTimeout(entry.timerId);
      }
      timers.clear();
    };
  }, []);

  // Local drag-and-drop media converter state (hosted directly inside InputBar)
  const [converterFiles, setConverterFiles] = useState<LocalMediaInfo[]>([]);
  const [converterProbing, setConverterProbing] = useState(false);
  const [converterSubmitting, setConverterSubmitting] = useState(false);
  const [dragActive, setDragActive] = useState(false);

  // Active picker state in the InputBar (synced with user defaults)
  const [mode, setMode] = useState<MediaMode>("video");
  const [quality, setQuality] = useState("Max");
  const [fps, setFps] = useState("Max");
  const [format, setFormat] = useState("MP4");
  const [audioBitrate, setAudioBitrate] = useState("320 kbps");

  // Update management state
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [updatingTool, setUpdatingTool] = useState<string | null>(null);
  const [updateLogs, setUpdateLogs] = useState<UpdateLogEvent[]>([]);

  // First-launch one-click setup modal state (auto-shown only when required tools are missing)
  const [setupDismissed, setSetupDismissed] = useState(false);
  const [setupClosing, setSetupClosing] = useState(false);
  const [setupInstalling, setSetupInstalling] = useState(false);
  const [setupActiveTool, setSetupActiveTool] = useState<string | null>(null);
  const [setupCompletedSteps, setSetupCompletedSteps] = useState(0);
  const [setupTotalSteps, setSetupTotalSteps] = useState(0);
  const [setupError, setSetupError] = useState<string | null>(null);
  const [setupFinished, setSetupFinished] = useState(false);

  // DOWN+ app auto-updater state (tauri-plugin-updater)
  const [appVersion, setAppVersion] = useState(APP_VERSION);
  const [appUpdate, setAppUpdate] = useState<AvailableAppUpdate | null>(null);
  const [checkingAppUpdate, setCheckingAppUpdate] = useState(false);
  const [appUpdateCheckedOnce, setAppUpdateCheckedOnce] = useState(false);
  const [installingAppUpdate, setInstallingAppUpdate] = useState(false);
  const [appUpdateProgress, setAppUpdateProgress] = useState<AppUpdateProgress | null>(null);
  const [appUpdateError, setAppUpdateError] = useState<string | null>(null);
  const [scrollToUpdatesNonce, setScrollToUpdatesNonce] = useState(0);

  // Near-fullscreen "What's New" release notes modal (shown once per installed version)
  const [releaseNotesOpen, setReleaseNotesOpen] = useState(false);
  const releaseNotesCheckedVersionRef = useRef<string | null>(null);

  const downloadsRef = useRef<DownloadItem[]>(downloads);
  downloadsRef.current = downloads;

  useEffect(() => {
    let mounted = true;

    // Stage 1: Instant local hydration (settings + history + version) without waiting for external tool spawns
    async function hydrateCore() {
      try {
        const [loadedSettings, loadedDownloads, version] = await Promise.all([
          getSettings(),
          listDownloads(),
          getCurrentAppVersion(),
        ]);
        if (!mounted) return;
        setAppVersion(version);
        setSettings(loadedSettings);
        setDownloads(loadedDownloads);
        // Only show active session items in browser preview when explicitly requested via ?demo=downloads
        if (!isTauriRuntime()) {
          const params = new URLSearchParams(window.location.search);
          const demo = params.get("demo");
          if (demo === "downloads") {
            setSessionDownloadIds(loadedDownloads.map((d) => d.id));
          } else if (demo === "converter") {
            const demoProbed = await probeLocalMedia([
              "C:\\Users\\enzo1\\Videos\\Trailer_4K_HDR.mkv",
            ]);
            if (mounted) {
              setConverterFiles(demoProbed);
            }
          } else if (demo === "converter-multi") {
            const demoProbed = await probeLocalMedia([
              "C:\\Users\\enzo1\\Videos\\Trailer_4K_HDR.mkv",
              "C:\\Users\\enzo1\\Music\\Synthwave_Session.wav",
            ]);
            if (mounted) {
              setConverterFiles(demoProbed);
            }
          } else if (demo === "error") {
            const tr = tRef.current;
            pushErrorToast(tr.toasts.demoPdfErrorTitle, tr.toasts.demoPdfErrorMsg);
          }
        }
        setQuality(loadedSettings.defaultVideoQuality || "Max");
        setFps(loadedSettings.defaultFps || "Max");
        setFormat(loadedSettings.defaultVideoFormat || "MP4");
        setAudioBitrate(loadedSettings.defaultAudioBitrate || "320 kbps");
      } catch (err) {
        if (mounted) {
          pushErrorToast(
            tRef.current.toasts.initErrorTitle,
            err instanceof Error ? err.message : String(err)
          );
        }
      }
    }

    // Stage 2: Background binary probe (yt-dlp / FFmpeg / JS runtime) so startup stays instantaneous
    async function hydrateTools() {
      try {
        const loadedTools = await getToolsStatus();
        if (mounted) {
          setToolsStatus(loadedTools);
        }
      } catch {
        // Non-fatal: Settings still allows manual check
      }
    }

    hydrateCore();
    hydrateTools();

    let cleanupDownloads: (() => void) | null = null;
    let cleanupLogs: (() => void) | null = null;

    subscribeDownloadEvents({
      onUpdated: (item) => {
        setDownloads((prev) => {
          const idx = prev.findIndex((x) => x.id === item.id);
          if (idx === -1) return [item, ...prev];
          const copy = [...prev];
          copy[idx] = item;
          return copy;
        });
        if (isActiveStatus(item.status)) {
          setSessionDownloadIds((prev) => (prev.includes(item.id) ? prev : [item.id, ...prev]));
        }
      },
      onRemoved: (id) => {
        setDownloads((prev) => prev.filter((x) => x.id !== id));
        setSessionDownloadIds((prev) => prev.filter((x) => x !== id));
      },
      onCleared: () => {
        setDownloads((prev) =>
          prev.filter((x) =>
            ["queued", "fetching_info", "downloading", "encoding"].includes(x.status)
          )
        );
      },
    }).then((fn) => {
      if (!mounted) {
        fn();
        return;
      }
      cleanupDownloads = fn;
    });

    subscribeUpdateLogs((logEv) => {
      setUpdateLogs((prev) => [...prev.slice(-140), logEv]);
    }).then((fn) => {
      if (!mounted) {
        fn();
        return;
      }
      cleanupLogs = fn;
    });

    return () => {
      mounted = false;
      cleanupDownloads?.();
      cleanupLogs?.();
    };
  }, [pushErrorToast]);

  // Silent background check for a newer DOWN+ GitHub Release shortly after launch
  useEffect(() => {
    let cancelled = false;
    const isDemoUpdate =
      !isTauriRuntime() && new URLSearchParams(window.location.search).get("demo") === "update";
    const timer = window.setTimeout(async () => {
      try {
        const found = await checkForAppUpdate();
        if (!cancelled && found) {
          setAppUpdate(found);
          setAppUpdateCheckedOnce(true);
        }
      } catch {
        // Ignore silent startup check failures (offline, no published release yet, etc.)
      }
    }, isDemoUpdate ? 0 : 2400);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, []);

  const handleUpdateSettings = useCallback(async (next: AppSettings) => {
    const saved = await saveSettings(next);
    setSettings(saved);
    setQuality(saved.defaultVideoQuality);
    setFps(saved.defaultFps);
    setAudioBitrate(saved.defaultAudioBitrate);
    setFormat((currentFmt) =>
      isAudioFormat(currentFmt) ? saved.defaultAudioFormat : saved.defaultVideoFormat
    );
  }, []);

  const handleStartDownload = useCallback(async (request: DownloadRequest) => {
    const created = await startDownload(request);
    setSessionDownloadIds((prev) => (prev.includes(created.id) ? prev : [created.id, ...prev]));
    setDownloads((prev) => {
      if (prev.some((x) => x.id === created.id)) return prev;
      return [created, ...prev];
    });
  }, []);

  const handleStartPlaylistDownloads = useCallback(
    async (requests: DownloadRequest[], playlistTitle?: string | null) => {
      if (requests.length === 0) return;
      if (requests.length === 1) {
        await handleStartDownload(requests[0]);
        return;
      }
      const createdList = await startPlaylistDownloads(requests, playlistTitle ?? null);
      if (createdList.length === 0) return;
      setSessionDownloadIds((prev) => {
        const existing = new Set(prev);
        const additions = createdList.map((item) => item.id).filter((id) => !existing.has(id));
        return [...additions, ...prev];
      });
      setDownloads((prev) => {
        const existing = new Set(prev.map((x) => x.id));
        const additions = createdList.filter((item) => !existing.has(item.id));
        return [...additions, ...prev];
      });
    },
    [handleStartDownload]
  );

  const handleCancelPlaylist = useCallback(async (playlistId: string) => {
    await cancelPlaylist(playlistId);
  }, []);

  const handleRetryDownload = useCallback(
    async (item: DownloadItem) => {
      await removeDownload(item.id);
      setDownloads((prev) => prev.filter((x) => x.id !== item.id));
      setSessionDownloadIds((prev) => prev.filter((x) => x !== item.id));
      if (item.jobKind === "convert") {
        const created = await startConversion({
          sourcePath: item.url,
          mode: item.mode,
          targetFormat: item.format,
          videoQuality: item.mode === "video" ? item.quality || "Originale" : "Originale",
          audioBitrate: item.mode === "audio" ? item.quality || "320 kbps" : settings.defaultAudioBitrate,
          saveNextToSource: Boolean(item.saveNextToSource),
          probed: null,
        });
        setSessionDownloadIds((prev) => (prev.includes(created.id) ? prev : [created.id, ...prev]));
        setDownloads((prev) => (prev.some((x) => x.id === created.id) ? prev : [created, ...prev]));
        return;
      }
      await handleStartDownload({
        url: item.url,
        mode: item.mode,
        format: item.format,
        quality: item.quality,
        fps: item.fps,
        playlistId: item.playlistId ?? null,
        playlistTitle: item.playlistTitle ?? null,
        playlistIndex: item.playlistIndex ?? null,
        playlistTotal: item.playlistTotal ?? null,
        seasonNumber: item.seasonNumber ?? null,
        episodeNumber: item.episodeNumber ?? null,
        serverLabel: item.serverLabel ?? null,
        coflix: item.coflix ?? null,
        probed:
          item.referer || item.customFilename || item.thumbnail || item.coflix
            ? {
                url: item.url,
                title: item.title,
                thumbnail: item.thumbnail,
                meta: item.meta,
                cardColors: item.cardColors,
                availableQualities: [],
                availableFps: [],
                fpsByQuality: {},
                maxQuality: null,
                maxFps: null,
                referer: item.referer ?? null,
                customFilename: item.customFilename ?? null,
              }
            : null,
      });
    },
    [handleStartDownload, settings.defaultAudioBitrate]
  );

  const ingestLocalMediaPaths = useCallback(
    async (rawPaths: string[]) => {
      const uniquePaths = Array.from(
        new Set(rawPaths.map((p) => p.trim()).filter(Boolean))
      );
      if (uniquePaths.length === 0) return;

      setSection("home");
      setConverterProbing(true);
      try {
        const probedList = await probeLocalMedia(uniquePaths);
        setConverterFiles((prev) => {
          const existing = new Set(prev.map((f) => f.path.toLowerCase()));
          const additions = probedList.filter((f) => !existing.has(f.path.toLowerCase()));
          return [...prev, ...additions];
        });
        if (probedList.length < uniquePaths.length) {
          const skipped = uniquePaths.length - probedList.length;
          pushErrorToast(
            tRef.current.toasts.skippedFilesTitle,
            tRef.current.toasts.skippedFilesMsg(skipped)
          );
        }
      } catch (err) {
        pushErrorToast(
          tRef.current.toasts.unsupportedFileTitle,
          err instanceof Error ? err.message : String(err)
        );
      } finally {
        setConverterProbing(false);
      }
    },
    [pushErrorToast]
  );

  const handleBrowseConverterFiles = useCallback(async () => {
    try {
      const tr = tRef.current;
      const paths = await pickLocalMediaFiles(
        tr.dialogs.pickMediaFiles,
        tr.dialogs.mediaFilterName
      );
      if (paths.length > 0) {
        await ingestLocalMediaPaths(paths);
      }
    } catch (err) {
      pushErrorToast(
        tRef.current.toasts.pickErrorTitle,
        err instanceof Error ? err.message : String(err)
      );
    }
  }, [ingestLocalMediaPaths, pushErrorToast]);

  const handleRemoveConverterFile = useCallback((path: string) => {
    setConverterFiles((prev) => prev.filter((f) => f.path !== path));
  }, []);

  const handleClearConverterFiles = useCallback(() => {
    setConverterFiles([]);
  }, []);

  const handleStartConversions = useCallback(
    async (requests: ConversionRequest[]) => {
      if (requests.length === 0) return;
      setConverterSubmitting(true);
      try {
        const createdItems: DownloadItem[] = [];
        for (const req of requests) {
          const created = await startConversion(req);
          createdItems.push(created);
        }
        setSessionDownloadIds((prev) => {
          const existing = new Set(prev);
          const nextIds = createdItems
            .map((item) => item.id)
            .filter((id) => !existing.has(id));
          return [...nextIds, ...prev];
        });
        setDownloads((prev) => {
          const existing = new Set(prev.map((x) => x.id));
          const additions = createdItems.filter((item) => !existing.has(item.id));
          return [...additions, ...prev];
        });
        setConverterFiles([]);
      } catch (err) {
        pushErrorToast(
          tRef.current.toasts.convertErrorTitle,
          err instanceof Error ? err.message : String(err)
        );
      } finally {
        setConverterSubmitting(false);
      }
    },
    [pushErrorToast]
  );

  // Global Tauri native file drag-and-drop (plus HTML5 fallback for browser preview mode)
  useEffect(() => {
    let mounted = true;
    let unlistenNative: (() => void) | null = null;

    if (isTauriRuntime()) {
      subscribeFileDragDrop({
        onEnter: () => {
          if (mounted) setDragActive(true);
        },
        onDrop: (paths) => {
          if (!mounted) return;
          setDragActive(false);
          if (paths.length > 0) {
            ingestLocalMediaPaths(paths);
          }
        },
        onLeave: () => {
          if (mounted) setDragActive(false);
        },
      }).then((fn) => {
        if (!mounted) {
          fn();
          return;
        }
        unlistenNative = fn;
      });
    } else {
      let dragDepth = 0;
      const hasFiles = (e: DragEvent) =>
        Boolean(e.dataTransfer?.types && Array.from(e.dataTransfer.types).includes("Files"));

      const onDragEnter = (e: DragEvent) => {
        if (!hasFiles(e)) return;
        e.preventDefault();
        dragDepth += 1;
        setDragActive(true);
      };
      const onDragOver = (e: DragEvent) => {
        if (!hasFiles(e)) return;
        e.preventDefault();
      };
      const onDragLeave = (e: DragEvent) => {
        if (!hasFiles(e)) return;
        dragDepth = Math.max(0, dragDepth - 1);
        if (dragDepth === 0) setDragActive(false);
      };
      const onDrop = (e: DragEvent) => {
        if (!hasFiles(e)) return;
        e.preventDefault();
        dragDepth = 0;
        setDragActive(false);
        const files = Array.from(e.dataTransfer?.files ?? []);
        if (files.length > 0) {
          ingestLocalMediaPaths(files.map((f) => f.name));
        }
      };

      window.addEventListener("dragenter", onDragEnter);
      window.addEventListener("dragover", onDragOver);
      window.addEventListener("dragleave", onDragLeave);
      window.addEventListener("drop", onDrop);
      unlistenNative = () => {
        window.removeEventListener("dragenter", onDragEnter);
        window.removeEventListener("dragover", onDragOver);
        window.removeEventListener("dragleave", onDragLeave);
        window.removeEventListener("drop", onDrop);
      };
    }

    return () => {
      mounted = false;
      unlistenNative?.();
    };
  }, [ingestLocalMediaPaths]);

  const handleCancelDownload = useCallback(async (id: string) => {
    await cancelDownload(id);
  }, []);

  const handleRemoveDownload = useCallback(async (id: string) => {
    await removeDownload(id);
    setDownloads((prev) => prev.filter((x) => x.id !== id));
    setSessionDownloadIds((prev) => prev.filter((x) => x !== id));
  }, []);

  // Stable reference (never recreated on progress ticks): hides completed cards from Accueil only
  const handleClearSessionCompleted = useCallback(() => {
    const activeIds = new Set(
      downloadsRef.current
        .filter((item) => isActiveStatus(item.status))
        .map((item) => item.id)
    );
    setSessionDownloadIds((prev) => prev.filter((id) => activeIds.has(id)));
  }, []);

  const handleOpenFile = useCallback(
    (path: string) => {
      openMediaFile(path).catch((err) => {
        pushErrorToast(
          tRef.current.toasts.openFileErrorTitle,
          err instanceof Error ? err.message : String(err)
        );
      });
    },
    [pushErrorToast]
  );

  const handleOpenFolder = useCallback(
    (path: string, fallbackDir: string) => {
      revealInFolder(path, fallbackDir).catch((err) => {
        pushErrorToast(
          tRef.current.toasts.openFolderErrorTitle,
          err instanceof Error ? err.message : String(err)
        );
      });
    },
    [pushErrorToast]
  );

  const handleOpenGithub = useCallback(() => {
    openExternalUrl("https://github.com/enzoenbrrr/down-plus").catch(() => {});
  }, []);

  const handleGoHome = useCallback(() => {
    setScrollToUpdatesNonce(0);
    setHeroTitleIndex((prev) => pickRandomHeroTitleIndex(prev, HERO_TITLE_COUNT));
    setSection("home");
  }, []);

  const handleSelectSection = useCallback((nextSection: NavSection) => {
    setScrollToUpdatesNonce(0);
    if (nextSection === "home") {
      setHeroTitleIndex((prev) => pickRandomHeroTitleIndex(prev, HERO_TITLE_COUNT));
    }
    setSection(nextSection);
  }, []);

  const handleOpenUpdates = useCallback(() => {
    setSection("settings");
    setScrollToUpdatesNonce((n) => n + 1);
  }, []);

  const handleConsumeScrollToUpdates = useCallback(() => {
    setScrollToUpdatesNonce(0);
  }, []);

  const handleOpenOutputFolder = useCallback(async () => {
    try {
      await revealInFolder(settings.outputDir, settings.outputDir);
    } catch (err) {
      pushErrorToast(
        tRef.current.toasts.openFolderErrorTitle,
        err instanceof Error ? err.message : String(err)
      );
    }
  }, [settings.outputDir, pushErrorToast]);

  const handleClearCompleted = useCallback(async () => {
    await clearCompletedDownloads();
    setDownloads((prev) =>
      prev.filter((x) =>
        ["queued", "fetching_info", "downloading", "encoding"].includes(x.status)
      )
    );
  }, []);

  const handlePickOutputFolder = useCallback(async () => {
    const chosen = await pickOutputFolder(
      settings.outputDir,
      tRef.current.dialogs.pickOutputFolder
    );
    if (chosen) {
      await handleUpdateSettings({ ...settings, outputDir: chosen });
    }
  }, [settings, handleUpdateSettings]);

  const handleResetOutputFolder = useCallback(async () => {
    const def = await getDefaultDownloadsDir();
    await handleUpdateSettings({ ...settings, outputDir: def });
  }, [settings, handleUpdateSettings]);

  const mergeUpdatedToolStatus = useCallback(
    (fresh: ToolsStatus, updatedKey: "ytdlp" | "ffmpeg" | "jsRuntime"): ToolsStatus => {
      const applyKey = (
        key: "ytdlp" | "ffmpeg" | "jsRuntime",
        prev: ToolsStatus | null
      ) => {
        const nextInfo = fresh[key];
        if (key === updatedKey) {
          return {
            ...nextInfo,
            latestVersion: nextInfo.installed ? nextInfo.version : nextInfo.latestVersion,
            updateAvailable: false,
          };
        }
        const prevInfo = prev?.[key];
        if (prevInfo?.latestVersion) {
          return {
            ...nextInfo,
            latestVersion: prevInfo.latestVersion,
            updateAvailable: prevInfo.updateAvailable,
          };
        }
        return nextInfo;
      };

      setToolsStatus((prev) => ({
        ...fresh,
        ytdlp: applyKey("ytdlp", prev),
        ffmpeg: applyKey("ffmpeg", prev),
        jsRuntime: applyKey("jsRuntime", prev),
      }));
      return fresh;
    },
    []
  );

  const handleCheckAllUpdates = useCallback(async () => {
    setCheckingUpdates(true);
    setCheckingAppUpdate(true);
    setAppUpdateError(null);

    const checkAppPromise = (async () => {
      try {
        const found = await checkForAppUpdate();
        setAppUpdate(found);
        setAppUpdateCheckedOnce(true);
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        setAppUpdateError(
          msg.toLowerCase().includes("404") || msg.toLowerCase().includes("not found")
            ? tRef.current.settings.noPublishedRelease
            : msg
        );
      } finally {
        setCheckingAppUpdate(false);
      }
    })();

    const checkToolsPromise = (async () => {
      try {
        const updated = await checkToolsUpdates();
        setToolsStatus(updated);
      } catch (err) {
        setUpdateLogs((prev) => [
          ...prev,
          {
            tool: "Système",
            line: err instanceof Error ? err.message : String(err),
            done: true,
            success: false,
          },
        ]);
      } finally {
        setCheckingUpdates(false);
      }
    })();

    await Promise.allSettled([checkAppPromise, checkToolsPromise]);
  }, []);

  const handleUpdateYtdlp = useCallback(async () => {
    setUpdatingTool("yt-dlp");
    setUpdateLogs([]);
    try {
      const status = await updateYtdlp();
      mergeUpdatedToolStatus(status, "ytdlp");
    } catch (err) {
      setUpdateLogs((prev) => [
        ...prev,
        {
          tool: "yt-dlp",
          line: err instanceof Error ? err.message : String(err),
          done: true,
          success: false,
        },
      ]);
    } finally {
      setUpdatingTool(null);
    }
  }, [mergeUpdatedToolStatus]);

  const handleUpdateFfmpeg = useCallback(async () => {
    setUpdatingTool("FFmpeg");
    setUpdateLogs([]);
    try {
      const status = await updateFfmpeg();
      mergeUpdatedToolStatus(status, "ffmpeg");
    } catch (err) {
      setUpdateLogs((prev) => [
        ...prev,
        {
          tool: "FFmpeg",
          line: err instanceof Error ? err.message : String(err),
          done: true,
          success: false,
        },
      ]);
    } finally {
      setUpdatingTool(null);
    }
  }, [mergeUpdatedToolStatus]);

  const handleInstallDeno = useCallback(async () => {
    setUpdatingTool("Deno");
    setUpdateLogs([]);
    try {
      const status = await installDeno();
      mergeUpdatedToolStatus(status, "jsRuntime");
    } catch (err) {
      setUpdateLogs((prev) => [
        ...prev,
        {
          tool: "Deno",
          line: err instanceof Error ? err.message : String(err),
          done: true,
          success: false,
        },
      ]);
    } finally {
      setUpdatingTool(null);
    }
  }, [mergeUpdatedToolStatus]);

  const handleInstallAppUpdate = useCallback(async () => {
    if (!appUpdate || installingAppUpdate) return;
    setInstallingAppUpdate(true);
    setAppUpdateError(null);
    setAppUpdateProgress({
      phase: "downloading",
      percent: 0,
      downloadedBytes: 0,
      totalBytes: null,
    });
    try {
      await appUpdate.install((prog) => setAppUpdateProgress(prog));
      if (!isTauriRuntime()) {
        setAppVersion(appUpdate.version);
        setAppUpdate(null);
        setInstallingAppUpdate(false);
        setAppUpdateProgress(null);
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setAppUpdateError(msg);
      setInstallingAppUpdate(false);
    }
  }, [appUpdate, installingAppUpdate]);

  const handleClearYtdlpCache = useCallback(async () => {
    try {
      const msg = await clearYtdlpCache();
      setUpdateLogs((prev) => [
        ...prev,
        { tool: "yt-dlp", line: msg, done: true, success: true },
      ]);
    } catch (err) {
      setUpdateLogs((prev) => [
        ...prev,
        {
          tool: "yt-dlp",
          line: err instanceof Error ? err.message : String(err),
          done: true,
          success: false,
        },
      ]);
    }
  }, []);

  const handleDismissSetup = useCallback(() => {
    if (setupInstalling) return;
    setSetupClosing(true);
    window.setTimeout(() => {
      setSetupDismissed(true);
      setSetupClosing(false);
      setSetupFinished(false);
    }, 480);
  }, [setupInstalling]);

  const handleInstallAllMissing = useCallback(async () => {
    if (!toolsStatus || setupInstalling) return;

    const tasks: Array<{
      name: "yt-dlp" | "FFmpeg" | "Deno";
      run: () => Promise<ToolsStatus>;
    }> = [];
    if (!toolsStatus.ytdlp.installed) {
      tasks.push({ name: "yt-dlp", run: updateYtdlp });
    }
    if (!toolsStatus.ffmpeg.installed) {
      tasks.push({ name: "FFmpeg", run: updateFfmpeg });
    }
    if (!toolsStatus.jsRuntime.installed) {
      tasks.push({ name: "Deno", run: installDeno });
    }
    if (tasks.length === 0) {
      handleDismissSetup();
      return;
    }

    setSetupInstalling(true);
    setSetupError(null);
    setSetupFinished(false);
    setSetupCompletedSteps(0);
    setSetupTotalSteps(tasks.length);
    setUpdateLogs([]);

    let doneCount = 0;
    try {
      for (const task of tasks) {
        setSetupActiveTool(task.name);
        setUpdatingTool(task.name);
        const latestStatus = await task.run();
        setToolsStatus(latestStatus);
        doneCount += 1;
        setSetupCompletedSteps(doneCount);
      }

      setSetupActiveTool(null);
      setSetupFinished(true);
      window.setTimeout(() => {
        setSetupClosing(true);
        window.setTimeout(() => {
          setSetupDismissed(true);
          setSetupClosing(false);
          setSetupFinished(false);
        }, 480);
      }, 1100);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setSetupError(msg);
      setSetupActiveTool(null);
    } finally {
      setSetupInstalling(false);
      setUpdatingTool(null);
    }
  }, [toolsStatus, setupInstalling, handleDismissSetup]);

  const sessionDownloads = useMemo(() => {
    const idSet = new Set(sessionDownloadIds);
    return downloads.filter((item) => idSet.has(item.id));
  }, [downloads, sessionDownloadIds]);

  const hasMissingTool = Boolean(
    toolsStatus &&
      (!toolsStatus.ytdlp.installed ||
        !toolsStatus.ffmpeg.installed ||
        !toolsStatus.jsRuntime.installed)
  );

  const showSetupModal = Boolean(
    toolsStatus && !setupDismissed && (hasMissingTool || setupInstalling || setupFinished)
  );

  const activeReleaseNote = useMemo(
    () => getReleaseNoteForVersion(appVersion),
    [appVersion]
  );

  // Automatically present the "What's New" dialog once for each newly installed version
  // (skipped while the first-launch SetupModal is active; also force-openable via `?demo=whatsnew`).
  useEffect(() => {
    if (!activeReleaseNote || showSetupModal) return;
    const versionKey = normalizeReleaseVersion(activeReleaseNote.version);
    const forceDemo =
      new URLSearchParams(window.location.search).get("demo") === "whatsnew";
    if (forceDemo) {
      if (releaseNotesCheckedVersionRef.current !== "demo") {
        releaseNotesCheckedVersionRef.current = "demo";
        setReleaseNotesOpen(true);
      }
      return;
    }
    if (!toolsStatus) return;
    if (releaseNotesCheckedVersionRef.current === versionKey) return;
    releaseNotesCheckedVersionRef.current = versionKey;

    try {
      const lastSeen = localStorage.getItem("downplus-last-seen-release");
      if (lastSeen !== versionKey) {
        setReleaseNotesOpen(true);
      }
    } catch {
      setReleaseNotesOpen(true);
    }
  }, [activeReleaseNote, showSetupModal, toolsStatus]);

  const handleCloseReleaseNotes = useCallback(() => {
    setReleaseNotesOpen(false);
    if (!activeReleaseNote) return;
    try {
      localStorage.setItem(
        "downplus-last-seen-release",
        normalizeReleaseVersion(activeReleaseNote.version)
      );
    } catch {
      // Ignore storage errors
    }
  }, [activeReleaseNote]);

  const handleOpenReleaseNotes = useCallback(() => {
    if (activeReleaseNote) {
      setReleaseNotesOpen(true);
    }
  }, [activeReleaseNote]);

  const hasToolUpdate = Boolean(
    appUpdate ||
      toolsStatus?.ytdlp.updateAvailable ||
      toolsStatus?.ffmpeg.updateAvailable ||
      toolsStatus?.jsRuntime.updateAvailable ||
      hasMissingTool
  );

  const showGlobalDropOverlay = dragActive && section !== "home";

  return (
    <I18nProvider lang={activeLang}>
      <div className={`kino-shell ${sidebarCollapsed ? "is-sidebar-collapsed" : ""}`}>
        <ErrorToast
          toasts={toasts}
          onDismiss={dismissToast}
          onPause={pauseToast}
          onResume={resumeToast}
        />

        <div
          className={`global-drop-overlay ${showGlobalDropOverlay ? "is-visible" : ""}`}
          aria-hidden={!showGlobalDropOverlay}
        >
          <div className="global-drop-box">
            <span className="converter-drop-icon is-large" aria-hidden="true">
              <UiIcon name="exchange" size={24} />
            </span>
            <p className="global-drop-title">{t.input.dropGlobalTitle}</p>
            <p className="global-drop-sub">MP4 · MKV · MOV · WEBM · MP3 · M4A · FLAC · WAV · OPUS</p>
          </div>
        </div>

      {showSetupModal && toolsStatus && (
        <SetupModal
          toolsStatus={toolsStatus}
          installing={setupInstalling}
          activeTool={setupActiveTool}
          completedSteps={setupCompletedSteps}
          totalSteps={setupTotalSteps}
          latestLog={updateLogs.length > 0 ? updateLogs[updateLogs.length - 1] : null}
          error={setupError}
          finished={setupFinished}
          closing={setupClosing}
          onInstallAll={handleInstallAllMissing}
          onDismiss={handleDismissSetup}
        />
      )}

      {activeReleaseNote && (
        <ReleaseNotesModal
          open={releaseNotesOpen && !showSetupModal}
          entry={activeReleaseNote}
          reducedAnimations={settings.reducedAnimations}
          onClose={handleCloseReleaseNotes}
        />
      )}

      <Sidebar
        activeSection={section}
        onSelectSection={handleSelectSection}
        hasUpdateAvailable={hasToolUpdate}
        onOpenUpdates={handleOpenUpdates}
        collapsed={sidebarCollapsed}
        onToggleCollapse={handleToggleSidebar}
        onOpenGithub={handleOpenGithub}
        onOpenReleaseNotes={handleOpenReleaseNotes}
      />

      <main className="kino-main">
        {section === "home" && (
          <HomeView
            key="view-home"
            downloads={sessionDownloads}
            reducedAnimations={settings.reducedAnimations}
            heroTitleIndex={heroTitleIndex}
            mode={mode}
            quality={quality}
            fps={fps}
            format={format}
            audioBitrate={audioBitrate}
            defaultVideoFormat={settings.defaultVideoFormat}
            defaultAudioFormat={settings.defaultAudioFormat}
            localFiles={converterFiles}
            localProbing={converterProbing}
            localSubmitting={converterSubmitting}
            dragActive={dragActive}
            onBrowseLocalFiles={handleBrowseConverterFiles}
            onRemoveLocalFile={handleRemoveConverterFile}
            onClearLocalFiles={handleClearConverterFiles}
            onStartConversions={handleStartConversions}
            onChangeMode={setMode}
            onChangeQuality={setQuality}
            onChangeFps={setFps}
            onChangeFormat={setFormat}
            onChangeAudioBitrate={setAudioBitrate}
            onStartDownload={handleStartDownload}
            onStartPlaylistDownloads={handleStartPlaylistDownloads}
            onCancelDownload={handleCancelDownload}
            onCancelPlaylist={handleCancelPlaylist}
            onRemoveDownload={handleRemoveDownload}
            onRetryDownload={handleRetryDownload}
            onClearSessionCompleted={handleClearSessionCompleted}
            onOpenFile={handleOpenFile}
            onOpenFolder={handleOpenFolder}
            onNotifyError={pushErrorToast}
          />
        )}

        {section === "history" && (
          <HistoryView
            key="view-history"
            downloads={downloads}
            onCancelDownload={handleCancelDownload}
            onRemoveDownload={handleRemoveDownload}
            onRetryDownload={handleRetryDownload}
            onClearCompleted={handleClearCompleted}
            onOpenFile={handleOpenFile}
            onOpenFolder={handleOpenFolder}
            onGoHome={handleGoHome}
          />
        )}

        {section === "settings" && (
          <SettingsView
            key="view-settings"
            settings={settings}
            toolsStatus={toolsStatus}
            updateLogs={updateLogs}
            checkingAllUpdates={checkingUpdates || checkingAppUpdate}
            updatingTool={updatingTool}
            onUpdateSettings={handleUpdateSettings}
            onPickOutputFolder={handlePickOutputFolder}
            onResetOutputFolder={handleResetOutputFolder}
            onOpenOutputFolder={handleOpenOutputFolder}
            onCheckAllUpdates={handleCheckAllUpdates}
            onUpdateYtdlp={handleUpdateYtdlp}
            onUpdateFfmpeg={handleUpdateFfmpeg}
            onInstallDeno={handleInstallDeno}
            onClearYtdlpCache={handleClearYtdlpCache}
            appVersion={appVersion}
            appUpdate={appUpdate}
            appUpdateCheckedOnce={appUpdateCheckedOnce}
            installingAppUpdate={installingAppUpdate}
            appUpdateProgress={appUpdateProgress}
            appUpdateError={appUpdateError}
            onInstallAppUpdate={handleInstallAppUpdate}
            scrollToUpdatesNonce={scrollToUpdatesNonce}
            onConsumeScrollToUpdates={handleConsumeScrollToUpdates}
          />
        )}
      </main>
      </div>
    </I18nProvider>
  );
}

export default App;
