export type AppLanguage = "fr" | "en" | "ru";

export const APP_LANGUAGES: ReadonlyArray<{ id: AppLanguage; label: string }> = [
  { id: "fr", label: "Français" },
  { id: "en", label: "English" },
  { id: "ru", label: "Русский" },
];

export type NavSection = "home" | "history" | "settings";

export type MediaMode = "video" | "audio";

export type VideoFormat = "MP4" | "MKV" | "WEBM" | "MOV";
export type AudioFormat = "MP3" | "M4A" | "OPUS" | "WAV" | "FLAC";
export type OutputFormat = VideoFormat | AudioFormat;

export type VideoQuality = "Max" | "8K" | "4K" | "2K" | "HD" | "720p" | "480p" | "360p" | "240p";
export type VideoFps = "Max" | "60 IPS" | "50 IPS" | "30 IPS" | "25 IPS" | "24 IPS";
export type AudioBitrate = "320 kbps" | "256 kbps" | "192 kbps" | "128 kbps";

export const VIDEO_FORMATS: VideoFormat[] = ["MP4", "MKV", "WEBM", "MOV"];
export const AUDIO_FORMATS: AudioFormat[] = ["MP3", "M4A", "OPUS", "WAV", "FLAC"];
export const VIDEO_QUALITIES: VideoQuality[] = ["Max", "4K", "2K", "HD", "720p", "480p", "360p"];
export const CONVERTER_VIDEO_QUALITIES = ["Originale", "4K", "2K", "HD", "720p", "480p"] as const;
export const VIDEO_FPS_OPTIONS: VideoFps[] = ["Max", "60 IPS", "30 IPS", "24 IPS"];
export const AUDIO_BITRATES: AudioBitrate[] = ["320 kbps", "256 kbps", "192 kbps", "128 kbps"];

export const SUPPORTED_MEDIA_EXTENSIONS = [
  "mp4",
  "mkv",
  "mov",
  "webm",
  "avi",
  "flv",
  "wmv",
  "m4v",
  "mpg",
  "mpeg",
  "ts",
  "m2ts",
  "mts",
  "ogv",
  "3gp",
  "mp3",
  "m4a",
  "wav",
  "flac",
  "opus",
  "ogg",
  "aac",
  "wma",
  "aiff",
  "aif",
  "alac",
  "ac3",
  "mka",
] as const;

export const COOKIE_BROWSERS = [
  { id: null, label: "Aucun" },
  { id: "firefox", label: "Firefox" },
  { id: "edge", label: "Edge" },
  { id: "chrome", label: "Chrome" },
  { id: "brave", label: "Brave" },
] as const;

export function isAudioFormat(format: string): format is AudioFormat {
  return (AUDIO_FORMATS as string[]).includes(format.toUpperCase());
}

export interface AppSettings {
  language: AppLanguage;
  reducedAnimations: boolean;
  outputDir: string;
  defaultVideoFormat: string;
  defaultAudioFormat: string;
  defaultVideoQuality: string;
  defaultFps: string;
  defaultAudioBitrate: string;
  multithreadingEnabled: boolean;
  threadCount: number;
  maxConcurrentDownloads: number;
  cookiesBrowser: string | null;
  customYtdlpPath: string | null;
  customFfmpegPath: string | null;
}

export interface CardColors {
  bgStart: string;
  bgEnd: string;
  glow: string;
}

export interface ProbedEpisode {
  number: string;
  label: string;
  lecteurId: string;
  iframeUrl: string;
  streamUrl?: string | null;
  durationSecs?: number | null;
  estimatedBytes?: number | null;
  metaProbed?: boolean;
}

export interface ProbeEpisodeMeta {
  url: string;
  lecteurId: string;
  durationSecs?: number | null;
  estimatedBytes?: number | null;
  streamUrl?: string | null;
  done: boolean;
}

export interface CoflixServer {
  index: number;
  sourceGroup: number;
  host: string;
  language: string;
  direct: boolean;
  active: boolean;
  top: boolean;
  mode?: string | null;
  streamType?: string | null;
}

export interface CoflixEpisode {
  episodeId: number;
  season: number;
  number: number;
  title: string;
  slug: string;
  url: string;
  releaseDate?: string | null;
  image?: string | null;
  servers: CoflixServer[];
  serversLoaded: boolean;
  resolveError?: string | null;
}

export interface CoflixSeason {
  number: number;
  episodeCount: number;
  episodes: CoflixEpisode[];
  idsLoaded: boolean;
}

export interface CoflixResolveSpec {
  baseUrl: string;
  tmdbId: string;
  mediaType: "movie" | "tv";
  year?: string | null;
  postId: number;
  season: number;
  episode: number;
  tid: number;
  serverIndex?: number | null;
  serverHost?: string | null;
  serverLang?: string | null;
  serverSrc?: number | null;
}

export interface CoflixMediaData {
  baseUrl: string;
  postId: number;
  tmdbId: string;
  mediaType: string;
  slug: string;
  originalTitle?: string | null;
  rating?: number | null;
  genres: string[];
  cast: string[];
  description?: string | null;
  backdrop?: string | null;
  seasonCount: number;
  episodeCount: number;
  initialSeason?: number | null;
  initialEpisode?: number | null;
  servers: CoflixServer[];
  seasons: CoflixSeason[];
}

export interface CoflixEpisodeServersEvent {
  url: string;
  season: number;
  episode: number;
  episodeId: number;
  servers: CoflixServer[];
  error?: string | null;
}

export interface PlaylistVideoItem {
  id: string;
  index: number;
  title: string;
  url: string;
  thumbnail?: string | null;
  durationSecs?: number | null;
  uploader?: string | null;
}

export interface PlaylistMediaData {
  playlistId: string;
  totalCount: number;
  initialVideoId?: string | null;
  items: PlaylistVideoItem[];
}

export interface ProbedMedia {
  url: string;
  title: string;
  thumbnail: string | null;
  meta: MediaMeta;
  cardColors: CardColors | null;
  availableQualities: string[];
  availableFps: string[];
  fpsByQuality: Record<string, string[]>;
  maxQuality: string | null;
  maxFps: string | null;
  videoSizes?: Record<string, number>;
  audioSizes?: Record<string, number>;
  referer?: string | null;
  customFilename?: string | null;
  episodes?: ProbedEpisode[];
  coflix?: CoflixMediaData | null;
  playlist?: PlaylistMediaData | null;
}

export interface ProbePartial {
  url: string;
  title?: string | null;
  thumbnail?: string | null;
  uploader?: string | null;
  durationSecs?: number | null;
  releaseYear?: string | null;
  extractor?: string | null;
  aspectRatio?: number | null;
  referer?: string | null;
}

export interface LocalMediaInfo {
  path: string;
  fileName: string;
  title: string;
  sourceExt: string;
  hasVideo: boolean;
  hasAudio: boolean;
  videoCodec: string | null;
  audioCodec: string | null;
  width: number | null;
  height: number | null;
  fps: number | null;
  durationSecs: number | null;
  fileSize: number;
  bitrateKbps: number | null;
  aspectRatio: number | null;
  thumbnail: string | null;
  cardColors: CardColors | null;
}

export interface ConversionRequest {
  sourcePath: string;
  mode: MediaMode;
  targetFormat: string;
  videoQuality: string;
  audioBitrate: string;
  saveNextToSource: boolean;
  probed?: LocalMediaInfo | null;
}

export interface DownloadRequest {
  url: string;
  mode: MediaMode;
  format: string;
  quality: string;
  fps: string;
  probed?: ProbedMedia | null;
  playlistId?: string | null;
  playlistTitle?: string | null;
  playlistIndex?: number | null;
  playlistTotal?: number | null;
  seasonNumber?: number | null;
  episodeNumber?: number | null;
  serverLabel?: string | null;
  coflix?: CoflixResolveSpec | null;
}

export interface MediaMeta {
  uploader: string | null;
  viewCount: number | null;
  likeCount: number | null;
  durationSecs: number | null;
  releaseYear: string | null;
  genre: string | null;
  extractor: string | null;
  aspectRatio: number | null;
}

export type DownloadStatus =
  | "queued"
  | "fetching_info"
  | "downloading"
  | "encoding"
  | "completed"
  | "error"
  | "cancelled";

export interface DownloadItem {
  id: string;
  url: string;
  title: string;
  thumbnail: string | null;
  mode: MediaMode;
  format: string;
  quality: string;
  fps: string;
  status: DownloadStatus;
  progress: number;
  speed: string | null;
  eta: string | null;
  stageLabel: string | null;
  outputPath: string | null;
  outputDir: string;
  fileSize: number | null;
  error: string | null;
  meta: MediaMeta;
  cardColors: CardColors | null;
  referer?: string | null;
  customFilename?: string | null;
  jobKind?: "download" | "convert" | null;
  saveNextToSource?: boolean | null;
  playlistId?: string | null;
  playlistTitle?: string | null;
  playlistIndex?: number | null;
  playlistTotal?: number | null;
  seasonNumber?: number | null;
  episodeNumber?: number | null;
  serverLabel?: string | null;
  coflix?: CoflixResolveSpec | null;
  createdAt: string;
  completedAt: string | null;
}

export interface ToolInfo {
  name: string;
  installed: boolean;
  version: string | null;
  path: string | null;
  source: string;
  latestVersion: string | null;
  updateAvailable: boolean;
}

export interface ToolsStatus {
  ytdlp: ToolInfo;
  ffmpeg: ToolInfo;
  jsRuntime: ToolInfo;
  ffprobePath: string | null;
  cpuThreads: number;
  configDir: string;
  managedBinDir: string;
}

export interface UpdateLogEvent {
  tool: string;
  line: string;
  done: boolean;
  success: boolean | null;
}
