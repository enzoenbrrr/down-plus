import {
  memo,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type FormEvent,
  type KeyboardEvent,
  type MouseEvent,
} from "react";
import { getInitialLanguage, useI18n } from "../i18n";
import { TRANSLATIONS, type Translations } from "../i18n/translations";
import {
  AUDIO_BITRATES,
  AUDIO_FORMATS,
  CONVERTER_VIDEO_QUALITIES,
  VIDEO_FORMATS,
  VIDEO_FPS_OPTIONS,
  VIDEO_QUALITIES,
  isAudioFormat,
  type AppLanguage,
  type CoflixEpisode,
  type CoflixMediaData,
  type CoflixServer,
  type ConversionRequest,
  type DownloadRequest,
  type LocalMediaInfo,
  type MediaMode,
  type PlaylistMediaData,
  type PlaylistVideoItem,
  type ProbePartial,
  type ProbedEpisode,
  type ProbedMedia,
} from "../types/kino";
import {
  formatDuration,
  formatFileSize,
  formatFpsLabel,
  formatQualityLabel,
} from "../utils/formatters";
import {
  coflixLoadSeasonServers,
  coflixResolveEpisodeServers,
  isTauriRuntime,
  probeMedia,
  subscribeCoflixEpisodeServers,
  subscribeProbeEpisodeMeta,
  subscribeProbePartial,
} from "../utils/tauriBridge";
import { Liquid } from "liquid-gooey";
import {
  CoflixPanel,
  formatCoflixServerLabel,
  formatSeasonEpisodeCode,
  makeCoflixEpisodeKey,
  pickDefaultCoflixServer,
} from "./CoflixPanel";
import { LiquidGlassGroup } from "./LiquidGlassGroup";
import { SourceBadge } from "./SourceBadge";
import { UiIcon } from "./UiIcon";
import { YoutubePlaylistPanel } from "./YoutubePlaylistPanel";

interface InputBarProps {
  mode: MediaMode;
  quality: string;
  fps: string;
  format: string;
  audioBitrate: string;
  defaultVideoFormat: string;
  defaultAudioFormat: string;
  localFiles: LocalMediaInfo[];
  localProbing: boolean;
  localSubmitting: boolean;
  dragActive: boolean;
  onBrowseLocalFiles: () => void;
  onRemoveLocalFile: (path: string) => void;
  onClearLocalFiles: () => void;
  onSubmitConversions: (requests: ConversionRequest[]) => Promise<void>;
  onChangeMode: (mode: MediaMode) => void;
  onChangeQuality: (quality: string) => void;
  onChangeFps: (fps: string) => void;
  onChangeFormat: (format: string) => void;
  onChangeAudioBitrate: (bitrate: string) => void;
  onSubmit: (request: DownloadRequest) => Promise<void>;
  onSubmitPlaylist: (
    requests: DownloadRequest[],
    playlistTitle?: string | null
  ) => Promise<void>;
  onError: (title: string, message: string) => void;
}

const QUALITY_RANK: Record<string, number> = {
  "8K": 4320,
  "4K": 2160,
  "2K": 1440,
  HD: 1080,
  "720P": 720,
  "480P": 480,
  "360P": 360,
  "240P": 240,
};

function getQualityRank(label: string): number {
  return QUALITY_RANK[label.toUpperCase()] ?? 0;
}

function getFpsRank(label: string): number {
  const m = label.match(/^(\d+)/);
  return m ? Number(m[1]) : 0;
}

/** Returns ONLY the native qualities actually offered by the stream, sorted highest first. */
function getNativeQualities(detected: string[] | null | undefined): string[] | null {
  if (!detected || detected.length === 0) return null;
  return Array.from(new Set(detected)).sort((a, b) => getQualityRank(b) - getQualityRank(a));
}

/** Returns ONLY the native framerates actually offered by the stream, sorted highest first. */
function getNativeFps(
  detectedForQuality: string[] | null | undefined,
  allDetectedFps: string[] | null | undefined
): string[] | null {
  const pool =
    detectedForQuality && detectedForQuality.length > 0
      ? detectedForQuality
      : allDetectedFps && allDetectedFps.length > 0
        ? allDetectedFps
        : null;
  if (!pool) return null;
  return Array.from(new Set(pool)).sort((a, b) => getFpsRank(b) - getFpsRank(a));
}

function cleanUrl(raw: string): string {
  return raw
    .trim()
    .replace(/^["']+|["']+$/g, "")
    .replace(/\\\//g, "/")
    .trim();
}

function isValidProbeableUrl(raw: string): boolean {
  const cleaned = cleanUrl(raw);
  if (!cleaned.startsWith("http://") && !cleaned.startsWith("https://")) {
    return false;
  }
  try {
    const parsed = new URL(cleaned);
    return parsed.hostname.includes(".") && parsed.hostname.length >= 4;
  } catch {
    return false;
  }
}

function pickClosestOption(
  current: string,
  available: string[],
  rankFn: (val: string) => number
): string {
  if (available.length === 0) return current;
  const upper = current.toUpperCase();
  if (upper === "MAX" || upper === "AUTO") return "Max";
  if (available.includes(current)) return current;
  const targetRank = rankFn(current);
  const lowerOrEqual = available.find((opt) => rankFn(opt) <= targetRank);
  return lowerOrEqual ?? available[0];
}

function pickSmartDefaultConversionFormat(
  files: LocalMediaInfo[],
  defaultVideoFormat: string,
  defaultAudioFormat: string
): string {
  if (files.length === 0) return defaultVideoFormat || "MP4";
  const hasAnyVideo = files.some((f) => f.hasVideo);
  const firstExt = files[0].sourceExt.toUpperCase();

  if (!hasAnyVideo) {
    if (firstExt !== defaultAudioFormat.toUpperCase()) {
      return defaultAudioFormat.toUpperCase();
    }
    return firstExt === "MP3" ? "WAV" : "MP3";
  }

  if (firstExt === defaultVideoFormat.toUpperCase()) {
    return defaultAudioFormat.toUpperCase() || "MP3";
  }
  return defaultVideoFormat.toUpperCase() || "MP4";
}

function formatConvQualityLabel(q: string, t: Translations): string {
  if (q === "Originale") return t.input.originalFastLabel;
  if (q === "HD") return t.input.hdLabel;
  return q;
}

function buildLocalFileMetaParts(
  file: LocalMediaInfo,
  lang: AppLanguage
): {
  duration: string | null;
  detail: string;
} {
  const parts: string[] = [file.sourceExt];
  if (file.hasVideo && file.height) {
    parts.push(`${file.height}p`);
  }
  const size = formatFileSize(file.fileSize, lang);
  if (size) parts.push(size);
  return {
    duration: formatDuration(file.durationSecs, lang),
    detail: parts.join(" · "),
  };
}

interface LinkErrorInfo {
  url: string;
  title: string;
  message: string;
  raw: string;
}

function humanizeLinkError(
  rawInput: string,
  t: Translations
): { title: string; message: string; raw: string } {
  const raw = rawInput.trim();
  const lower = raw.toLowerCase();

  if (lower.includes("403") || lower.includes("forbidden")) {
    return {
      title: t.linkErrors.forbiddenTitle,
      message: t.linkErrors.forbiddenMsg,
      raw,
    };
  }
  if (
    lower.includes("private") ||
    lower.includes("sign in") ||
    lower.includes("login required") ||
    lower.includes("confirm your age") ||
    lower.includes("members-only") ||
    lower.includes("cookies")
  ) {
    return {
      title: t.linkErrors.privateTitle,
      message: t.linkErrors.privateMsg,
      raw,
    };
  }
  if (
    lower.includes("404") ||
    lower.includes("unavailable") ||
    lower.includes("does not exist") ||
    lower.includes("not found") ||
    lower.includes("removed") ||
    lower.includes("deleted") ||
    lower.includes("introuvable")
  ) {
    return {
      title: t.linkErrors.notFoundTitle,
      message: t.linkErrors.notFoundMsg,
      raw,
    };
  }
  if (
    lower.includes("unsupported url") ||
    lower.includes("no video formats") ||
    lower.includes("non pris en charge")
  ) {
    return {
      title: t.linkErrors.unsupportedTitle,
      message: t.linkErrors.unsupportedMsg,
      raw,
    };
  }
  if (
    lower.includes("timeout") ||
    lower.includes("timed out") ||
    lower.includes("failed to resolve") ||
    lower.includes("connection") ||
    lower.includes("network") ||
    lower.includes("getaddrinfo") ||
    lower.includes("délai")
  ) {
    return {
      title: t.linkErrors.networkTitle,
      message: t.linkErrors.networkMsg,
      raw,
    };
  }
  if (lower.includes("yt-dlp") && (lower.includes("introuvable") || lower.includes("not found"))) {
    return {
      title: t.linkErrors.ytdlpMissingTitle,
      message: t.linkErrors.ytdlpMissingMsg,
      raw,
    };
  }

  // Strip raw yt-dlp technical prefixes like "ERROR: [youtube] id: ..."
  const cleaned = raw
    .replace(/^ERROR:\s*/i, "")
    .replace(/^\[[^\]]+\]\s*[^:]+:\s*/i, "")
    .replace(/\s+/g, " ")
    .trim();

  const shortMsg =
    cleaned.length > 110
      ? `${cleaned.slice(0, 107).trimEnd()}…`
      : cleaned || t.linkErrors.genericFallback;

  return {
    title: t.linkErrors.genericTitle,
    message: shortMsg,
    raw,
  };
}

function formatEpisodeBadge(num: string): string {
  const trimmed = num.trim();
  const digits = trimmed.replace(/^(?:ep\.?|e)\s*/i, "");
  if (/^\d+$/.test(digits)) {
    return `EP${digits.padStart(2, "0")}`;
  }
  return trimmed.toUpperCase() || "EP";
}

interface UrlPreviewSnapshot {
  url: string;
  probing: boolean;
  title: string | null;
  thumbnail: string | null;
  uploader: string | null;
  durationSecs: number | null;
  releaseYear: string | null;
  extractor: string | null;
  aspectRatio: number | null;
  referer: string | null;
  episodes: ProbedEpisode[];
  coflix: CoflixMediaData | null;
  playlist: PlaylistMediaData | null;
}

function getInitialBrowserDemoPreview(): {
  url: string;
  probing: boolean;
  partial: ProbePartial | null;
  probed: ProbedMedia | null;
  error: LinkErrorInfo | null;
} | null {
  if (isTauriRuntime()) return null;
  const params = new URLSearchParams(window.location.search);
  const demo = params.get("demo");
  if (demo === "probing") {
    const demoUrl = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
    return {
      url: demoUrl,
      probing: true,
      partial: null,
      probed: null,
      error: null,
    };
  }
  if (demo === "probing-partial") {
    const demoUrl = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
    return {
      url: demoUrl,
      probing: true,
      partial: {
        url: demoUrl,
        title: "Big Buck Bunny 60fps 4K — Official Blender Open Movie",
        uploader: "Blender Foundation",
        extractor: "YouTube",
        aspectRatio: 16 / 9,
      },
      probed: null,
      error: null,
    };
  }
  if (demo === "error") {
    const tr = TRANSLATIONS[getInitialLanguage()];
    const badUrl = "https://www.youtube.com/watch?v=invalide123";
    return {
      url: badUrl,
      probing: false,
      partial: null,
      probed: null,
      error: {
        url: badUrl,
        title: tr.linkErrors.notFoundTitle,
        message: tr.linkErrors.notFoundMsg,
        raw: "ERROR: [youtube] invalide123: Video unavailable",
      },
    };
  }
  if (demo === "preview-1080p50") {
    const demoUrl = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
    return {
      url: demoUrl,
      probing: false,
      partial: null,
      error: null,
      probed: {
        url: demoUrl,
        title: "Broadcast Replay — 1080p 50fps Only Source",
        thumbnail: null,
        meta: {
          uploader: "Live Sports",
          viewCount: 92_000,
          likeCount: 4_100,
          durationSecs: 634,
          releaseYear: "2026",
          genre: null,
          extractor: "Youtube",
          aspectRatio: 16 / 9,
        },
        cardColors: null,
        availableQualities: ["HD"],
        availableFps: ["50 IPS"],
        fpsByQuality: { HD: ["50 IPS"] },
        maxQuality: "HD",
        maxFps: "50 IPS",
        videoSizes: {
          Max: 165_000_000,
          "HD|50 IPS": 165_000_000,
          HD: 165_000_000,
        },
        audioSizes: {
          "320 kbps": 25_360_000,
          default: 10_144_000,
        },
      },
    };
  }
  if (demo === "series") {
    const demoUrl = "https://edmovo.com/0ec8355/b/edmovo/16941897";
    return {
      url: demoUrl,
      probing: false,
      partial: null,
      error: null,
      probed: {
        url: demoUrl,
        title: "Stranger Things — Saison 5",
        thumbnail: null,
        meta: {
          uploader: null,
          viewCount: null,
          likeCount: null,
          durationSecs: 3180,
          releaseYear: "2026",
          genre: "Science-Fiction",
          extractor: "Sharecloudy",
          aspectRatio: 2 / 3,
        },
        cardColors: null,
        availableQualities: ["HD"],
        availableFps: ["24 IPS"],
        fpsByQuality: { HD: ["24 IPS"] },
        maxQuality: "HD",
        maxFps: "24 IPS",
        videoSizes: { Max: 685_000_000, HD: 685_000_000, "HD|24 IPS": 685_000_000 },
        audioSizes: { default: 32_000_000 },
        referer: "https://sharecloudy.com/",
        customFilename: "Stranger Things — Saison 5",
        episodes: [
          { number: "1", label: "Chapitre Un : La Mission", lecteurId: "demo-ep-1", iframeUrl: "https://sharecloudy.com/iframe/demo-ep-1", durationSecs: 2958, estimatedBytes: 642_400_000, metaProbed: true },
          { number: "2", label: "", lecteurId: "demo-ep-2", iframeUrl: "https://sharecloudy.com/iframe/demo-ep-2", durationSecs: 3245, estimatedBytes: 718_900_000, metaProbed: true },
          { number: "3", label: "", lecteurId: "demo-ep-3", iframeUrl: "https://sharecloudy.com/iframe/demo-ep-3", durationSecs: 2802, estimatedBytes: 598_100_000, metaProbed: true },
          { number: "4", label: "", lecteurId: "demo-ep-4", iframeUrl: "https://sharecloudy.com/iframe/demo-ep-4", durationSecs: 3720, estimatedBytes: 834_500_000, metaProbed: true },
          { number: "5", label: "", lecteurId: "demo-ep-5", iframeUrl: "https://sharecloudy.com/iframe/demo-ep-5", durationSecs: 3090, estimatedBytes: 675_200_000, metaProbed: true },
          { number: "6", label: "", lecteurId: "demo-ep-6", iframeUrl: "https://sharecloudy.com/iframe/demo-ep-6", durationSecs: 2910, estimatedBytes: 631_000_000, metaProbed: true },
          { number: "7", label: "", lecteurId: "demo-ep-7", iframeUrl: "https://sharecloudy.com/iframe/demo-ep-7", durationSecs: 3480, estimatedBytes: 769_400_000, metaProbed: true },
          { number: "8", label: "", lecteurId: "demo-ep-8", iframeUrl: "https://sharecloudy.com/iframe/demo-ep-8", durationSecs: 4512, estimatedBytes: 1_048_000_000, metaProbed: true },
        ],
      },
    };
  }
  if (demo !== "preview") return null;
  const demoUrl = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
  return {
    url: demoUrl,
    probing: false,
    partial: null,
    error: null,
    probed: {
      url: demoUrl,
      title: "Big Buck Bunny 60fps 4K — Official Blender Open Movie",
      thumbnail: null,
      meta: {
        uploader: "Blender Foundation",
        viewCount: 18_400_000,
        likeCount: 340_000,
        durationSecs: 634,
        releaseYear: "2026",
        genre: null,
        extractor: "Youtube",
        aspectRatio: 16 / 9,
      },
      cardColors: null,
      availableQualities: ["4K", "2K", "HD", "720p", "480p"],
      availableFps: ["60 IPS", "30 IPS"],
      fpsByQuality: { "4K": ["60 IPS", "30 IPS"], "2K": ["60 IPS", "30 IPS"] },
      maxQuality: "4K",
      maxFps: "60 IPS",
      videoSizes: {
        Max: 618_400_000,
        "4K|60 IPS": 618_400_000,
        "4K|30 IPS": 425_000_000,
        "4K": 618_400_000,
        "2K|60 IPS": 312_000_000,
        "2K|30 IPS": 218_000_000,
        "2K": 312_000_000,
        HD: 148_500_000,
        "720p": 76_200_000,
        "480p": 41_800_000,
      },
      audioSizes: {
        "320 kbps": 25_360_000,
        "256 kbps": 20_288_000,
        "192 kbps": 15_216_000,
        "128 kbps": 10_144_000,
        FLAC: 75_287_500,
        WAV: 111_837_600,
        default: 10_144_000,
      },
    },
  };
}

function resolvePreviewEstimatedBytes(
  probed: ProbedMedia | null,
  mode: MediaMode,
  activeQuality: string,
  activeFps: string,
  format: string,
  audioBitrate: string
): number | null {
  if (!probed) return null;
  if (mode === "audio") {
    const aSizes = probed.audioSizes;
    if (!aSizes) return null;
    const fmtUpper = format.toUpperCase();
    if (fmtUpper === "WAV" || fmtUpper === "FLAC") {
      if (aSizes[fmtUpper]) return aSizes[fmtUpper];
    }
    return aSizes[audioBitrate] ?? aSizes.default ?? null;
  }

  const vSizes = probed.videoSizes;
  if (!vSizes) return null;

  const effQ = activeQuality === "Max" ? probed.maxQuality : activeQuality;
  const effF =
    activeFps === "Max"
      ? (effQ && probed.fpsByQuality[effQ]?.[0]) || probed.maxFps
      : activeFps;

  if (effQ && effF && vSizes[`${effQ}|${effF}`]) {
    return vSizes[`${effQ}|${effF}`];
  }
  if (effQ && vSizes[effQ]) {
    // If the user picked a lower FPS than native at this same resolution, adjust estimate gently
    const nativeMaxF =
      getFpsRank((probed.fpsByQuality[effQ]?.[0] ?? probed.maxFps) || "") || 30;
    const chosenF = getFpsRank(effF || "") || nativeMaxF;
    if (chosenF < nativeMaxF && nativeMaxF > 0) {
      const audioEst = probed.audioSizes?.default ?? 0;
      const videoPart = Math.max(0, vSizes[effQ] - audioEst);
      const fpsFactor = 0.65 + 0.35 * (chosenF / nativeMaxF);
      return Math.round(videoPart * fpsFactor + audioEst);
    }
    return vSizes[effQ];
  }

  // Fallback for downscaled lower qualities (e.g. 720p / 480p on a 1080p-only source)
  const baseBytes = vSizes.Max;
  const maxQ = probed.maxQuality;
  if (baseBytes && effQ && maxQ) {
    const baseH = getQualityRank(maxQ);
    const targetH = getQualityRank(effQ);
    if (baseH > 0 && targetH > 0 && targetH < baseH) {
      const audioEst = probed.audioSizes?.default ?? 0;
      const videoPart = Math.max(0, baseBytes - audioEst);
      const resFactor = Math.pow(targetH / baseH, 1.35);
      const nativeMaxF = getFpsRank(probed.maxFps || "") || 30;
      const chosenF = getFpsRank(effF || "") || nativeMaxF;
      const fpsFactor =
        chosenF < nativeMaxF && nativeMaxF > 0 ? 0.65 + 0.35 * (chosenF / nativeMaxF) : 1;
      return Math.round(videoPart * resFactor * fpsFactor + audioEst);
    }
  }
  return baseBytes ?? null;
}

function resolveEpisodeEstimatedBytes(
  ep: ProbedEpisode,
  probed: ProbedMedia | null,
  mode: MediaMode,
  activeQuality: string,
  activeFps: string,
  format: string,
  audioBitrate: string
): number | null {
  if (mode === "audio") {
    const dur = ep.durationSecs;
    if (!dur || !Number.isFinite(dur) || dur <= 0) return null;
    const fmtUpper = format.toUpperCase();
    if (fmtUpper === "WAV") return Math.round((dur * 1_411_200) / 8);
    if (fmtUpper === "FLAC") return Math.round((dur * 950_000) / 8);
    const kbpsMatch = audioBitrate.match(/(\d+)/);
    const kbps = kbpsMatch ? Number(kbpsMatch[1]) : 192;
    return Math.round((dur * kbps * 1000) / 8);
  }

  const baseBytes = ep.estimatedBytes;
  if (!baseBytes || !Number.isFinite(baseBytes) || baseBytes <= 0) return null;

  const maxQ = probed?.maxQuality;
  const effQ = activeQuality === "Max" ? maxQ : activeQuality;
  const effF =
    activeFps === "Max"
      ? (effQ && probed?.fpsByQuality[effQ]?.[0]) || probed?.maxFps
      : activeFps;

  const baseH = maxQ ? getQualityRank(maxQ) : 0;
  const targetH = effQ ? getQualityRank(effQ) : 0;
  const resFactor = baseH > 0 && targetH > 0 && targetH < baseH ? Math.pow(targetH / baseH, 1.35) : 1;

  const nativeMaxF = getFpsRank(probed?.maxFps || "") || 30;
  const chosenF = getFpsRank(effF || "") || nativeMaxF;
  const fpsFactor = chosenF < nativeMaxF && nativeMaxF > 0 ? 0.65 + 0.35 * (chosenF / nativeMaxF) : 1;

  if (resFactor === 1 && fpsFactor === 1) return baseBytes;
  const audioEst = ep.durationSecs ? Math.round((ep.durationSecs * 128_000) / 8) : 0;
  const videoPart = Math.max(0, baseBytes - audioEst);
  return Math.round(videoPart * resFactor * fpsFactor + audioEst);
}

const recentProbeCache = new Map<string, { data: ProbedMedia; cachedAt: number }>();

export const InputBar = memo(function InputBar({
  mode,
  quality,
  fps,
  format,
  audioBitrate,
  defaultVideoFormat,
  defaultAudioFormat,
  localFiles,
  localProbing,
  localSubmitting,
  dragActive,
  onBrowseLocalFiles,
  onRemoveLocalFile,
  onClearLocalFiles,
  onSubmitConversions,
  onChangeMode,
  onChangeQuality,
  onChangeFps,
  onChangeFormat,
  onChangeAudioBitrate,
  onSubmit,
  onSubmitPlaylist,
  onError,
}: InputBarProps) {
  const { lang, t } = useI18n();
  const demoInit = useRef(getInitialBrowserDemoPreview());
  const [url, setUrl] = useState(() => demoInit.current?.url ?? "");
  const [probing, setProbing] = useState(() => demoInit.current?.probing ?? false);
  const [probingUrl, setProbingUrl] = useState<string | null>(() =>
    demoInit.current?.probing ? demoInit.current.url : null
  );
  const [partialProbe, setPartialProbe] = useState<ProbePartial | null>(
    () => demoInit.current?.partial ?? null
  );
  const [submitting, setSubmitting] = useState(false);
  const [probed, setProbed] = useState<ProbedMedia | null>(() => demoInit.current?.probed ?? null);
  const [displayUrlPreview, setDisplayUrlPreview] = useState<UrlPreviewSnapshot | null>(() => {
    const init = demoInit.current;
    if (!init) return null;
    if (init.probed) {
      return {
        url: init.probed.url,
        probing: false,
        title: init.probed.title,
        thumbnail: init.probed.thumbnail,
        uploader: init.probed.meta.uploader,
        durationSecs: init.probed.meta.durationSecs,
        releaseYear: init.probed.meta.releaseYear,
        extractor: init.probed.meta.extractor,
        aspectRatio: init.probed.meta.aspectRatio,
        referer: init.probed.referer ?? null,
        episodes: init.probed.episodes ?? [],
        coflix: init.probed.coflix ?? null,
        playlist: init.probed.playlist ?? null,
      };
    }
    if (init.probing) {
      return {
        url: init.url,
        probing: true,
        title: init.partial?.title ?? null,
        thumbnail: init.partial?.thumbnail ?? null,
        uploader: init.partial?.uploader ?? null,
        durationSecs: init.partial?.durationSecs ?? null,
        releaseYear: init.partial?.releaseYear ?? null,
        extractor: init.partial?.extractor ?? null,
        aspectRatio: init.partial?.aspectRatio ?? null,
        referer: init.partial?.referer ?? null,
        episodes: [],
        coflix: null,
        playlist: null,
      };
    }
    return null;
  });
  const [probeError, setProbeError] = useState<LinkErrorInfo | null>(
    () => demoInit.current?.error ?? null
  );
  const [displayError, setDisplayError] = useState<LinkErrorInfo | null>(
    () => demoInit.current?.error ?? null
  );
  const [displayLocalFiles, setDisplayLocalFiles] = useState<LocalMediaInfo[]>(localFiles);
  const [loadedThumbUrl, setLoadedThumbUrl] = useState<string | null>(null);
  const [failedThumbUrl, setFailedThumbUrl] = useState<string | null>(null);
  const [selectedEpisodeIds, setSelectedEpisodeIds] = useState<Set<string>>(
    () => new Set((demoInit.current?.probed?.episodes ?? []).map((ep) => ep.lecteurId))
  );

  // Coflix native movie & multi-season series state
  const [coflixActiveSeason, setCoflixActiveSeason] = useState<number>(1);
  const [coflixSelectedKeys, setCoflixSelectedKeys] = useState<Set<string>>(() => new Set());
  const [coflixServerOverrides, setCoflixServerOverrides] = useState<Record<string, CoflixServer>>(
    {}
  );
  const [coflixPrefLang, setCoflixPrefLang] = useState<string | null>(null);
  const [coflixPrefHost, setCoflixPrefHost] = useState<string | null>(null);
  const [coflixResolvingEpKey, setCoflixResolvingEpKey] = useState<string | null>(null);
  const [coflixMovieServerIdx, setCoflixMovieServerIdx] = useState<number | null>(null);

  // YouTube playlist / Mix video selection state
  const [ytPlaylistSelectedIds, setYtPlaylistSelectedIds] = useState<Set<string>>(
    () => new Set((demoInit.current?.probed?.playlist?.items ?? []).map((it) => it.id))
  );

  const [inputFocused, setInputFocused] = useState(false);

  const [activeQuality, setActiveQuality] = useState<string>(quality);
  const [activeFps, setActiveFps] = useState<string>(fps);

  // Local media conversion options (shown inside the exact same bottom popover bar)
  const [convFormat, setConvFormat] = useState<string>(defaultVideoFormat || "MP4");
  const [convVideoQuality, setConvVideoQuality] = useState<string>("Originale");
  const [convAudioBitrate, setConvAudioBitrate] = useState<string>(audioBitrate || "320 kbps");
  const [convSaveNextToSource, setConvSaveNextToSource] = useState<boolean>(false);
  const [userPickedConvFormat, setUserPickedConvFormat] = useState<boolean>(false);

  const inputRef = useRef<HTMLInputElement>(null);
  const previewImgRef = useRef<HTMLImageElement | null>(null);
  const probeSeqRef = useRef(0);
  const debounceTimerRef = useRef<number | null>(null);
  const lastProbedUrlRef = useRef<string | null>(demoInit.current?.url ?? null);
  const probedInputUrlRef = useRef<string | null>(
    demoInit.current?.probed ? demoInit.current.url : null
  );
  const inFlightRef = useRef<{ url: string; promise: Promise<ProbedMedia> } | null>(null);

  // Subscribe to progressive partial metadata events while a URL probe is in flight
  useEffect(() => {
    let mounted = true;
    let cleanup: (() => void) | null = null;
    subscribeProbePartial((ev) => {
      if (!mounted) return;
      if (!lastProbedUrlRef.current || ev.url !== lastProbedUrlRef.current) return;
      setPartialProbe((prev) => {
        if (!prev || prev.url !== ev.url) return ev;
        return {
          url: ev.url,
          title: ev.title ?? prev.title,
          thumbnail: ev.thumbnail ?? prev.thumbnail,
          uploader: ev.uploader ?? prev.uploader,
          durationSecs: ev.durationSecs ?? prev.durationSecs,
          releaseYear: ev.releaseYear ?? prev.releaseYear,
          extractor: ev.extractor ?? prev.extractor,
          aspectRatio: ev.aspectRatio ?? prev.aspectRatio,
          referer: ev.referer ?? prev.referer,
        };
      });
    }).then((fn) => {
      if (!mounted) {
        fn();
        return;
      }
      cleanup = fn;
    });
    return () => {
      mounted = false;
      cleanup?.();
    };
  }, []);

  // Subscribe to progressive per-episode duration & size events for Sharecloudy series
  useEffect(() => {
    let mounted = true;
    let cleanup: (() => void) | null = null;
    subscribeProbeEpisodeMeta((ev) => {
      if (!mounted) return;
      const patchEpisodes = (list?: ProbedEpisode[]) => {
        if (!list || list.length === 0) return list;
        let changed = false;
        const next = list.map((ep) => {
          if (ep.lecteurId !== ev.lecteurId) return ep;
          changed = true;
          return {
            ...ep,
            durationSecs: ev.durationSecs ?? ep.durationSecs ?? null,
            estimatedBytes: ev.estimatedBytes ?? ep.estimatedBytes ?? null,
            streamUrl: ev.streamUrl ?? ep.streamUrl ?? null,
            metaProbed: ev.done || ep.metaProbed,
          };
        });
        return changed ? next : list;
      };

      const cached = recentProbeCache.get(ev.url);
      if (cached && cached.data.episodes?.length) {
        const updatedEps = patchEpisodes(cached.data.episodes);
        if (updatedEps && updatedEps !== cached.data.episodes) {
          recentProbeCache.set(ev.url, {
            data: { ...cached.data, episodes: updatedEps },
            cachedAt: cached.cachedAt,
          });
        }
      }

      setProbed((prev) => {
        if (!prev || prev.url !== ev.url || !prev.episodes?.length) return prev;
        const updatedEps = patchEpisodes(prev.episodes);
        if (!updatedEps || updatedEps === prev.episodes) return prev;
        return { ...prev, episodes: updatedEps };
      });
    }).then((fn) => {
      if (!mounted) {
        fn();
        return;
      }
      cleanup = fn;
    });
    return () => {
      mounted = false;
      cleanup?.();
    };
  }, []);

  // Subscribe to progressive per-episode server lists for Coflix series
  useEffect(() => {
    let mounted = true;
    let cleanup: (() => void) | null = null;
    subscribeCoflixEpisodeServers((ev) => {
      if (!mounted) return;
      const patchCoflix = (cf?: CoflixMediaData | null): CoflixMediaData | null | undefined => {
        if (!cf || !cf.seasons.length) return cf;
        let changed = false;
        const nextSeasons = cf.seasons.map((s) => {
          if (s.number !== ev.season) return s;
          let sChanged = false;
          const nextEps = s.episodes.map((ep) => {
            if (ep.number !== ev.episode) return ep;
            sChanged = true;
            changed = true;
            return {
              ...ep,
              episodeId: ev.episodeId > 0 ? ev.episodeId : ep.episodeId,
              servers: ev.servers,
              serversLoaded: true,
              resolveError: ev.error ?? null,
            };
          });
          return sChanged ? { ...s, idsLoaded: true, episodes: nextEps } : s;
        });
        return changed ? { ...cf, seasons: nextSeasons } : cf;
      };

      const cached = recentProbeCache.get(ev.url);
      if (cached?.data.coflix) {
        const patched = patchCoflix(cached.data.coflix);
        if (patched && patched !== cached.data.coflix) {
          recentProbeCache.set(ev.url, {
            data: { ...cached.data, coflix: patched },
            cachedAt: cached.cachedAt,
          });
        }
      }

      setProbed((prev) => {
        if (!prev || prev.url !== ev.url || !prev.coflix) return prev;
        const patched = patchCoflix(prev.coflix);
        if (!patched || patched === prev.coflix) return prev;
        return { ...prev, coflix: patched };
      });
    }).then((fn) => {
      if (!mounted) {
        fn();
        return;
      }
      cleanup = fn;
    });
    return () => {
      mounted = false;
      cleanup?.();
    };
  }, []);

  const uid = useId().replace(/:/g, "");
  const qualityPopId = `pop-q-${uid}`;
  const fpsPopId = `pop-f-${uid}`;
  const formatPopId = `pop-fmt-${uid}`;
  const destPopId = `pop-dest-${uid}`;

  const isLocalMode = localFiles.length > 0;
  const hasAnyLocalVideo = useMemo(() => localFiles.some((f) => f.hasVideo), [localFiles]);

  useEffect(() => {
    if (!probed) {
      setActiveQuality(quality);
    }
  }, [quality, probed]);

  useEffect(() => {
    if (!probed) {
      setActiveFps(fps);
    }
  }, [fps, probed]);

  useEffect(() => {
    setConvAudioBitrate(audioBitrate || "320 kbps");
  }, [audioBitrate]);

  // Clear URL state when local files are dropped/picked so both modes stay cleanly exclusive
  useEffect(() => {
    if (localFiles.length > 0) {
      setDisplayLocalFiles(localFiles);
      setFailedThumbUrl(null);
      if (debounceTimerRef.current) {
        window.clearTimeout(debounceTimerRef.current);
        debounceTimerRef.current = null;
      }
      probeSeqRef.current++;
      lastProbedUrlRef.current = null;
      probedInputUrlRef.current = null;
      inFlightRef.current = null;
      setProbing(false);
      setProbingUrl(null);
      setPartialProbe(null);
      setProbed(null);
      setProbeError(null);
      setUrl("");

      if (!userPickedConvFormat) {
        setConvFormat(
          pickSmartDefaultConversionFormat(localFiles, defaultVideoFormat, defaultAudioFormat)
        );
      } else if (!hasAnyLocalVideo && !isAudioFormat(convFormat)) {
        setConvFormat(
          pickSmartDefaultConversionFormat(localFiles, defaultVideoFormat, defaultAudioFormat)
        );
      }
    } else {
      setUserPickedConvFormat(false);
    }
  }, [
    localFiles,
    hasAnyLocalVideo,
    userPickedConvFormat,
    convFormat,
    defaultVideoFormat,
    defaultAudioFormat,
  ]);

  const trimmed = cleanUrl(url);
  const isLosslessAudio = format === "WAV" || format === "FLAC";
  const convTargetIsAudio = isAudioFormat(convFormat);
  const convIsLosslessAudio = convFormat === "WAV" || convFormat === "FLAC";

  const probedEpisodes = probed?.episodes ?? [];
  const probedCoflix = probed?.coflix ?? null;
  const probedYoutubePlaylist = probed?.playlist ?? null;
  const isCoflixSeries = Boolean(probedCoflix && probedCoflix.seasons.length > 0);
  const isYoutubePlaylist = Boolean(
    probedYoutubePlaylist && probedYoutubePlaylist.items.length > 0
  );
  const isProbedSeries = probedEpisodes.length > 0 || isCoflixSeries || isYoutubePlaylist;
  const selectedEpisodesCount = useMemo(() => {
    if (isYoutubePlaylist && probedYoutubePlaylist) {
      return probedYoutubePlaylist.items.filter((it) => ytPlaylistSelectedIds.has(it.id)).length;
    }
    if (isCoflixSeries && probedCoflix) {
      let count = 0;
      for (const s of probedCoflix.seasons) {
        for (const ep of s.episodes) {
          if (coflixSelectedKeys.has(makeCoflixEpisodeKey(s.number, ep.number))) {
            count++;
          }
        }
      }
      return count;
    }
    return probedEpisodes.filter((ep) => selectedEpisodeIds.has(ep.lecteurId)).length;
  }, [
    isYoutubePlaylist,
    probedYoutubePlaylist,
    ytPlaylistSelectedIds,
    isCoflixSeries,
    probedCoflix,
    coflixSelectedKeys,
    probedEpisodes,
    selectedEpisodeIds,
  ]);

  const totalSeriesEpisodesCount = isYoutubePlaylist
    ? probedYoutubePlaylist?.items.length ?? 0
    : isCoflixSeries
      ? probedCoflix?.episodeCount ?? 0
      : probedEpisodes.length;

  const hasReadyUrlMetadata = Boolean(
    !isLocalMode &&
      probed &&
      probedInputUrlRef.current === trimmed &&
      !probing &&
      !submitting &&
      (!isProbedSeries || selectedEpisodesCount > 0)
  );
  const hasReadyLocalFiles = Boolean(isLocalMode && !localProbing && !localSubmitting);
  const hasReadySubmission = hasReadyUrlMetadata || hasReadyLocalFiles;

  const isProbingCurrentUrl = Boolean(!isLocalMode && probing && probingUrl === trimmed);
  const showUrlPreview = Boolean(
    !isLocalMode &&
      (isProbingCurrentUrl || (probed && probedInputUrlRef.current === trimmed))
  );
  const showErrorPreview = Boolean(
    !isLocalMode && !probing && probeError && probeError.url === trimmed
  );
  const showLocalPreview = isLocalMode;
  const showLocalSkeleton = Boolean(!isLocalMode && localProbing);
  const showPreview = showUrlPreview || showLocalPreview || showLocalSkeleton || showErrorPreview;

  const liveUrlPreview: UrlPreviewSnapshot | null = useMemo(() => {
    if (!showUrlPreview) return null;
    if (probed && probedInputUrlRef.current === trimmed && !isProbingCurrentUrl) {
      return {
        url: probed.url,
        probing: false,
        title: probed.title,
        thumbnail: probed.thumbnail,
        uploader: probed.meta.uploader,
        durationSecs: probed.meta.durationSecs,
        releaseYear: probed.meta.releaseYear,
        extractor: probed.meta.extractor,
        aspectRatio: probed.meta.aspectRatio,
        referer: probed.referer ?? null,
        episodes: probed.episodes ?? [],
        coflix: probed.coflix ?? null,
        playlist: probed.playlist ?? null,
      };
    }
    const partial = partialProbe && partialProbe.url === trimmed ? partialProbe : null;
    return {
      url: trimmed,
      probing: true,
      title: partial?.title ?? null,
      thumbnail: partial?.thumbnail ?? null,
      uploader: partial?.uploader ?? null,
      durationSecs: partial?.durationSecs ?? null,
      releaseYear: partial?.releaseYear ?? null,
      extractor: partial?.extractor ?? null,
      aspectRatio: partial?.aspectRatio ?? null,
      referer: partial?.referer ?? null,
      episodes: [],
      coflix: null,
      playlist: null,
    };
  }, [showUrlPreview, probed, trimmed, isProbingCurrentUrl, partialProbe]);

  // Track which preview kind to keep rendered during smooth close collapse
  const lastPreviewKindRef = useRef<"url" | "local" | "local-skeleton" | "error">(
    showLocalPreview
      ? "local"
      : showLocalSkeleton
        ? "local-skeleton"
        : showErrorPreview
          ? "error"
          : "url"
  );
  if (showLocalPreview) {
    lastPreviewKindRef.current = "local";
  } else if (showLocalSkeleton) {
    lastPreviewKindRef.current = "local-skeleton";
  } else if (showErrorPreview) {
    lastPreviewKindRef.current = "error";
  } else if (showUrlPreview) {
    lastPreviewKindRef.current = "url";
  }

  useEffect(() => {
    if (liveUrlPreview) {
      setDisplayUrlPreview(liveUrlPreview);
    }
  }, [liveUrlPreview]);

  useEffect(() => {
    if (probeError && probeError.url === trimmed) {
      setDisplayError(probeError);
    }
  }, [probeError, trimmed]);

  const realQualities = getNativeQualities(probed?.availableQualities);

  const qualityChoices: string[] = realQualities
    ? ["Max", ...realQualities]
    : probed && !isYoutubePlaylist
      ? ["Max"]
      : [...VIDEO_QUALITIES];

  const effectiveQualityForFps =
    activeQuality === "Max" ? probed?.maxQuality ?? null : activeQuality;

  const detectedFpsForQuality =
    probed && effectiveQualityForFps && probed.fpsByQuality[effectiveQualityForFps]?.length
      ? probed.fpsByQuality[effectiveQualityForFps]
      : null;

  const realFpsForQuality = getNativeFps(detectedFpsForQuality, probed?.availableFps);

  const fpsChoices: string[] = realFpsForQuality
    ? ["Max", ...realFpsForQuality]
    : probed && !isYoutubePlaylist
      ? ["Max"]
      : [...VIDEO_FPS_OPTIONS];

  function closePopover(id: string) {
    const el = document.getElementById(id) as (HTMLElement & { hidePopover?: () => void }) | null;
    if (el && typeof el.hidePopover === "function") {
      try {
        el.hidePopover();
      } catch {
        // Ignore if already closed
      }
    }
  }

  function clearInputAndPreview() {
    if (debounceTimerRef.current) {
      window.clearTimeout(debounceTimerRef.current);
      debounceTimerRef.current = null;
    }
    probeSeqRef.current++;
    lastProbedUrlRef.current = null;
    probedInputUrlRef.current = null;
    inFlightRef.current = null;
    setUrl("");
    setProbed(null);
    setPartialProbe(null);
    setProbeError(null);
    setProbing(false);
    setProbingUrl(null);
    setSelectedEpisodeIds(new Set());
    setCoflixSelectedKeys(new Set());
    setCoflixServerOverrides({});
    setCoflixPrefLang(null);
    setCoflixPrefHost(null);
    setCoflixMovieServerIdx(null);
    setCoflixResolvingEpKey(null);
    setYtPlaylistSelectedIds(new Set());
    setActiveQuality(quality);
    setActiveFps(fps);
    if (isLocalMode) {
      onClearLocalFiles();
    }
    inputRef.current?.focus();
  }

  const applyProbedResult = useCallback(
    (cleaned: string, result: ProbedMedia) => {
      probedInputUrlRef.current = cleaned;
      setProbed(result);
      setSelectedEpisodeIds(new Set((result.episodes ?? []).map((ep) => ep.lecteurId)));
      setYtPlaylistSelectedIds(new Set((result.playlist?.items ?? []).map((it) => it.id)));
      setCoflixServerOverrides({});
      setCoflixPrefLang(null);
      setCoflixPrefHost(null);
      setCoflixResolvingEpKey(null);

      if (result.coflix) {
        if (result.coflix.seasons.length > 0) {
          const initSeason = result.coflix.initialSeason ?? result.coflix.seasons[0].number;
          setCoflixActiveSeason(initSeason);
          const initKeys = new Set<string>();
          if (result.coflix.initialEpisode) {
            initKeys.add(makeCoflixEpisodeKey(initSeason, result.coflix.initialEpisode));
          } else {
            const firstSeason = result.coflix.seasons.find((s) => s.number === initSeason);
            for (const ep of firstSeason?.episodes ?? []) {
              initKeys.add(makeCoflixEpisodeKey(initSeason, ep.number));
            }
          }
          setCoflixSelectedKeys(initKeys);
          setCoflixMovieServerIdx(null);
        } else {
          setCoflixSelectedKeys(new Set());
          const bestSrv = pickDefaultCoflixServer(result.coflix.servers);
          setCoflixMovieServerIdx(bestSrv ? bestSrv.index : null);
        }
      } else {
        setCoflixSelectedKeys(new Set());
        setCoflixMovieServerIdx(null);
      }

      setPartialProbe(null);
      setProbeError(null);
      const nativeQ = getNativeQualities(result.availableQualities);
      if (nativeQ && nativeQ.length > 0) {
        const nextQ = pickClosestOption(quality, nativeQ, getQualityRank);
        setActiveQuality(nextQ);

        const lookupQ = nextQ === "Max" ? result.maxQuality : nextQ;
        const nativeF = getNativeFps(
          lookupQ ? result.fpsByQuality[lookupQ] : null,
          result.availableFps
        );
        if (nativeF && nativeF.length > 0) {
          const nextF = pickClosestOption(fps, nativeF, getFpsRank);
          setActiveFps(nextF);
        } else {
          setActiveFps("Max");
        }
      } else {
        setActiveQuality("Max");
        setActiveFps("Max");
      }
      setProbing(false);
      setProbingUrl(null);
      inFlightRef.current = null;
    },
    [quality, fps]
  );

  const runAutoProbe = useCallback(
    (targetUrl: string, forceRefresh = false): Promise<ProbedMedia> => {
      const cleaned = cleanUrl(targetUrl);
      const seq = ++probeSeqRef.current;
      lastProbedUrlRef.current = cleaned;
      setProbeError(null);

      // Reuse a recent successful probe (3 min TTL) so deleting and re-pasting the same
      // link shows metadata & cached thumbnail instantly without a redundant yt-dlp round-trip.
      const PROBE_CACHE_TTL_MS = 180_000;
      if (!forceRefresh) {
        const cached = recentProbeCache.get(cleaned);
        if (cached && Date.now() - cached.cachedAt < PROBE_CACHE_TTL_MS) {
          applyProbedResult(cleaned, cached.data);
          return Promise.resolve(cached.data);
        }
      } else {
        recentProbeCache.delete(cleaned);
        setFailedThumbUrl(null);
      }

      setProbing(true);
      setProbingUrl(cleaned);
      setPartialProbe(null);
      setProbed(null);
      probedInputUrlRef.current = null;

      const promise = probeMedia(cleaned)
        .then((result) => {
          // Store in bounded in-memory LRU cache (max 20 entries)
          recentProbeCache.delete(cleaned);
          recentProbeCache.set(cleaned, { data: result, cachedAt: Date.now() });
          if (recentProbeCache.size > 20) {
            const oldestKey = recentProbeCache.keys().next().value;
            if (oldestKey !== undefined) recentProbeCache.delete(oldestKey);
          }

          if (probeSeqRef.current === seq) {
            applyProbedResult(cleaned, result);
          }
          return result;
        })
        .catch((err) => {
          if (probeSeqRef.current === seq) {
            probedInputUrlRef.current = null;
            setProbed(null);
            setPartialProbe(null);
            setProbing(false);
            setProbingUrl(null);
            inFlightRef.current = null;
            const rawMsg = err instanceof Error ? err.message : String(err);
            const parsed = humanizeLinkError(rawMsg, t);
            setProbeError({ url: cleaned, ...parsed });
          }
          throw err;
        });

      inFlightRef.current = { url: cleaned, promise };
      return promise;
    },
    [applyProbedResult, t]
  );

  useEffect(() => {
    return () => {
      if (debounceTimerRef.current) {
        window.clearTimeout(debounceTimerRef.current);
      }
    };
  }, []);

  function scheduleAutoProbe(nextRawUrl: string, immediate: boolean) {
    if (debounceTimerRef.current) {
      window.clearTimeout(debounceTimerRef.current);
      debounceTimerRef.current = null;
    }

    const cleaned = cleanUrl(nextRawUrl);
    if (!cleaned) {
      probeSeqRef.current++;
      lastProbedUrlRef.current = null;
      probedInputUrlRef.current = null;
      inFlightRef.current = null;
      setProbing(false);
      setProbingUrl(null);
      setPartialProbe(null);
      setProbed(null);
      setProbeError(null);
      setActiveQuality(quality);
      setActiveFps(fps);
      return;
    }

    if (probed && probedInputUrlRef.current !== cleaned) {
      probedInputUrlRef.current = null;
      setProbed(null);
    }
    if (probeError && probeError.url !== cleaned) {
      setProbeError(null);
    }

    if (!isValidProbeableUrl(cleaned)) {
      probeSeqRef.current++;
      inFlightRef.current = null;
      setProbing(false);
      setProbingUrl(null);
      setPartialProbe(null);
      return;
    }

    if (
      lastProbedUrlRef.current === cleaned &&
      ((probed && probedInputUrlRef.current === cleaned) || inFlightRef.current?.url === cleaned)
    ) {
      return;
    }

    if (immediate) {
      runAutoProbe(cleaned).catch(() => {});
    } else {
      debounceTimerRef.current = window.setTimeout(() => {
        runAutoProbe(cleaned).catch(() => {});
      }, 500);
    }
  }

  function handleUrlChange(nextVal: string) {
    if (isLocalMode && nextVal.trim()) {
      onClearLocalFiles();
    }
    setUrl(nextVal);
    scheduleAutoProbe(nextVal, false);
  }

  function handleNativePaste(e: ClipboardEvent<HTMLInputElement>) {
    const pasted = e.clipboardData.getData("text");
    if (pasted && isValidProbeableUrl(pasted)) {
      e.preventDefault();
      if (isLocalMode) {
        onClearLocalFiles();
      }
      const cleaned = cleanUrl(pasted);
      setUrl(cleaned);
      scheduleAutoProbe(cleaned, true);
    }
  }

  async function handleRightClickPaste(e: MouseEvent<HTMLInputElement>) {
    e.preventDefault();
    if (submitting || localSubmitting) return;
    try {
      const text = await navigator.clipboard.readText();
      if (text && text.trim()) {
        if (isLocalMode) {
          onClearLocalFiles();
        }
        const cleaned = cleanUrl(text);
        setUrl(cleaned);
        inputRef.current?.focus();
        scheduleAutoProbe(cleaned, true);
      } else {
        onError(t.input.clipboardEmptyTitle, t.input.clipboardEmptyMsg);
      }
    } catch {
      inputRef.current?.focus();
      onError(t.input.clipboardDeniedTitle, t.input.clipboardDeniedMsg);
    }
  }

  function handleSelectQuality(nextQ: string) {
    setActiveQuality(nextQ);
    if (!probed) {
      onChangeQuality(nextQ);
    } else if (activeFps !== "Max") {
      const lookupQ = nextQ === "Max" ? probed.maxQuality : nextQ;
      const nativeF = getNativeFps(
        lookupQ ? probed.fpsByQuality[lookupQ] : null,
        probed.availableFps
      );
      if (nativeF && nativeF.length > 0) {
        setActiveFps(pickClosestOption(activeFps, nativeF, getFpsRank));
      }
    }
    closePopover(qualityPopId);
  }

  function handleSelectFps(nextF: string) {
    setActiveFps(nextF);
    if (!probed) {
      onChangeFps(nextF);
    }
    closePopover(fpsPopId);
  }

  function handleSelectFormat(nextFormat: string) {
    onChangeFormat(nextFormat);
    onChangeMode(isAudioFormat(nextFormat) ? "audio" : "video");
    closePopover(formatPopId);
  }

  function handleSelectConvFormat(nextFormat: string) {
    setUserPickedConvFormat(true);
    setConvFormat(nextFormat);
    closePopover(formatPopId);
  }

  function resolveVideoDownloadSpecs(media: ProbedMedia) {
    const nativeQ = getNativeQualities(media.availableQualities);
    const finalQuality =
      mode === "audio"
        ? isLosslessAudio
          ? "Lossless"
          : audioBitrate
        : activeQuality === "Max"
          ? "Max"
          : nativeQ && nativeQ.length > 0
            ? pickClosestOption(activeQuality, nativeQ, getQualityRank)
            : activeQuality;

    const lookupQ = finalQuality === "Max" ? media.maxQuality : finalQuality;
    const nativeF = getNativeFps(
      lookupQ ? media.fpsByQuality[lookupQ] : null,
      media.availableFps
    );

    const finalFps =
      mode === "audio"
        ? "Audio"
        : activeFps === "Max"
          ? "Max"
          : nativeF && nativeF.length > 0
            ? pickClosestOption(activeFps, nativeF, getFpsRank)
            : activeFps;

    return { finalQuality, finalFps };
  }

  function buildEpisodeDownloadRequest(
    media: ProbedMedia,
    ep: ProbedEpisode,
    finalQuality: string,
    finalFps: string
  ): DownloadRequest {
    const epBadge = formatEpisodeBadge(ep.number);
    const fullTitle = `${media.title} - ${epBadge}`;
    const customFilename = `${media.customFilename || media.title} - ${epBadge}`;
    const epBytes = resolveEpisodeEstimatedBytes(
      ep,
      media,
      mode,
      activeQuality,
      activeFps,
      format,
      audioBitrate
    );
    const epVideoSizes: Record<string, number> = {};
    if (ep.estimatedBytes) {
      epVideoSizes.Max = ep.estimatedBytes;
      if (media.maxQuality) {
        epVideoSizes[media.maxQuality] = ep.estimatedBytes;
        if (media.maxFps) {
          epVideoSizes[`${media.maxQuality}|${media.maxFps}`] = ep.estimatedBytes;
        }
      }
    }
    if (epBytes && mode === "video") {
      epVideoSizes[finalQuality] = epBytes;
      epVideoSizes[`${finalQuality}|${finalFps}`] = epBytes;
    }

    return {
      url: ep.iframeUrl,
      mode,
      format,
      quality: finalQuality,
      fps: finalFps,
      episodeNumber: Number.parseInt(ep.number.replace(/\D/g, ""), 10) || null,
      probed: {
        ...media,
        url: ep.iframeUrl,
        title: fullTitle,
        customFilename,
        referer: media.referer || "https://sharecloudy.com/",
        meta: {
          ...media.meta,
          durationSecs: ep.durationSecs ?? media.meta.durationSecs,
        },
        videoSizes: Object.keys(epVideoSizes).length > 0 ? epVideoSizes : media.videoSizes,
        episodes: [],
        coflix: null,
      },
    };
  }

  function buildCoflixEpisodeDownloadRequest(
    media: ProbedMedia,
    cf: CoflixMediaData,
    ep: CoflixEpisode,
    finalQuality: string,
    finalFps: string
  ): DownloadRequest {
    const epKey = makeCoflixEpisodeKey(ep.season, ep.number);
    const epCode = formatSeasonEpisodeCode(ep.season, ep.number);
    const chosenSrv =
      coflixServerOverrides[epKey] ??
      pickDefaultCoflixServer(ep.servers, coflixPrefLang, coflixPrefHost);
    const srvLabel = chosenSrv
      ? formatCoflixServerLabel(chosenSrv)
      : coflixPrefHost && coflixPrefLang
        ? `${coflixPrefHost} • ${coflixPrefLang}`
        : coflixPrefHost || coflixPrefLang || null;
    const baseTitle = media.customFilename || media.title;
    const fullTitle = `${baseTitle} - ${epCode}`;
    const customFilename = fullTitle;

    return {
      url: ep.url || media.url,
      mode,
      format,
      quality: finalQuality,
      fps: finalFps,
      playlistTitle: media.title,
      seasonNumber: ep.season,
      episodeNumber: ep.number,
      serverLabel: srvLabel,
      coflix: {
        baseUrl: cf.baseUrl,
        tmdbId: cf.tmdbId,
        mediaType: "tv",
        year: media.meta.releaseYear ?? null,
        postId: cf.postId,
        season: ep.season,
        episode: ep.number,
        tid: ep.episodeId,
        serverIndex: chosenSrv ? chosenSrv.index : null,
        serverHost: chosenSrv ? chosenSrv.host : coflixPrefHost,
        serverLang: chosenSrv ? chosenSrv.language : coflixPrefLang,
        serverSrc: chosenSrv ? chosenSrv.sourceGroup : null,
      },
      probed: {
        ...media,
        url: ep.url || media.url,
        title: fullTitle,
        customFilename,
        episodes: [],
        coflix: null,
      },
    };
  }

  function handleCoflixChangeSeason(seasonNum: number) {
    setCoflixActiveSeason(seasonNum);
    const cf = probed?.coflix;
    if (!probed || !cf) return;
    const seasonObj = cf.seasons.find((s) => s.number === seasonNum);
    if (!seasonObj) return;
    const unloadedNums = seasonObj.episodes
      .filter((e) => !e.serversLoaded)
      .map((e) => e.number);
    if (unloadedNums.length > 0) {
      coflixLoadSeasonServers({
        pageUrl: probed.url,
        baseUrl: cf.baseUrl,
        postId: cf.postId,
        tmdbId: cf.tmdbId,
        season: seasonNum,
        episodeNumbers: unloadedNums,
      }).catch(() => {});
    }
  }

  function handleCoflixToggleEpisode(seasonNum: number, epNum: number) {
    const key = makeCoflixEpisodeKey(seasonNum, epNum);
    setCoflixSelectedKeys((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  }

  function handleCoflixToggleSeasonAll(seasonNum: number) {
    const cf = probed?.coflix;
    const seasonObj = cf?.seasons.find((s) => s.number === seasonNum);
    if (!seasonObj) return;
    const keys = seasonObj.episodes.map((ep) => makeCoflixEpisodeKey(seasonNum, ep.number));
    setCoflixSelectedKeys((prev) => {
      const next = new Set(prev);
      const allSelected = keys.length > 0 && keys.every((k) => next.has(k));
      if (allSelected) {
        for (const k of keys) next.delete(k);
      } else {
        for (const k of keys) next.add(k);
      }
      return next;
    });
  }

  function handleCoflixSelectEntireSeries() {
    const cf = probed?.coflix;
    if (!cf) return;
    const all = new Set<string>();
    for (const s of cf.seasons) {
      for (const ep of s.episodes) {
        all.add(makeCoflixEpisodeKey(s.number, ep.number));
      }
    }
    setCoflixSelectedKeys(all);
  }

  function handleCoflixClearAllEpisodes() {
    setCoflixSelectedKeys(new Set());
  }

  function handleCoflixSelectEpisodeServer(
    seasonNum: number,
    epNum: number,
    server: CoflixServer
  ) {
    const key = makeCoflixEpisodeKey(seasonNum, epNum);
    setCoflixServerOverrides((prev) => ({ ...prev, [key]: server }));
  }

  async function handleCoflixRequestEpisodeServers(ep: CoflixEpisode) {
    const cf = probed?.coflix;
    if (!probed || !cf) return;
    const epKey = makeCoflixEpisodeKey(ep.season, ep.number);
    setCoflixResolvingEpKey(epKey);
    try {
      const [resolvedTid, servers] = await coflixResolveEpisodeServers({
        baseUrl: cf.baseUrl,
        postId: cf.postId,
        tmdbId: cf.tmdbId,
        season: ep.season,
        episode: ep.number,
        tid: ep.episodeId,
      });
      setProbed((prev) => {
        if (!prev || !prev.coflix || prev.url !== probed.url) return prev;
        const nextSeasons = prev.coflix.seasons.map((s) =>
          s.number !== ep.season
            ? s
            : {
                ...s,
                episodes: s.episodes.map((e) =>
                  e.number !== ep.number
                    ? e
                    : {
                        ...e,
                        episodeId: resolvedTid > 0 ? resolvedTid : e.episodeId,
                        servers,
                        serversLoaded: true,
                        resolveError: null,
                      }
                ),
              }
        );
        const updated: ProbedMedia = {
          ...prev,
          coflix: { ...prev.coflix, seasons: nextSeasons },
        };
        const cached = recentProbeCache.get(prev.url);
        if (cached) {
          recentProbeCache.set(prev.url, { data: updated, cachedAt: cached.cachedAt });
        }
        return updated;
      });
    } catch (err) {
      const errMsg = err instanceof Error ? err.message : String(err);
      setProbed((prev) => {
        if (!prev || !prev.coflix || prev.url !== probed.url) return prev;
        const nextSeasons = prev.coflix.seasons.map((s) =>
          s.number !== ep.season
            ? s
            : {
                ...s,
                episodes: s.episodes.map((e) =>
                  e.number !== ep.number
                    ? e
                    : { ...e, serversLoaded: true, resolveError: errMsg }
                ),
              }
        );
        return { ...prev, coflix: { ...prev.coflix, seasons: nextSeasons } };
      });
    } finally {
      setCoflixResolvingEpKey((curr) => (curr === epKey ? null : curr));
    }
  }

  function handleCoflixApplyPreset(prefLang: string | null, prefHost: string | null) {
    setCoflixPrefLang(prefLang);
    setCoflixPrefHost(prefHost);
    // Clear manual per-episode overrides when user explicitly picks a global default preset
    setCoflixServerOverrides({});
  }

  function toggleEpisodeSelection(lecteurId: string) {
    setSelectedEpisodeIds((prev) => {
      const next = new Set(prev);
      if (next.has(lecteurId)) {
        next.delete(lecteurId);
      } else {
        next.add(lecteurId);
      }
      return next;
    });
  }

  function toggleSelectAllEpisodes() {
    if (!probed?.episodes?.length) return;
    if (selectedEpisodesCount === probed.episodes.length) {
      setSelectedEpisodeIds(new Set());
    } else {
      setSelectedEpisodeIds(new Set(probed.episodes.map((ep) => ep.lecteurId)));
    }
  }

  function buildYoutubePlaylistVideoRequest(
    media: ProbedMedia,
    video: PlaylistVideoItem,
    finalQuality: string,
    finalFps: string
  ): DownloadRequest {
    return {
      url: video.url,
      mode,
      format,
      quality: finalQuality,
      fps: finalFps,
      playlistTitle: media.title,
      probed: {
        url: video.url,
        title: video.title,
        thumbnail: video.thumbnail ?? media.thumbnail,
        meta: {
          uploader: video.uploader ?? media.meta.uploader,
          viewCount: null,
          likeCount: null,
          durationSecs: video.durationSecs ?? null,
          releaseYear: null,
          genre: null,
          extractor: "YouTube",
          aspectRatio: 16 / 9,
        },
        cardColors: null,
        availableQualities: [],
        availableFps: [],
        fpsByQuality: {},
        maxQuality: null,
        maxFps: null,
        videoSizes: {},
        audioSizes: {},
        referer: null,
        customFilename: null,
        episodes: [],
        coflix: null,
        playlist: null,
      },
    };
  }

  function handleYtPlaylistToggleVideo(id: string) {
    setYtPlaylistSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  async function submitCurrent() {
    // Branch 1: Local file(s) conversion submission
    if (isLocalMode) {
      if (!hasReadyLocalFiles) return;
      const requests: ConversionRequest[] = localFiles.map((file) => {
        const useAudio = convTargetIsAudio || !file.hasVideo;
        const effectiveFormat = useAudio
          ? convTargetIsAudio
            ? convFormat
            : defaultAudioFormat || "MP3"
          : convFormat;
        return {
          sourcePath: file.path,
          mode: useAudio ? "audio" : "video",
          targetFormat: effectiveFormat,
          videoQuality: convVideoQuality,
          audioBitrate:
            effectiveFormat === "WAV" || effectiveFormat === "FLAC"
              ? "Lossless"
              : convAudioBitrate,
          saveNextToSource: convSaveNextToSource,
          probed: file,
        };
      });
      await onSubmitConversions(requests);
      return;
    }

    // Branch 2: URL download submission (gated strictly until metadata is ready)
    if (!hasReadyUrlMetadata || !probed) {
      if (isValidProbeableUrl(trimmed) && !probing && !submitting && !isProbedSeries) {
        runAutoProbe(trimmed).catch(() => {});
      } else if (trimmed && !isValidProbeableUrl(trimmed) && !probing && !submitting) {
        setProbeError({
          url: trimmed,
          title: t.linkErrors.invalidTitle,
          message: t.linkErrors.invalidMsg,
          raw: trimmed,
        });
      }
      return;
    }

    setSubmitting(true);
    try {
      const media = probed;
      const { finalQuality, finalFps } = resolveVideoDownloadSpecs(media);

      if (media.playlist && media.playlist.items.length > 0) {
        const chosen = media.playlist.items.filter((it) => ytPlaylistSelectedIds.has(it.id));
        if (chosen.length === 0) return;
        const requests = chosen.map((it) =>
          buildYoutubePlaylistVideoRequest(media, it, finalQuality, finalFps)
        );
        if (requests.length === 1) {
          await onSubmit(requests[0]);
        } else {
          await onSubmitPlaylist(requests, media.title);
        }
        clearInputAndPreview();
        return;
      }

      if (media.coflix && media.coflix.seasons.length > 0) {
        const cf = media.coflix;
        const chosenRequests: DownloadRequest[] = [];
        for (const s of cf.seasons) {
          for (const ep of s.episodes) {
            if (coflixSelectedKeys.has(makeCoflixEpisodeKey(s.number, ep.number))) {
              chosenRequests.push(
                buildCoflixEpisodeDownloadRequest(media, cf, ep, finalQuality, finalFps)
              );
            }
          }
        }
        if (chosenRequests.length === 0) return;
        await onSubmitPlaylist(chosenRequests, media.title);
        clearInputAndPreview();
        return;
      }

      if (media.episodes && media.episodes.length > 0) {
        const chosen = media.episodes.filter((ep) => selectedEpisodeIds.has(ep.lecteurId));
        if (chosen.length === 0) return;
        const requests = chosen.map((ep) =>
          buildEpisodeDownloadRequest(media, ep, finalQuality, finalFps)
        );
        await onSubmitPlaylist(requests, media.title);
        clearInputAndPreview();
        return;
      }

      if (media.coflix) {
        const cf = media.coflix;
        const chosenSrv =
          cf.servers.find((s) => s.index === coflixMovieServerIdx) ??
          pickDefaultCoflixServer(cf.servers);
        await onSubmit({
          url: media.url,
          mode,
          format,
          quality: finalQuality,
          fps: finalFps,
          serverLabel: chosenSrv ? formatCoflixServerLabel(chosenSrv) : null,
          coflix: {
            baseUrl: cf.baseUrl,
            tmdbId: cf.tmdbId,
            mediaType: "movie",
            year: media.meta.releaseYear ?? null,
            postId: cf.postId,
            season: 0,
            episode: 0,
            tid: 0,
            serverIndex: chosenSrv ? chosenSrv.index : null,
            serverHost: chosenSrv ? chosenSrv.host : null,
            serverLang: chosenSrv ? chosenSrv.language : null,
            serverSrc: chosenSrv ? chosenSrv.sourceGroup : null,
          },
          probed: { ...media, coflix: null },
        });
        clearInputAndPreview();
        return;
      }

      await onSubmit({
        url: media.url,
        mode,
        format,
        quality: finalQuality,
        fps: finalFps,
        probed: media,
      });

      clearInputAndPreview();
    } catch (err) {
      const rawMsg = err instanceof Error ? err.message : String(err);
      const parsed = humanizeLinkError(rawMsg, t);
      setProbeError({ url: trimmed, ...parsed });
    } finally {
      setSubmitting(false);
    }
  }

  async function handleFormSubmit(e: FormEvent) {
    e.preventDefault();
    await submitCurrent();
  }

  const qualityLabel =
    activeQuality === "Max" ? t.input.maxLabel : formatQualityLabel(activeQuality, lang);

  const fpsLabel =
    activeFps === "Max" ? t.input.maxFpsLabel : formatFpsLabel(activeFps, lang);

  const isBusy = probing || submitting || localProbing || localSubmitting;
  const isDisabled = submitting || localSubmitting;

  const activeUrlPreview = showUrlPreview ? liveUrlPreview : displayUrlPreview;
  const activeErrorPreview = showErrorPreview ? probeError : displayError;
  const activeLocalPreviewList = showLocalPreview ? localFiles : displayLocalFiles;
  const activePreviewKind = lastPreviewKindRef.current;

  const activeThumbUrl = activeUrlPreview?.thumbnail ?? null;
  const previewImgErr = Boolean(activeThumbUrl && failedThumbUrl === activeThumbUrl);
  const previewImgLoaded = Boolean(activeThumbUrl && loadedThumbUrl === activeThumbUrl);

  // Check browser memory cache synchronously before paint: when a user deletes and
  // re-pastes a link, Chromium/WebView2 already has `img.complete === true` and may
  // not re-fire `onLoad`, which previously left the thumbnail stuck in skeleton state.
  useLayoutEffect(() => {
    const img = previewImgRef.current;
    if (!activeThumbUrl || !img) return;
    if (img.complete) {
      if (img.naturalWidth > 0) {
        setLoadedThumbUrl(activeThumbUrl);
      } else {
        setFailedThumbUrl(activeThumbUrl);
      }
    }
  }, [activeThumbUrl]);

  const previewDuration = activeUrlPreview
    ? formatDuration(activeUrlPreview.durationSecs, lang)
    : null;
  const previewEstimatedBytes =
    activeUrlPreview && !activeUrlPreview.probing
      ? resolvePreviewEstimatedBytes(
          probed && activeUrlPreview.url === probed.url ? probed : null,
          mode,
          activeQuality,
          activeFps,
          format,
          audioBitrate
        )
      : null;
  const previewSizeLabel = formatFileSize(previewEstimatedBytes, lang);
  const previewAspect = activeUrlPreview?.aspectRatio ?? null;
  const previewThumbVariant =
    previewAspect !== null && previewAspect < 0.85
      ? "is-portrait"
      : previewAspect !== null && previewAspect >= 0.85 && previewAspect <= 1.15
        ? "is-square"
        : "is-landscape";

  const singleLocalFile =
    activeLocalPreviewList.length === 1 ? activeLocalPreviewList[0] : null;
  const singleLocalMeta = singleLocalFile
    ? buildLocalFileMetaParts(singleLocalFile, lang)
    : null;
  const singleLocalAspect = singleLocalFile?.aspectRatio ?? null;
  const singleLocalThumbVariant =
    singleLocalAspect !== null && singleLocalAspect < 0.85
      ? "is-portrait"
      : !singleLocalFile?.hasVideo ||
          (singleLocalAspect !== null && singleLocalAspect >= 0.85 && singleLocalAspect <= 1.15)
        ? "is-square"
        : "is-landscape";

  const inputPlaceholder = isLocalMode
    ? localFiles.length === 1
      ? t.input.placeholderSingleLocal(convFormat)
      : t.input.placeholderMultiLocal(localFiles.length)
    : t.input.placeholderIdle;

  const activeEpisodes = activeUrlPreview?.episodes ?? [];
  const activeCoflix = activeUrlPreview?.coflix ?? null;
  const activeYoutubePlaylist = activeUrlPreview?.playlist ?? null;
  const isCoflixSeriesPreview = Boolean(activeCoflix && activeCoflix.seasons.length > 0);
  const isCoflixMoviePreview = Boolean(activeCoflix && activeCoflix.seasons.length === 0);
  const isYoutubePlaylistPreview = Boolean(
    activeYoutubePlaylist && activeYoutubePlaylist.items.length > 0
  );
  const isSeriesPreview =
    activeEpisodes.length > 0 || isCoflixSeriesPreview || isYoutubePlaylistPreview;
  const isExpandedSeriesCard = Boolean(
    showPreview && activePreviewKind === "url" && isSeriesPreview
  );

  const sendTitle = isLocalMode
    ? hasReadyLocalFiles
      ? localFiles.length === 1
        ? t.input.sendConvertSingle(convFormat)
        : t.input.sendConvertMulti(localFiles.length)
      : t.input.sendProbingFiles
    : isYoutubePlaylist
      ? selectedEpisodesCount > 0
        ? t.input.ytPlaylistDownloadSelected(selectedEpisodesCount)
        : t.input.ytPlaylistSelectedCount(0, totalSeriesEpisodesCount)
      : isProbedSeries
        ? selectedEpisodesCount > 0
          ? t.input.downloadSelectedEpisodes(selectedEpisodesCount)
          : t.input.episodesSelectedCount(0, totalSeriesEpisodesCount)
        : hasReadyUrlMetadata
          ? t.input.sendDownload
          : probing
            ? t.input.sendProbing
            : t.input.sendWaiting;

  const gooBorderColor = dragActive
    ? "rgb(255 206 137 / 0.65)"
    : showErrorPreview
      ? "rgb(255 122 122 / 0.22)"
      : isBusy
        ? "rgb(255 206 137 / 0.16)"
        : hasReadySubmission || inputFocused
          ? "rgb(255 255 255 / 0.13)"
          : "rgb(255 255 255 / 0.08)";

  const gooGlassFill = dragActive
    ? "rgb(32 25 16 / 0.56)"
    : "rgb(20 20 20 / 0.39)";

  const canClickPreviewToSubmit =
    showPreview &&
    hasReadySubmission &&
    !isSeriesPreview &&
    !isCoflixMoviePreview &&
    (activePreviewKind === "url" || activePreviewKind === "local");

  function handlePreviewCardClick(e: MouseEvent<HTMLDivElement>) {
    if (!canClickPreviewToSubmit) return;
    if ((e.target as HTMLElement).closest("button, .kino-popover, .kino-preview-footer")) return;
    submitCurrent().catch(() => {});
  }

  function handlePreviewCardKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    if (!canClickPreviewToSubmit) return;
    if (e.target !== e.currentTarget) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      submitCurrent().catch(() => {});
    }
  }

  const previewSendButton = (
    <button
      type="button"
      className={`kino-icon-btn kino-send-btn ${hasReadySubmission ? "is-ready" : ""}`}
      disabled={!hasReadySubmission}
      tabIndex={showPreview && hasReadySubmission ? 0 : -1}
      onClick={() => submitCurrent().catch(() => {})}
      title={sendTitle}
      aria-label={isLocalMode ? t.input.sendAriaConvert : t.input.sendAriaDownload}
    >
      <UiIcon name="arrow-small-right" size={22} className="kino-send-icon" />
    </button>
  );

  const previewOptionsFooter = (
    <div className="kino-preview-footer">
      <div className="kino-option-pills">
        {isLocalMode ? (
          <>
            {!convTargetIsAudio && hasAnyLocalVideo ? (
              <>
                <button
                  type="button"
                  className="kino-option-trigger is-detected"
                  disabled={isDisabled}
                  tabIndex={showPreview ? 0 : -1}
                  {...({ popovertarget: qualityPopId } as Record<string, string>)}
                  title={t.input.resolutionTitle}
                >
                  <UiIcon name="screen" size={12} className="kino-option-icon" />
                  <span className="kino-option-label">
                    {convVideoQuality === "Originale"
                      ? t.input.originalLabel
                      : convVideoQuality}
                  </span>
                </button>
                <div
                  id={qualityPopId}
                  {...({ popover: "auto" } as Record<string, string>)}
                  className="kino-popover"
                >
                  <span className="kino-popover-group-label">{t.input.resolutionGroup}</span>
                  {CONVERTER_VIDEO_QUALITIES.map((q) => (
                    <button
                      key={q}
                      type="button"
                      className={`kino-popover-option ${convVideoQuality === q ? "is-selected" : ""}`}
                      onClick={() => {
                        setConvVideoQuality(q);
                        closePopover(qualityPopId);
                      }}
                    >
                      <span>{formatConvQualityLabel(q, t)}</span>
                      {convVideoQuality === q && <UiIcon name="check" size={11} />}
                    </button>
                  ))}
                </div>
              </>
            ) : (
              <>
                {hasAnyLocalVideo ? (
                  <button
                    type="button"
                    className="kino-option-trigger is-audio"
                    disabled={isDisabled}
                    tabIndex={showPreview ? 0 : -1}
                    onClick={() => {
                      setUserPickedConvFormat(true);
                      setConvFormat(defaultVideoFormat || "MP4");
                    }}
                    title={t.input.audioBackToVideoConvertTitle}
                  >
                    <UiIcon name="music-alt" size={12} className="kino-option-icon" />
                    <span className="kino-option-label">{t.input.audioLabel}</span>
                  </button>
                ) : (
                  <span className="kino-option-static is-audio">
                    <UiIcon name="music-alt" size={12} className="kino-option-icon" />
                    <span className="kino-option-label">{t.input.audioLabel}</span>
                  </span>
                )}

                {convIsLosslessAudio ? (
                  <span className="kino-option-static">
                    <UiIcon name="waveform" size={12} className="kino-option-icon" />
                    <span className="kino-option-label">{t.input.losslessLabel}</span>
                  </span>
                ) : (
                  <>
                    <button
                      type="button"
                      className="kino-option-trigger is-detected"
                      disabled={isDisabled}
                      tabIndex={showPreview ? 0 : -1}
                      {...({ popovertarget: qualityPopId } as Record<string, string>)}
                      title={t.input.audioBitrateTitle}
                    >
                      <UiIcon name="waveform" size={12} className="kino-option-icon" />
                      <span className="kino-option-label">{convAudioBitrate}</span>
                    </button>
                    <div
                      id={qualityPopId}
                      {...({ popover: "auto" } as Record<string, string>)}
                      className="kino-popover"
                    >
                      <span className="kino-popover-group-label">
                        {t.input.audioBitrateGroup}
                      </span>
                      {AUDIO_BITRATES.map((b) => (
                        <button
                          key={b}
                          type="button"
                          className={`kino-popover-option ${convAudioBitrate === b ? "is-selected" : ""}`}
                          onClick={() => {
                            setConvAudioBitrate(b);
                            closePopover(qualityPopId);
                          }}
                        >
                          <span>{b}</span>
                          {convAudioBitrate === b && <UiIcon name="check" size={11} />}
                        </button>
                      ))}
                    </div>
                  </>
                )}
              </>
            )}

            <button
              type="button"
              className={`kino-option-trigger ${convTargetIsAudio ? "is-audio" : "is-detected"}`}
              disabled={isDisabled}
              tabIndex={showPreview ? 0 : -1}
              {...({ popovertarget: formatPopId } as Record<string, string>)}
              title={t.input.targetFormatTitle}
            >
              <UiIcon
                name={convTargetIsAudio ? "file-audio" : "file-video"}
                size={12}
                className="kino-option-icon"
              />
              <span className="kino-option-label">{convFormat}</span>
            </button>
            <div
              id={formatPopId}
              {...({ popover: "auto" } as Record<string, string>)}
              className="kino-popover"
            >
              {hasAnyLocalVideo && (
                <>
                  <span className="kino-popover-group-label">{t.input.videoGroup}</span>
                  {VIDEO_FORMATS.map((fmt) => (
                    <button
                      key={fmt}
                      type="button"
                      className={`kino-popover-option ${convFormat === fmt ? "is-selected" : ""}`}
                      onClick={() => handleSelectConvFormat(fmt)}
                    >
                      <span>{fmt}</span>
                      {convFormat === fmt && <UiIcon name="check" size={11} />}
                    </button>
                  ))}
                  <div className="kino-popover-divider" />
                </>
              )}
              <span className="kino-popover-group-label">{t.input.audioGroup}</span>
              {AUDIO_FORMATS.map((fmt) => (
                <button
                  key={fmt}
                  type="button"
                  className={`kino-popover-option ${convFormat === fmt ? "is-selected" : ""}`}
                  onClick={() => handleSelectConvFormat(fmt)}
                >
                  <span>{fmt}</span>
                  {convFormat === fmt && <UiIcon name="check" size={11} />}
                </button>
              ))}
            </div>

            <button
              type="button"
              className="kino-option-trigger"
              disabled={isDisabled}
              tabIndex={showPreview ? 0 : -1}
              {...({ popovertarget: destPopId } as Record<string, string>)}
              title={t.input.destTitle}
            >
              <UiIcon name="folder" size={12} className="kino-option-icon" />
              <span className="kino-option-label">
                {convSaveNextToSource ? t.input.destSource : t.input.destDownPlus}
              </span>
            </button>
            <div
              id={destPopId}
              {...({ popover: "auto" } as Record<string, string>)}
              className="kino-popover"
            >
              <span className="kino-popover-group-label">{t.input.destinationGroup}</span>
              <button
                type="button"
                className={`kino-popover-option ${!convSaveNextToSource ? "is-selected" : ""}`}
                onClick={() => {
                  setConvSaveNextToSource(false);
                  closePopover(destPopId);
                }}
              >
                <span>{t.input.destDownPlus}</span>
                {!convSaveNextToSource && <UiIcon name="check" size={11} />}
              </button>
              <button
                type="button"
                className={`kino-popover-option ${convSaveNextToSource ? "is-selected" : ""}`}
                onClick={() => {
                  setConvSaveNextToSource(true);
                  closePopover(destPopId);
                }}
              >
                <span>{t.input.destSource}</span>
                {convSaveNextToSource && <UiIcon name="check" size={11} />}
              </button>
            </div>
          </>
        ) : (
          <>
            {mode === "video" ? (
              <>
                <button
                  type="button"
                  className={`kino-option-trigger ${probed ? "is-detected" : ""}`}
                  disabled={isDisabled}
                  tabIndex={showPreview ? 0 : -1}
                  {...({ popovertarget: qualityPopId } as Record<string, string>)}
                  title={
                    realQualities
                      ? t.input.qualityTitleAvailable(realQualities.join(", "))
                      : t.input.qualityTitleDefault
                  }
                >
                  <UiIcon name="screen" size={12} className="kino-option-icon" />
                  <span className="kino-option-label">{qualityLabel}</span>
                </button>
                <div
                  id={qualityPopId}
                  {...({ popover: "auto" } as Record<string, string>)}
                  className="kino-popover"
                >
                  <span className="kino-popover-group-label">
                    {t.input.videoQualityGroup}
                  </span>
                  {qualityChoices.map((q) => (
                    <button
                      key={q}
                      type="button"
                      className={`kino-popover-option ${activeQuality === q ? "is-selected" : ""}`}
                      onClick={() => handleSelectQuality(q)}
                    >
                      <span>{formatQualityLabel(q, lang)}</span>
                      {activeQuality === q && <UiIcon name="check" size={11} />}
                    </button>
                  ))}
                </div>

                <button
                  type="button"
                  className={`kino-option-trigger ${probed ? "is-detected" : ""}`}
                  disabled={isDisabled}
                  tabIndex={showPreview ? 0 : -1}
                  {...({ popovertarget: fpsPopId } as Record<string, string>)}
                  title={
                    realFpsForQuality
                      ? t.input.fpsTitleAvailable(
                          realFpsForQuality.map((v) => formatFpsLabel(v, lang)).join(", ")
                        )
                      : t.input.fpsTitleDefault
                  }
                >
                  <UiIcon name="tachometer-fast" size={12} className="kino-option-icon" />
                  <span className="kino-option-label">{fpsLabel}</span>
                </button>
                <div
                  id={fpsPopId}
                  {...({ popover: "auto" } as Record<string, string>)}
                  className="kino-popover"
                >
                  <span className="kino-popover-group-label">
                    {t.input.fpsGroup}
                  </span>
                  {fpsChoices.map((f) => (
                    <button
                      key={f}
                      type="button"
                      className={`kino-popover-option ${activeFps === f ? "is-selected" : ""}`}
                      onClick={() => handleSelectFps(f)}
                    >
                      <span>{formatFpsLabel(f, lang)}</span>
                      {activeFps === f && <UiIcon name="check" size={11} />}
                    </button>
                  ))}
                </div>
              </>
            ) : (
              <>
                <button
                  type="button"
                  className="kino-option-trigger is-audio"
                  disabled={isDisabled}
                  tabIndex={showPreview ? 0 : -1}
                  onClick={() => {
                    onChangeMode("video");
                    onChangeFormat("MP4");
                  }}
                  title={t.input.audioBackToVideoTitle}
                >
                  <UiIcon name="music-alt" size={12} className="kino-option-icon" />
                  <span className="kino-option-label">{t.input.audioLabel}</span>
                </button>

                <button
                  type="button"
                  className="kino-option-trigger"
                  disabled={isDisabled}
                  tabIndex={showPreview ? 0 : -1}
                  {...({ popovertarget: qualityPopId } as Record<string, string>)}
                  title={t.input.audioBitrateTitle}
                >
                  <UiIcon name="waveform" size={12} className="kino-option-icon" />
                  <span className="kino-option-label">
                    {isLosslessAudio ? t.input.losslessLabel : audioBitrate}
                  </span>
                </button>
                <div
                  id={qualityPopId}
                  {...({ popover: "auto" } as Record<string, string>)}
                  className="kino-popover"
                >
                  <span className="kino-popover-group-label">
                    {t.input.audioBitrateGroup}
                  </span>
                  {AUDIO_BITRATES.map((b) => (
                    <button
                      key={b}
                      type="button"
                      className={`kino-popover-option ${audioBitrate === b ? "is-selected" : ""}`}
                      onClick={() => {
                        onChangeAudioBitrate(b);
                        closePopover(qualityPopId);
                      }}
                    >
                      <span>{b}</span>
                      {audioBitrate === b && <UiIcon name="check" size={11} />}
                    </button>
                  ))}
                </div>
              </>
            )}

            <button
              type="button"
              className={`kino-option-trigger ${mode === "audio" ? "is-audio" : ""}`}
              disabled={isDisabled}
              tabIndex={showPreview ? 0 : -1}
              {...({ popovertarget: formatPopId } as Record<string, string>)}
              title={t.input.formatTitle}
            >
              <UiIcon
                name={mode === "audio" ? "file-audio" : "file-video"}
                size={12}
                className="kino-option-icon"
              />
              <span className="kino-option-label">{format}</span>
            </button>
            <div
              id={formatPopId}
              {...({ popover: "auto" } as Record<string, string>)}
              className="kino-popover"
            >
              <span className="kino-popover-group-label">{t.input.videoGroup}</span>
              {VIDEO_FORMATS.map((fmt) => (
                <button
                  key={fmt}
                  type="button"
                  className={`kino-popover-option ${format === fmt ? "is-selected" : ""}`}
                  onClick={() => handleSelectFormat(fmt)}
                >
                  <span>{fmt}</span>
                  {format === fmt && <UiIcon name="check" size={11} />}
                </button>
              ))}
              <div className="kino-popover-divider" />
              <span className="kino-popover-group-label">{t.input.audioGroup}</span>
              {AUDIO_FORMATS.map((fmt) => (
                <button
                  key={fmt}
                  type="button"
                  className={`kino-popover-option ${format === fmt ? "is-selected" : ""}`}
                  onClick={() => handleSelectFormat(fmt)}
                >
                  <span>{fmt}</span>
                  {format === fmt && <UiIcon name="check" size={11} />}
                </button>
              ))}
            </div>
          </>
        )}
      </div>
    </div>
  );

  return (
    <div className={`kino-input-stack ${isExpandedSeriesCard ? "is-series-expanded" : ""}`}>
      <LiquidGlassGroup
        isOpen={showPreview}
        cornerRadius={20}
        blur={11.5}
        contrast={28}
        glassFill={gooGlassFill}
        borderColor={gooBorderColor}
      >
      <div
        className={`kino-preview-slot ${showPreview ? "is-open" : ""}`}
        aria-hidden={!showPreview}
        {...(!showPreview ? ({ inert: "" } as Record<string, string>) : {})}
      >
        <div className="kino-preview-slot-inner">
          <Liquid.Item observe radius={20}>
          <div
            className={`kino-preview-blob ${showPreview ? "is-open" : ""} ${canClickPreviewToSubmit ? "is-clickable" : ""}`}
            role={canClickPreviewToSubmit ? "button" : undefined}
            tabIndex={canClickPreviewToSubmit ? 0 : undefined}
            title={canClickPreviewToSubmit ? sendTitle : undefined}
            aria-label={canClickPreviewToSubmit ? sendTitle : undefined}
            onClick={handlePreviewCardClick}
            onKeyDown={handlePreviewCardKeyDown}
          >
          {activePreviewKind === "local" && singleLocalFile && singleLocalMeta && (
            <div className="kino-preview-card has-footer" aria-live="polite">
              <div className="kino-preview-main">
                <div className={`kino-preview-thumb ${singleLocalThumbVariant}`}>
                  {singleLocalFile.thumbnail && failedThumbUrl !== singleLocalFile.thumbnail ? (
                    <img
                      src={singleLocalFile.thumbnail}
                      alt=""
                      className="kino-preview-thumb-img"
                      onError={() => setFailedThumbUrl(singleLocalFile.thumbnail)}
                    />
                  ) : (
                    <div className="kino-preview-thumb-fallback" aria-hidden="true">
                      {singleLocalFile.sourceExt}
                    </div>
                  )}
                </div>

                <div className="kino-preview-info">
                  <p className="kino-preview-title" title={singleLocalFile.fileName}>
                    {singleLocalFile.title}
                  </p>
                  <div className="kino-preview-meta">
                    <SourceBadge
                      url={singleLocalFile.path}
                      extractor="Convertisseur"
                      showLabel
                    />
                    {singleLocalMeta.duration && (
                      <span className="kino-preview-meta-item">
                        <UiIcon name="clock" size={12} />
                        <span>{singleLocalMeta.duration}</span>
                      </span>
                    )}
                    <span className="kino-preview-meta-text" title={singleLocalFile.path}>
                      {singleLocalMeta.detail}
                    </span>
                  </div>
                </div>

                <div className="kino-preview-right">
                  {previewSendButton}
                </div>
              </div>

              {previewOptionsFooter}
            </div>
          )}

          {activePreviewKind === "local" && activeLocalPreviewList.length > 1 && (
            <div className="kino-preview-card is-multi has-footer" aria-live="polite">
              <div className="kino-preview-multi-head">
                <div className="kino-preview-multi-title">
                  <SourceBadge
                    url={activeLocalPreviewList[0].path}
                    extractor="Convertisseur"
                    showLabel={false}
                  />
                  <span>{t.input.multiSelectedCount(activeLocalPreviewList.length)}</span>
                </div>
                {previewSendButton}
              </div>

              <ul
                className="kino-preview-multi-list kino-scroll"
                data-lenis-prevent
                aria-label={t.input.selectedFilesAria}
              >
                {activeLocalPreviewList.map((file) => {
                  const info = buildLocalFileMetaParts(file, lang);
                  return (
                    <li key={file.path} className="kino-preview-multi-row">
                      <div className="kino-preview-mini-thumb">
                        {file.thumbnail ? (
                          <img src={file.thumbnail} alt="" className="kino-preview-thumb-img" />
                        ) : (
                          <span className="kino-preview-mini-ext" aria-hidden="true">
                            {file.sourceExt}
                          </span>
                        )}
                      </div>
                      <div className="kino-preview-multi-info">
                        <span className="kino-preview-multi-name" title={file.fileName}>
                          {file.title}
                        </span>
                        <span className="kino-preview-multi-meta">
                          {info.duration ? `${info.duration} · ${info.detail}` : info.detail}
                        </span>
                      </div>
                      <button
                        type="button"
                        className="kino-preview-clear"
                        tabIndex={showPreview ? 0 : -1}
                        onClick={() => onRemoveLocalFile(file.path)}
                        title={t.input.removeFileTooltip(file.fileName)}
                        aria-label={t.input.removeFileTooltip(file.fileName)}
                      >
                        <UiIcon name="cross-small" size={14} />
                      </button>
                    </li>
                  );
                })}
              </ul>

              {previewOptionsFooter}
            </div>
          )}

          {activePreviewKind === "error" && activeErrorPreview && (
            <div className="kino-preview-card is-error" role="alert" aria-live="assertive">
              <div className="kino-preview-error-icon" aria-hidden="true">
                <UiIcon name="exclamation" size={16} />
              </div>

              <div className="kino-preview-info">
                <p className="kino-preview-title is-error">{activeErrorPreview.title}</p>
                <p className="kino-preview-error-desc" title={activeErrorPreview.raw}>
                  {activeErrorPreview.message}
                </p>
              </div>

              <div className="kino-preview-right">
                {isValidProbeableUrl(trimmed) && (
                  <button
                    type="button"
                    className="kino-preview-retry"
                    tabIndex={showPreview ? 0 : -1}
                    onClick={() => runAutoProbe(trimmed, true).catch(() => {})}
                    title={t.input.retryLinkTitle}
                  >
                    {t.input.retry}
                  </button>
                )}
                <button
                  type="button"
                  className="kino-preview-clear"
                  tabIndex={showPreview ? 0 : -1}
                  onClick={clearInputAndPreview}
                  title={t.input.clearLinkAria}
                  aria-label={t.input.clearErrorAria}
                >
                  <UiIcon name="cross-small" size={14} />
                </button>
              </div>
            </div>
          )}

          {activePreviewKind === "local-skeleton" && (
            <div
              className="kino-preview-card has-footer is-probing"
              aria-live="polite"
              aria-busy="true"
              aria-label={t.input.probeProgressAria}
            >
              <div className="kino-preview-main">
                <div className="kino-preview-thumb is-landscape">
                  <span className="kino-skeleton kino-skeleton-fill" aria-hidden="true" />
                </div>

                <div className="kino-preview-info">
                  <span className="kino-skeleton kino-skeleton-title" aria-hidden="true" />
                  <div className="kino-preview-meta">
                    <SourceBadge url="local" extractor="Convertisseur" showLabel />
                    <span className="kino-skeleton kino-skeleton-meta-sm" aria-hidden="true" />
                    <span className="kino-skeleton kino-skeleton-meta-md" aria-hidden="true" />
                  </div>
                </div>

                <div className="kino-preview-right">
                  {previewSendButton}
                </div>
              </div>

              {previewOptionsFooter}
            </div>
          )}

          {activePreviewKind === "url" && activeUrlPreview && (
            <div
              className={`kino-preview-card has-footer ${activeUrlPreview.probing ? "is-probing" : ""} ${isSeriesPreview ? "is-series" : ""} ${activeCoflix ? "is-coflix" : ""}`}
              aria-live="polite"
              aria-busy={activeUrlPreview.probing || undefined}
            >
              <div className="kino-preview-main">
                <div className={`kino-preview-thumb ${previewThumbVariant}`}>
                  {activeUrlPreview.thumbnail && !previewImgErr ? (
                    <>
                      {!previewImgLoaded && (
                        <span className="kino-skeleton kino-skeleton-fill" aria-hidden="true" />
                      )}
                      <img
                        key={activeUrlPreview.thumbnail}
                        ref={previewImgRef}
                        src={activeUrlPreview.thumbnail}
                        alt=""
                        decoding="async"
                        referrerPolicy="no-referrer"
                        className={`kino-preview-thumb-img ${previewImgLoaded ? "is-loaded" : "is-loading"}`}
                        onLoad={() => setLoadedThumbUrl(activeUrlPreview.thumbnail)}
                        onError={() => setFailedThumbUrl(activeUrlPreview.thumbnail)}
                      />
                    </>
                  ) : activeUrlPreview.probing ? (
                    <span className="kino-skeleton kino-skeleton-fill" aria-hidden="true" />
                  ) : (
                    <div className="kino-preview-thumb-fallback kino-field-reveal" aria-hidden="true">
                      {previewThumbVariant === "is-portrait" ? (
                        <UiIcon name="film" size={14} />
                      ) : (
                        activeUrlPreview.extractor || t.input.mediaFallback
                      )}
                    </div>
                  )}
                </div>

                <div className="kino-preview-info">
                  {activeUrlPreview.title ? (
                    <div className="kino-preview-title-line">
                      <p
                        className="kino-preview-title kino-field-reveal"
                        title={activeUrlPreview.title}
                      >
                        {activeUrlPreview.title}
                      </p>
                      {activeCoflix?.originalTitle && (
                        <span
                          className="kino-preview-orig-title kino-field-reveal"
                          title={activeCoflix.originalTitle}
                        >
                          {activeCoflix.originalTitle}
                        </span>
                      )}
                    </div>
                  ) : (
                    <span className="kino-skeleton kino-skeleton-title" aria-hidden="true" />
                  )}

                  <div className="kino-preview-meta">
                    <SourceBadge
                      url={activeUrlPreview.url}
                      extractor={activeUrlPreview.extractor}
                      referer={activeUrlPreview.referer}
                      showLabel
                    />

                    {activeCoflix?.rating && activeCoflix.rating > 0 && (
                      <span className="kino-preview-meta-item is-rating kino-field-reveal">
                        <UiIcon name="star" size={11} />
                        <span>{activeCoflix.rating.toFixed(1)}</span>
                      </span>
                    )}

                    {isCoflixSeriesPreview && activeCoflix && (
                      <>
                        <span className="kino-preview-meta-item kino-field-reveal">
                          <UiIcon name="layers" size={11} />
                          <span>{t.input.seasonsCount(activeCoflix.seasonCount)}</span>
                        </span>
                        <span className="kino-preview-meta-item kino-field-reveal">
                          <UiIcon name="film" size={11} />
                          <span>{t.input.episodesCount(activeCoflix.episodeCount)}</span>
                        </span>
                      </>
                    )}

                    {isYoutubePlaylistPreview && activeYoutubePlaylist && (
                      <span className="kino-preview-meta-item kino-field-reveal">
                        <UiIcon name="list-check" size={11} />
                        <span>
                          {t.input.ytPlaylistVideosCount(activeYoutubePlaylist.items.length)}
                        </span>
                      </span>
                    )}

                    {!isCoflixSeriesPreview && !isYoutubePlaylistPreview && isSeriesPreview && (
                      <span className="kino-preview-meta-item kino-field-reveal">
                        <UiIcon name="film" size={11} />
                        <span>{t.input.episodesCount(activeEpisodes.length)}</span>
                      </span>
                    )}

                    {!isSeriesPreview && (previewDuration ? (
                      <span className="kino-preview-meta-item kino-field-reveal">
                        <UiIcon name="clock" size={12} />
                        <span>{previewDuration}</span>
                      </span>
                    ) : activeUrlPreview.probing ? (
                      <span className="kino-skeleton kino-skeleton-meta-sm" aria-hidden="true" />
                    ) : null)}

                    {!isSeriesPreview && (previewSizeLabel ? (
                      <span className="kino-preview-meta-item kino-field-reveal">
                        <UiIcon name="disk" size={11} />
                        <span>{previewSizeLabel}</span>
                      </span>
                    ) : activeUrlPreview.probing ? (
                      <span className="kino-skeleton kino-skeleton-meta-md" aria-hidden="true" />
                    ) : null)}

                    {activeUrlPreview.uploader ? (
                      <span
                        className="kino-preview-meta-text kino-field-reveal"
                        title={activeUrlPreview.uploader}
                      >
                        {activeUrlPreview.uploader}
                      </span>
                    ) : activeUrlPreview.releaseYear ? (
                      <span className="kino-preview-meta-item kino-field-reveal">
                        <UiIcon name="calendar" size={12} />
                        <span>{activeUrlPreview.releaseYear}</span>
                      </span>
                    ) : activeUrlPreview.probing ? (
                      <span className="kino-skeleton kino-skeleton-meta-lg" aria-hidden="true" />
                    ) : null}

                    {activeCoflix && activeCoflix.genres.length > 0 && (
                      <span
                        className="kino-preview-meta-item kino-preview-meta-genres kino-field-reveal"
                        title={activeCoflix.genres.join(", ")}
                      >
                        <UiIcon name="theater-masks" size={11} />
                        <span>{activeCoflix.genres.slice(0, 3).join(", ")}</span>
                      </span>
                    )}
                  </div>

                  {activeCoflix?.description && (
                    <p
                      className="kino-preview-synopsis kino-field-reveal"
                      title={activeCoflix.description}
                    >
                      {activeCoflix.description}
                    </p>
                  )}
                </div>

                <div className="kino-preview-right">
                  {isProbedSeries && selectedEpisodesCount > 0 && (
                    <span className="kino-send-count-pill" aria-hidden="true">
                      {selectedEpisodesCount}
                    </span>
                  )}
                  {previewSendButton}
                </div>
              </div>

              {activeCoflix && (
                <CoflixPanel
                  coflix={activeCoflix}
                  showPreview={showPreview}
                  isDisabled={isDisabled}
                  selectedMovieServerIndex={coflixMovieServerIdx}
                  onSelectMovieServer={setCoflixMovieServerIdx}
                  activeSeason={coflixActiveSeason}
                  onChangeSeason={handleCoflixChangeSeason}
                  selectedEpisodeKeys={coflixSelectedKeys}
                  episodeServerOverrides={coflixServerOverrides}
                  preferredLang={coflixPrefLang}
                  preferredHost={coflixPrefHost}
                  resolvingEpisodeKey={coflixResolvingEpKey}
                  onToggleEpisode={handleCoflixToggleEpisode}
                  onToggleSeasonAll={handleCoflixToggleSeasonAll}
                  onSelectEntireSeries={handleCoflixSelectEntireSeries}
                  onClearAllEpisodes={handleCoflixClearAllEpisodes}
                  onSelectEpisodeServer={handleCoflixSelectEpisodeServer}
                  onRequestEpisodeServers={handleCoflixRequestEpisodeServers}
                  onApplyPreset={handleCoflixApplyPreset}
                />
              )}

              {isYoutubePlaylistPreview && activeYoutubePlaylist && (
                <YoutubePlaylistPanel
                  playlist={activeYoutubePlaylist}
                  showPreview={showPreview}
                  isDisabled={isDisabled}
                  selectedIds={ytPlaylistSelectedIds}
                  onToggleVideo={handleYtPlaylistToggleVideo}
                  onSetSelection={setYtPlaylistSelectedIds}
                />
              )}

              {!activeCoflix && !isYoutubePlaylistPreview && isSeriesPreview && (
                <div className="kino-episodes-section">
                  <div className="kino-episodes-head">
                    <span className="kino-episodes-count">
                      {selectedEpisodesCount} / {activeEpisodes.length}
                    </span>
                    <button
                      type="button"
                      className="kino-episodes-toggle"
                      tabIndex={showPreview ? 0 : -1}
                      disabled={isDisabled}
                      onClick={toggleSelectAllEpisodes}
                    >
                      {selectedEpisodesCount === activeEpisodes.length
                        ? t.input.deselectAllEpisodes
                        : t.input.selectAllEpisodes}
                    </button>
                  </div>

                  <ul
                    className="kino-episodes-list kino-scroll"
                    data-lenis-prevent
                    aria-label={t.input.episodesListAria}
                  >
                    {activeEpisodes.map((ep) => {
                      const isSelected = selectedEpisodeIds.has(ep.lecteurId);
                      const epDuration = formatDuration(ep.durationSecs ?? null, lang);
                      const epBytes = resolveEpisodeEstimatedBytes(
                        ep,
                        probed && activeUrlPreview.url === probed.url ? probed : null,
                        mode,
                        activeQuality,
                        activeFps,
                        format,
                        audioBitrate
                      );
                      const epSizeLabel = formatFileSize(epBytes, lang);
                      const isMetaLoading = !ep.metaProbed && !epDuration && !epSizeLabel;
                      const cbId = `sc-ep-${uid}-${ep.lecteurId}`;
                      return (
                        <li
                          key={ep.lecteurId}
                          className={`kino-episode-row ${isSelected ? "is-selected" : ""}`}
                        >
                          <label htmlFor={cbId} className="kino-episode-select-label">
                            <input
                              id={cbId}
                              type="checkbox"
                              className="kino-select-checkbox"
                              checked={isSelected}
                              disabled={isDisabled}
                              tabIndex={showPreview ? 0 : -1}
                              onChange={() => toggleEpisodeSelection(ep.lecteurId)}
                            />
                            <span className="kino-episode-badge">
                              {formatEpisodeBadge(ep.number)}
                            </span>

                            <span className="kino-episode-meta">
                              {isMetaLoading ? (
                                <>
                                  <span
                                    className="kino-skeleton kino-skeleton-ep-dur"
                                    aria-hidden="true"
                                  />
                                  <span
                                    className="kino-skeleton kino-skeleton-ep-size"
                                    aria-hidden="true"
                                  />
                                </>
                              ) : (
                                <>
                                  {epDuration && (
                                    <span className="kino-episode-meta-item kino-field-reveal">
                                      <UiIcon name="clock" size={11} />
                                      <span>{epDuration}</span>
                                    </span>
                                  )}
                                  {epSizeLabel && (
                                    <span className="kino-episode-meta-item kino-field-reveal">
                                      <UiIcon name="disk" size={10.5} />
                                      <span>{epSizeLabel}</span>
                                    </span>
                                  )}
                                </>
                              )}
                            </span>
                          </label>
                        </li>
                      );
                    })}
                  </ul>
                </div>
              )}

              {previewOptionsFooter}
            </div>
          )}
          </div>
          </Liquid.Item>
        </div>
      </div>

      <Liquid.Item observe radius={20}>
      <form
        className={`kino-input-card ${isBusy ? "is-probing" : ""} ${hasReadySubmission ? "is-ready" : ""} ${showErrorPreview ? "is-error" : ""} ${dragActive ? "is-drag-active" : ""}`}
        onSubmit={handleFormSubmit}
        onFocus={() => setInputFocused(true)}
        onBlur={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
            setInputFocused(false);
          }
        }}
        noValidate
      >
        <div className={`kino-input-drop-overlay ${dragActive ? "is-visible" : ""}`} aria-hidden={!dragActive}>
          <UiIcon name="exchange" size={16} />
          <span>{t.input.dropInlineHint}</span>
        </div>

        <div className="kino-input-row">
          <div className="kino-input-left">
            <button
              type="button"
              className={`kino-add-file-btn ${isLocalMode ? "is-active" : ""}`}
              disabled={isDisabled || localProbing}
              onClick={onBrowseLocalFiles}
              title={isLocalMode ? t.input.addFileTitleMore : t.input.addFileTitleIdle}
              aria-label={t.input.addFileAria}
            >
              <UiIcon name="plus-small" size={20} />
            </button>

            <input
              ref={inputRef}
              type="url"
              className="kino-url-input"
              value={url}
              disabled={isDisabled}
              onChange={(e) => handleUrlChange(e.target.value)}
              onPaste={handleNativePaste}
              onContextMenu={handleRightClickPaste}
              placeholder={inputPlaceholder}
              title={t.input.inputTitle}
              aria-label={t.input.inputAria}
              autoComplete="off"
              spellCheck={false}
            />
          </div>
        </div>
      </form>
      </Liquid.Item>
      </LiquidGlassGroup>
    </div>
  );
});
