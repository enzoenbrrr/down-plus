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
  type MouseEvent,
} from "react";
import gsap from "gsap";
import { Flip } from "gsap/Flip";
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
  type ConversionRequest,
  type DownloadRequest,
  type LocalMediaInfo,
  type MediaMode,
  type ProbePartial,
  type ProbedMedia,
} from "../types/kino";
import {
  formatDuration,
  formatFileSize,
  formatFpsLabel,
  formatQualityLabel,
} from "../utils/formatters";
import { isTauriRuntime, probeMedia, subscribeProbePartial } from "../utils/tauriBridge";
import { SourceBadge } from "./SourceBadge";
import { UiIcon } from "./UiIcon";

gsap.registerPlugin(Flip);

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

const STANDARD_LOWER_QUALITIES = ["4K", "2K", "HD", "720p", "480p", "360p"] as const;
const STANDARD_LOWER_FPS = ["60 IPS", "30 IPS", "24 IPS"] as const;

function getQualityRank(label: string): number {
  return QUALITY_RANK[label.toUpperCase()] ?? 0;
}

function getFpsRank(label: string): number {
  const m = label.match(/^(\d+)/);
  return m ? Number(m[1]) : 0;
}

/** Merges detected native qualities with standard lower resolution tiers below the video's max. */
function buildExpandedQualities(
  detected: string[] | null | undefined,
  maxQuality: string | null | undefined
): string[] | null {
  if (!detected || detected.length === 0) return null;
  const maxRank = Math.max(
    getQualityRank(maxQuality ?? ""),
    ...detected.map((q) => getQualityRank(q))
  );
  const set = new Set<string>(detected);
  for (const q of STANDARD_LOWER_QUALITIES) {
    const r = getQualityRank(q);
    if (r > 0 && r < maxRank) {
      set.add(q);
    }
  }
  return Array.from(set).sort((a, b) => getQualityRank(b) - getQualityRank(a));
}

/** Merges detected native framerates with standard lower tiers (e.g. 30 IPS, 24 IPS) below max. */
function buildExpandedFps(
  detectedForQuality: string[] | null | undefined,
  allDetectedFps: string[] | null | undefined,
  maxFps: string | null | undefined
): string[] | null {
  const pool =
    detectedForQuality && detectedForQuality.length > 0
      ? detectedForQuality
      : allDetectedFps && allDetectedFps.length > 0
        ? allDetectedFps
        : null;
  if (!pool) return null;
  const maxRank = Math.max(getFpsRank(maxFps ?? ""), ...pool.map((f) => getFpsRank(f)));
  const set = new Set<string>(pool);
  for (const f of STANDARD_LOWER_FPS) {
    const r = getFpsRank(f);
    if (r > 0 && r < maxRank) {
      set.add(f);
    }
  }
  return Array.from(set).sort((a, b) => getFpsRank(b) - getFpsRank(a));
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
  const [previewImgErr, setPreviewImgErr] = useState(false);
  const [previewImgLoaded, setPreviewImgLoaded] = useState(false);

  const [activeQuality, setActiveQuality] = useState<string>(quality);
  const [activeFps, setActiveFps] = useState<string>(fps);

  // Local media conversion options (shown inside the exact same bottom popover bar)
  const [convFormat, setConvFormat] = useState<string>(defaultVideoFormat || "MP4");
  const [convVideoQuality, setConvVideoQuality] = useState<string>("Originale");
  const [convAudioBitrate, setConvAudioBitrate] = useState<string>(audioBitrate || "320 kbps");
  const [convSaveNextToSource, setConvSaveNextToSource] = useState<boolean>(false);
  const [userPickedConvFormat, setUserPickedConvFormat] = useState<boolean>(false);

  const inputRef = useRef<HTMLInputElement>(null);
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

  const uid = useId().replace(/:/g, "");
  const gooFillFilterId = `kino-goo-fill-${uid}`;
  const gooStrokeFilterId = `kino-goo-stroke-${uid}`;
  const qualityPopId = `pop-q-${uid}`;
  const fpsPopId = `pop-f-${uid}`;
  const formatPopId = `pop-fmt-${uid}`;
  const destPopId = `pop-dest-${uid}`;

  const stackRef = useRef<HTMLDivElement>(null);
  const previewSlotRef = useRef<HTMLDivElement>(null);
  const previewInnerRef = useRef<HTMLDivElement>(null);
  const inputCardRef = useRef<HTMLFormElement>(null);
  const gooFillStageRef = useRef<HTMLDivElement>(null);
  const gooStrokeStageRef = useRef<HTMLDivElement>(null);
  const gooFillPreviewRef = useRef<HTMLDivElement>(null);
  const gooFillBridgeRef = useRef<HTMLDivElement>(null);
  const gooFillInputRef = useRef<HTMLDivElement>(null);
  const gooStrokePreviewRef = useRef<HTMLDivElement>(null);
  const gooStrokeBridgeRef = useRef<HTMLDivElement>(null);
  const gooStrokeInputRef = useRef<HTMLDivElement>(null);
  const liquidTlRef = useRef<gsap.core.Timeline | null>(null);
  const didMountPreviewRef = useRef(false);
  const prevShowPreviewRef = useRef(false);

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
      setPreviewImgErr(false);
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

  const hasReadyUrlMetadata = Boolean(
    !isLocalMode && probed && probedInputUrlRef.current === trimmed && !probing && !submitting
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

  const realQualities = buildExpandedQualities(probed?.availableQualities, probed?.maxQuality);

  const qualityChoices: string[] = realQualities
    ? ["Max", ...realQualities]
    : [...VIDEO_QUALITIES];

  const effectiveQualityForFps =
    activeQuality === "Max" ? probed?.maxQuality ?? null : activeQuality;

  const detectedFpsForQuality =
    probed && effectiveQualityForFps && probed.fpsByQuality[effectiveQualityForFps]?.length
      ? probed.fpsByQuality[effectiveQualityForFps]
      : null;

  const realFpsForQuality = buildExpandedFps(
    detectedFpsForQuality,
    probed?.availableFps,
    (detectedFpsForQuality && detectedFpsForQuality[0]) || probed?.maxFps
  );

  const fpsChoices: string[] = realFpsForQuality
    ? ["Max", ...realFpsForQuality]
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
    setPreviewImgErr(false);
    setPreviewImgLoaded(false);
    setActiveQuality(quality);
    setActiveFps(fps);
    if (isLocalMode) {
      onClearLocalFiles();
    }
    inputRef.current?.focus();
  }

  const runAutoProbe = useCallback(
    (targetUrl: string): Promise<ProbedMedia> => {
      const cleaned = cleanUrl(targetUrl);
      const seq = ++probeSeqRef.current;
      lastProbedUrlRef.current = cleaned;
      setProbing(true);
      setProbingUrl(cleaned);
      setPartialProbe(null);
      setProbed(null);
      probedInputUrlRef.current = null;
      setProbeError(null);
      setPreviewImgErr(false);
      setPreviewImgLoaded(false);

      const promise = probeMedia(cleaned)
        .then((result) => {
          if (probeSeqRef.current === seq) {
            probedInputUrlRef.current = cleaned;
            setProbed(result);
            setPartialProbe(null);
            setProbeError(null);
            const expandedQ = buildExpandedQualities(
              result.availableQualities,
              result.maxQuality
            );
            if (expandedQ && expandedQ.length > 0) {
              const nextQ = pickClosestOption(quality, expandedQ, getQualityRank);
              setActiveQuality(nextQ);

              const lookupQ = nextQ === "Max" ? result.maxQuality : nextQ;
              const expandedF = buildExpandedFps(
                lookupQ ? result.fpsByQuality[lookupQ] : null,
                result.availableFps,
                (lookupQ && result.fpsByQuality[lookupQ]?.[0]) || result.maxFps
              );
              if (expandedF && expandedF.length > 0) {
                const nextF = pickClosestOption(fps, expandedF, getFpsRank);
                setActiveFps(nextF);
              }
            }
            setProbing(false);
            setProbingUrl(null);
            inFlightRef.current = null;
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
    [quality, fps, t]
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
      const expandedF = buildExpandedFps(
        lookupQ ? probed.fpsByQuality[lookupQ] : null,
        probed.availableFps,
        (lookupQ && probed.fpsByQuality[lookupQ]?.[0]) || probed.maxFps
      );
      if (expandedF && expandedF.length > 0) {
        setActiveFps(pickClosestOption(activeFps, expandedF, getFpsRank));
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

  async function handleFormSubmit(e: FormEvent) {
    e.preventDefault();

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
      if (isValidProbeableUrl(trimmed) && !probing && !submitting) {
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
      const expandedQ = buildExpandedQualities(media.availableQualities, media.maxQuality);
      const finalQuality =
        mode === "audio"
          ? isLosslessAudio
            ? "Lossless"
            : audioBitrate
          : activeQuality === "Max"
            ? "Max"
            : expandedQ && expandedQ.length > 0
              ? pickClosestOption(activeQuality, expandedQ, getQualityRank)
              : activeQuality;

      const lookupQ = finalQuality === "Max" ? media.maxQuality : finalQuality;
      const expandedF = buildExpandedFps(
        lookupQ ? media.fpsByQuality[lookupQ] : null,
        media.availableFps,
        (lookupQ && media.fpsByQuality[lookupQ]?.[0]) || media.maxFps
      );

      const finalFps =
        mode === "audio"
          ? "Audio"
          : activeFps === "Max"
            ? "Max"
            : expandedF && expandedF.length > 0
              ? pickClosestOption(activeFps, expandedF, getFpsRank)
              : activeFps;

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
  useEffect(() => {
    setPreviewImgErr(false);
    setPreviewImgLoaded(false);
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

  const sendTitle = isLocalMode
    ? hasReadyLocalFiles
      ? localFiles.length === 1
        ? t.input.sendConvertSingle(convFormat)
        : t.input.sendConvertMulti(localFiles.length)
      : t.input.sendProbingFiles
    : hasReadyUrlMetadata
      ? t.input.sendDownload
      : probing
        ? t.input.sendProbing
        : t.input.sendWaiting;

  // Organic Dynamic-Island liquid dissociation & re-absorption (GSAP + FLIP + Dual-Layer SVG Gooey)
  // Both cards keep their true backdrop-filter blur & glass fill on EVERY frame;
  // during the brief merged-neck phase, the gooey fill layer bridges the concave neck behind
  // and the gooey 1px stroke layer draws a single crisp continuous outline in front!
  useLayoutEffect(() => {
    const stack = stackRef.current;
    const previewSlot = previewSlotRef.current;
    const previewInner = previewInnerRef.current;
    const inputCard = inputCardRef.current;
    const gooFillStage = gooFillStageRef.current;
    const gooStrokeStage = gooStrokeStageRef.current;
    const gooFillPreview = gooFillPreviewRef.current;
    const gooFillBridge = gooFillBridgeRef.current;
    const gooFillInput = gooFillInputRef.current;
    const gooStrokePreview = gooStrokePreviewRef.current;
    const gooStrokeBridge = gooStrokeBridgeRef.current;
    const gooStrokeInput = gooStrokeInputRef.current;
    if (
      !stack ||
      !previewSlot ||
      !previewInner ||
      !inputCard ||
      !gooFillStage ||
      !gooStrokeStage ||
      !gooFillPreview ||
      !gooFillBridge ||
      !gooFillInput ||
      !gooStrokePreview ||
      !gooStrokeBridge ||
      !gooStrokeInput
    ) {
      return;
    }

    const gooStages = [gooFillStage, gooStrokeStage];
    const gooPreviews = [gooFillPreview, gooStrokePreview];
    const gooBridges = [gooFillBridge, gooStrokeBridge];
    const gooInputs = [gooFillInput, gooStrokeInput];

    // Initial mount: snap to initial open/closed state without a startup flicker
    if (!didMountPreviewRef.current) {
      didMountPreviewRef.current = true;
      prevShowPreviewRef.current = showPreview;
      previewSlot.classList.toggle("is-open", showPreview);
      gsap.set(gooStages, { autoAlpha: 0 });
      gsap.set(previewInner, {
        opacity: showPreview ? 1 : 0,
        y: 0,
        scaleX: 1,
        scaleY: 1,
      });
      return;
    }

    if (prevShowPreviewRef.current === showPreview) {
      return;
    }
    prevShowPreviewRef.current = showPreview;

    if (liquidTlRef.current) {
      liquidTlRef.current.kill();
      liquidTlRef.current = null;
    }

    const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (reducedMotion) {
      stack.classList.remove("is-liquid-merged");
      previewSlot.classList.toggle("is-open", showPreview);
      gsap.set(gooStages, { autoAlpha: 0 });
      gsap.set(previewInner, { clearProps: "transform,borderRadius", opacity: showPreview ? 1 : 0 });
      gsap.set(inputCard, { clearProps: "transform" });
      return;
    }

    const LIQUID_TIME_SCALE = 1;

    const heroTitle = stack.closest(".hero-center")?.querySelector<HTMLElement>(".hero-title") ?? null;

    const syncGooGeometry = () => {
      const stackRect = stack.getBoundingClientRect();
      const previewRect = previewSlot.getBoundingClientRect();
      const inputRect = inputCard.getBoundingClientRect();
      const previewTop = previewRect.top - stackRect.top;
      const previewH = Math.max(58, previewRect.height);
      const inputTop = inputRect.top - stackRect.top;
      const inputH = Math.max(82, inputRect.height);
      const bridgeWidth = Math.min(180, Math.max(116, stackRect.width * 0.3));

      gsap.set(gooPreviews, {
        top: previewTop,
        height: previewH,
        left: 0,
        right: 0,
      });
      gsap.set(gooInputs, {
        top: inputTop,
        height: inputH,
        left: 0,
        right: 0,
      });
      gsap.set(gooBridges, {
        top: inputTop - 16,
        height: 36,
        width: bridgeWidth,
        left: "50%",
        xPercent: -50,
      });

      return { previewH };
    };

    const finishLiquid = (isOpen: boolean) => {
      stack.classList.remove("is-liquid-merged");
      gsap.set(gooStages, { autoAlpha: 0 });
      gsap.set(previewInner, { clearProps: "transform,borderRadius", opacity: isOpen ? 1 : 0 });
      gsap.set(inputCard, { clearProps: "transform" });
      gsap.set(stack, { clearProps: "transform" });
      if (heroTitle) gsap.set(heroTitle, { clearProps: "transform" });
      liquidTlRef.current = null;
    };

    if (showPreview) {
      // 1. FLIP First: capture pre-open vertical positions
      const firstInputTop = inputCard.getBoundingClientRect().top;
      const firstTitleTop = heroTitle ? heroTitle.getBoundingClientRect().top : 0;

      // 2. Expand slot synchronously before paint & measure resting geometry
      previewSlot.classList.add("is-open");
      gsap.set(stack, { clearProps: "transform" });
      gsap.set(previewInner, { clearProps: "transform,borderRadius" });
      gsap.set(inputCard, { clearProps: "transform" });
      if (heroTitle) gsap.set(heroTitle, { clearProps: "transform" });
      const { previewH } = syncGooGeometry();

      const previewContent = previewInner.querySelectorAll<HTMLElement>(
        ".kino-preview-thumb, .kino-preview-error-icon, .kino-preview-info, .kino-preview-right, .kino-preview-multi-head, .kino-preview-multi-list"
      );

      // 3. FLIP Invert & Play: smooth vertical centering glide without height clamping
      const deltaInputY = firstInputTop - inputCard.getBoundingClientRect().top;
      if (Math.abs(deltaInputY) > 0.5) {
        gsap.fromTo(
          stack,
          { y: deltaInputY },
          { y: 0, duration: 0.9 / LIQUID_TIME_SCALE, ease: "power3.out", overwrite: "auto" }
        );
      }
      if (heroTitle) {
        const deltaTitleY = firstTitleTop - heroTitle.getBoundingClientRect().top;
        if (Math.abs(deltaTitleY) > 0.5) {
          gsap.fromTo(
            heroTitle,
            { y: deltaTitleY },
            { y: 0, duration: 0.9 / LIQUID_TIME_SCALE, ease: "power3.out", overwrite: "auto" }
          );
        }
      }

      // 4. Unified border handoff while merged; real cards KEEP their backdrop-filter blur & fill!
      stack.classList.add("is-liquid-merged");

      const tl = gsap.timeline({
        onComplete: () => {
          gsap.set(previewContent, { clearProps: "opacity" });
          finishLiquid(true);
        },
      });
      tl.timeScale(LIQUID_TIME_SCALE);
      liquidTlRef.current = tl;

      const previewGroup = [...gooPreviews, previewInner];
      const inputGroup = [...gooInputs, inputCard];

      tl.set(gooStages, { autoAlpha: 1 })
        .set(previewGroup, {
          y: previewH + 14,
          scaleX: 0.34,
          scaleY: 0.44,
          borderRadius: 30,
          transformOrigin: "50% 100%",
        })
        // Real preview card stays visible from frame 0 so its true glass blur is ALWAYS active;
        // only its inner text/thumb fades in once the droplet expands!
        .set(previewInner, { opacity: 1 })
        .set(previewContent, { opacity: 0 })
        .set(gooBridges, {
          y: 12,
          scaleX: 1.05,
          scaleY: 0.45,
          opacity: 1,
          transformOrigin: "50% 100%",
        })
        .set(inputGroup, {
          y: 0,
          scaleX: 1,
          scaleY: 1,
          transformOrigin: "50% 0%",
        })
        // Phase 1 (0.00 -> 0.36): Compact droplet buds up from the top of the input (stays narrow!)
        .to(
          previewGroup,
          {
            y: 4,
            scaleX: 0.44,
            scaleY: 0.84,
            borderRadius: 28,
            duration: 0.36,
            ease: "power2.out",
          },
          0
        )
        .to(
          gooBridges,
          {
            y: -4,
            scaleX: 0.46,
            scaleY: 1.5,
            duration: 0.3,
            ease: "power2.out",
          },
          0
        )
        .to(
          inputGroup,
          {
            scaleY: 1.016,
            y: -1,
            duration: 0.24,
            ease: "power2.out",
          },
          0
        )
        // Phase 2 (0.26 -> 0.44): Liquid bridge pinches & snaps cleanly -> droplet is now DISSOCIATED!
        .to(
          gooBridges,
          {
            scaleX: 0.03,
            scaleY: 1.85,
            y: -12,
            opacity: 0,
            duration: 0.18,
            ease: "power3.in",
          },
          0.26
        )
        .to(
          inputGroup,
          {
            scaleY: 1,
            y: 0,
            duration: 0.46,
            ease: "elastic.out(1, 0.66)",
          },
          0.32
        )
        // Instant clean handoff back to native borders the moment the two droplets separate!
        .add(() => {
          stack.classList.remove("is-liquid-merged");
          gsap.set(gooStages, { autoAlpha: 0 });
        }, 0.43)
        // Phase 3 (0.44 -> 0.96): ONLY AFTER dissociation, the compact droplet expands to full card size!
        .to(
          previewInner,
          {
            y: 0,
            scaleX: 1,
            scaleY: 1,
            borderRadius: 16,
            duration: 0.56,
            ease: "elastic.out(1, 0.78)",
          },
          0.44
        )
        .to(
          previewContent,
          {
            opacity: 1,
            duration: 0.28,
            ease: "power2.out",
          },
          0.52
        );
    } else {
      // Closing (exact reverse!):
      // 1. Card contracts into a compact droplet while still detached (with native glass & borders!)
      // 2. Compact droplet dives down, reconnects liquid bridge, and re-absorbs into the input
      const { previewH } = syncGooGeometry();
      const previewContent = previewInner.querySelectorAll<HTMLElement>(
        ".kino-preview-thumb, .kino-preview-error-icon, .kino-preview-info, .kino-preview-right, .kino-preview-multi-head, .kino-preview-multi-list"
      );

      const tl = gsap.timeline({
        onComplete: () => {
          gsap.set(previewContent, { clearProps: "opacity" });
          finishLiquid(false);
        },
      });
      tl.timeScale(LIQUID_TIME_SCALE);
      liquidTlRef.current = tl;

      const previewGroup = [...gooPreviews, previewInner];
      const inputGroup = [...gooInputs, inputCard];

      tl.set(gooStages, { autoAlpha: 0 })
        .set(previewGroup, {
          y: 0,
          scaleX: 1,
          scaleY: 1,
          borderRadius: 16,
          transformOrigin: "50% 100%",
        })
        .set(gooBridges, {
          y: -10,
          scaleX: 0.05,
          scaleY: 1.5,
          opacity: 0,
          transformOrigin: "50% 100%",
        })
        .set(inputGroup, {
          y: 0,
          scaleX: 1,
          scaleY: 1,
          transformOrigin: "50% 0%",
        })
        // Phase 1: Fade inner content & contract full card into a compact detached droplet
        .to(
          previewContent,
          {
            opacity: 0,
            duration: 0.14,
            ease: "power2.in",
          },
          0
        )
        .to(
          previewGroup,
          {
            y: 4,
            scaleX: 0.44,
            scaleY: 0.84,
            borderRadius: 28,
            duration: 0.26,
            ease: "power2.inOut",
          },
          0
        )
        // Phase 2: Hand off borders to unified gooey shell & pull liquid neck as droplet dives in
        .add(() => {
          stack.classList.add("is-liquid-merged");
          gsap.set(gooStages, { autoAlpha: 1 });
        }, 0.25)
        .to(
          gooBridges,
          {
            opacity: 1,
            scaleX: 0.6,
            scaleY: 1.4,
            y: -2,
            duration: 0.12,
            ease: "power2.out",
          },
          0.26
        )
        .to(
          previewGroup,
          {
            y: previewH + 14,
            scaleX: 0.34,
            scaleY: 0.44,
            borderRadius: 30,
            duration: 0.28,
            ease: "power3.in",
          },
          0.26
        )
        .to(
          gooBridges,
          {
            scaleX: 1.05,
            scaleY: 0.45,
            y: 12,
            opacity: 0,
            duration: 0.14,
            ease: "power2.in",
          },
          0.38
        )
        .to(
          inputGroup,
          {
            scaleY: 0.982,
            y: 1.5,
            duration: 0.12,
            ease: "power2.out",
          },
          0.4
        )
        .add(() => {
          const firstInputTop = inputCard.getBoundingClientRect().top;
          const firstTitleTop = heroTitle ? heroTitle.getBoundingClientRect().top : 0;
          stack.classList.remove("is-liquid-merged");
          gsap.set(gooStages, { autoAlpha: 0 });
          previewSlot.classList.remove("is-open");
          const deltaInputY = firstInputTop - inputCard.getBoundingClientRect().top;
          if (Math.abs(deltaInputY) > 0.5) {
            gsap.fromTo(
              stack,
              { y: deltaInputY },
              { y: 0, duration: 0.56 / LIQUID_TIME_SCALE, ease: "power3.out", overwrite: "auto" }
            );
          }
          if (heroTitle) {
            const deltaTitleY = firstTitleTop - heroTitle.getBoundingClientRect().top;
            if (Math.abs(deltaTitleY) > 0.5) {
              gsap.fromTo(
                heroTitle,
                { y: deltaTitleY },
                { y: 0, duration: 0.56 / LIQUID_TIME_SCALE, ease: "power3.out", overwrite: "auto" }
              );
            }
          }
        }, 0.52)
        .to(
          inputCard,
          {
            scaleY: 1,
            y: 0,
            duration: 0.46,
            ease: "elastic.out(1, 0.7)",
          },
          0.52
        );
    }

    return () => {
      stack.classList.remove("is-liquid-merged");
      if (liquidTlRef.current) {
        liquidTlRef.current.kill();
        liquidTlRef.current = null;
      }
    };
  }, [showPreview]);

  return (
    <div ref={stackRef} className="kino-input-stack">
      <svg className="kino-gooey-defs" aria-hidden="true" focusable="false">
        <defs>
          {/* Back fill layer: bridges the concave gap between cards with the exact smoked glass tint */}
          <filter
            id={gooFillFilterId}
            x="-12%"
            y="-45%"
            width="124%"
            height="190%"
            colorInterpolationFilters="sRGB"
          >
            <feGaussianBlur in="SourceGraphic" stdDeviation="11" result="blur" />
            <feColorMatrix
              in="blur"
              mode="matrix"
              values="1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 26 -11"
              result="goo"
            />
            <feFlood
              floodColor={showErrorPreview ? "#1a1214" : "#141414"}
              floodOpacity={showErrorPreview ? "0.52" : "0.34"}
              result="fillColor"
            />
            <feComposite in="fillColor" in2="goo" operator="in" />
          </filter>

          {/* Front outline layer: 100% transparent interior + razor-sharp 1px continuous liquid border */}
          <filter
            id={gooStrokeFilterId}
            x="-12%"
            y="-45%"
            width="124%"
            height="190%"
            colorInterpolationFilters="sRGB"
          >
            <feGaussianBlur in="SourceGraphic" stdDeviation="11" result="blur" />
            <feColorMatrix
              in="blur"
              mode="matrix"
              values="1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 26 -11"
              result="goo"
            />
            <feMorphology in="goo" operator="erode" radius="1" result="inner" />
            <feComposite in="goo" in2="inner" operator="out" result="ring" />
            <feFlood
              floodColor={showErrorPreview ? "#ff7a7a" : "#ffffff"}
              floodOpacity={showErrorPreview ? "0.2" : "0.085"}
              result="strokeColor"
            />
            <feComposite in="strokeColor" in2="ring" operator="in" />
          </filter>
        </defs>
      </svg>

      {/* Back gooey glass bridge (behind cards, never covers backdrop-filter or text) */}
      <div
        ref={gooFillStageRef}
        className="kino-gooey-stage is-fill"
        style={{ filter: `url(#${gooFillFilterId})` }}
        aria-hidden="true"
      >
        <div ref={gooFillPreviewRef} className="kino-goo-blob kino-goo-preview" />
        <div ref={gooFillBridgeRef} className="kino-goo-blob kino-goo-bridge" />
        <div ref={gooFillInputRef} className="kino-goo-blob kino-goo-input" />
      </div>

      {/* Front gooey 1px outline (in front of cards, transparent interior -> crisp border + crisp blur!) */}
      <div
        ref={gooStrokeStageRef}
        className="kino-gooey-stage is-stroke"
        style={{ filter: `url(#${gooStrokeFilterId})` }}
        aria-hidden="true"
      >
        <div ref={gooStrokePreviewRef} className="kino-goo-blob kino-goo-preview" />
        <div ref={gooStrokeBridgeRef} className="kino-goo-blob kino-goo-bridge" />
        <div ref={gooStrokeInputRef} className="kino-goo-blob kino-goo-input" />
      </div>

      <div
        ref={previewSlotRef}
        className="kino-preview-slot"
        aria-hidden={!showPreview}
        {...(!showPreview ? ({ inert: "" } as Record<string, string>) : {})}
      >
        <div ref={previewInnerRef} className="kino-preview-slot-inner">
          {activePreviewKind === "local" && singleLocalFile && singleLocalMeta && (
            <div className="kino-preview-card" aria-live="polite">
              <div className={`kino-preview-thumb ${singleLocalThumbVariant}`}>
                {singleLocalFile.thumbnail && !previewImgErr ? (
                  <img
                    src={singleLocalFile.thumbnail}
                    alt=""
                    className="kino-preview-thumb-img"
                    onError={() => setPreviewImgErr(true)}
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
                <SourceBadge
                  url={singleLocalFile.path}
                  extractor="Convertisseur"
                  showLabel={false}
                />
                <button
                  type="button"
                  className="kino-preview-clear"
                  tabIndex={showPreview ? 0 : -1}
                  onClick={clearInputAndPreview}
                  title={t.input.clearSelection}
                  aria-label={t.input.removeFileAria}
                >
                  <UiIcon name="cross-small" size={14} />
                </button>
              </div>
            </div>
          )}

          {activePreviewKind === "local" && activeLocalPreviewList.length > 1 && (
            <div className="kino-preview-card is-multi" aria-live="polite">
              <div className="kino-preview-multi-head">
                <div className="kino-preview-multi-title">
                  <SourceBadge
                    url={activeLocalPreviewList[0].path}
                    extractor="Convertisseur"
                    showLabel={false}
                  />
                  <span>{t.input.multiSelectedCount(activeLocalPreviewList.length)}</span>
                </div>
                <button
                  type="button"
                  className="kino-preview-clear"
                  tabIndex={showPreview ? 0 : -1}
                  onClick={clearInputAndPreview}
                  title={t.input.removeAllFiles}
                  aria-label={t.input.removeAllFiles}
                >
                  <UiIcon name="cross-small" size={14} />
                </button>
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
                    onClick={() => runAutoProbe(trimmed).catch(() => {})}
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
              className="kino-preview-card is-probing"
              aria-live="polite"
              aria-busy="true"
              aria-label={t.input.probeProgressAria}
            >
              <div className="kino-preview-thumb is-landscape">
                <span className="kino-skeleton kino-skeleton-fill" aria-hidden="true" />
              </div>

              <div className="kino-preview-info">
                <span className="kino-skeleton kino-skeleton-title" aria-hidden="true" />
                <div className="kino-preview-meta">
                  <span className="kino-skeleton kino-skeleton-meta-sm" aria-hidden="true" />
                  <span className="kino-skeleton kino-skeleton-meta-md" aria-hidden="true" />
                  <span className="kino-skeleton kino-skeleton-meta-lg" aria-hidden="true" />
                </div>
              </div>

              <div className="kino-preview-right">
                <SourceBadge url="local" extractor="Convertisseur" showLabel={false} />
              </div>
            </div>
          )}

          {activePreviewKind === "url" && activeUrlPreview && (
            <div
              className={`kino-preview-card ${activeUrlPreview.probing ? "is-probing" : ""}`}
              aria-live="polite"
              aria-busy={activeUrlPreview.probing || undefined}
            >
              <div className={`kino-preview-thumb ${previewThumbVariant}`}>
                {activeUrlPreview.thumbnail && !previewImgErr ? (
                  <>
                    {!previewImgLoaded && (
                      <span className="kino-skeleton kino-skeleton-fill" aria-hidden="true" />
                    )}
                    <img
                      src={activeUrlPreview.thumbnail}
                      alt=""
                      className={`kino-preview-thumb-img ${previewImgLoaded ? "is-loaded" : "is-loading"}`}
                      onLoad={() => setPreviewImgLoaded(true)}
                      onError={() => setPreviewImgErr(true)}
                    />
                  </>
                ) : activeUrlPreview.probing ? (
                  <span className="kino-skeleton kino-skeleton-fill" aria-hidden="true" />
                ) : (
                  <div className="kino-preview-thumb-fallback kino-field-reveal" aria-hidden="true">
                    {activeUrlPreview.extractor || t.input.mediaFallback}
                  </div>
                )}
              </div>

              <div className="kino-preview-info">
                {activeUrlPreview.title ? (
                  <p
                    className="kino-preview-title kino-field-reveal"
                    title={activeUrlPreview.title}
                  >
                    {activeUrlPreview.title}
                  </p>
                ) : (
                  <span className="kino-skeleton kino-skeleton-title" aria-hidden="true" />
                )}

                <div className="kino-preview-meta">
                  {previewDuration ? (
                    <span className="kino-preview-meta-item kino-field-reveal">
                      <UiIcon name="clock" size={12} />
                      <span>{previewDuration}</span>
                    </span>
                  ) : activeUrlPreview.probing ? (
                    <span className="kino-skeleton kino-skeleton-meta-sm" aria-hidden="true" />
                  ) : null}

                  {previewSizeLabel ? (
                    <span className="kino-preview-meta-item kino-field-reveal">
                      <UiIcon name="disk" size={11} />
                      <span>{previewSizeLabel}</span>
                    </span>
                  ) : activeUrlPreview.probing ? (
                    <span className="kino-skeleton kino-skeleton-meta-md" aria-hidden="true" />
                  ) : null}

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
                </div>
              </div>

              <div className="kino-preview-right">
                <SourceBadge
                  url={activeUrlPreview.url}
                  extractor={activeUrlPreview.extractor}
                  referer={activeUrlPreview.referer}
                  showLabel={false}
                />
                <button
                  type="button"
                  className="kino-preview-clear"
                  tabIndex={showPreview ? 0 : -1}
                  onClick={clearInputAndPreview}
                  title={t.input.clearSelection}
                  aria-label={t.input.clearLinkAria}
                >
                  <UiIcon name="cross-small" size={14} />
                </button>
              </div>
            </div>
          )}
        </div>
      </div>

      <form
        ref={inputCardRef}
        className={`kino-input-card ${isBusy ? "is-probing" : ""} ${hasReadySubmission ? "is-ready" : ""} ${showErrorPreview ? "is-error" : ""} ${dragActive ? "is-drag-active" : ""}`}
        onSubmit={handleFormSubmit}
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

          <button
            type="submit"
            className={`kino-icon-btn kino-send-btn ${hasReadySubmission ? "is-ready" : ""}`}
            disabled={!hasReadySubmission}
            title={sendTitle}
            aria-label={isLocalMode ? t.input.sendAriaConvert : t.input.sendAriaDownload}
          >
            <UiIcon name="arrow-small-right" size={22} className="kino-send-icon" />
          </button>
        </div>

        <div className="kino-input-options">
          <div className="kino-option-pills">
            {isLocalMode ? (
              <>
                {!convTargetIsAudio && hasAnyLocalVideo ? (
                  <>
                    <button
                      type="button"
                      className="kino-option-trigger is-detected"
                      disabled={isDisabled}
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
      </form>
    </div>
  );
});
