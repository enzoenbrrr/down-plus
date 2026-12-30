import { useMemo, useRef, type CSSProperties } from "react";
import { useSmoothScroll } from "../hooks/useSmoothScroll";
import { useI18n } from "../i18n";
import type {
  ConversionRequest,
  DownloadItem,
  DownloadRequest,
  LocalMediaInfo,
  MediaMode,
} from "../types/kino";
import { isActiveStatus } from "../utils/formatters";
import { DownloadCard } from "./DownloadCard";
import { HomeBackdrop } from "./HomeBackdrop";
import { InputBar } from "./InputBar";
import { PlaylistCard } from "./PlaylistCard";

interface HomeViewProps {
  downloads: DownloadItem[];
  reducedAnimations: boolean;
  heroTitleIndex: number;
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
  onStartConversions: (requests: ConversionRequest[]) => Promise<void>;
  onChangeMode: (mode: MediaMode) => void;
  onChangeQuality: (quality: string) => void;
  onChangeFps: (fps: string) => void;
  onChangeFormat: (format: string) => void;
  onChangeAudioBitrate: (bitrate: string) => void;
  onStartDownload: (request: DownloadRequest) => Promise<void>;
  onStartPlaylistDownloads: (
    requests: DownloadRequest[],
    playlistTitle?: string | null
  ) => Promise<void>;
  onCancelDownload: (id: string) => void;
  onCancelPlaylist: (playlistId: string) => void;
  onRemoveDownload: (id: string) => void;
  onRetryDownload: (item: DownloadItem) => void;
  onClearSessionCompleted: () => void;
  onOpenFile: (path: string) => void;
  onOpenFolder: (path: string, fallbackDir: string) => void;
  onNotifyError: (title: string, message: string) => void;
}

type HomeFeedEntry =
  | { kind: "single"; key: string; item: DownloadItem }
  | { kind: "playlist"; key: string; playlistId: string; items: DownloadItem[] };

export function HomeView({
  downloads,
  reducedAnimations,
  heroTitleIndex,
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
  onStartConversions,
  onChangeMode,
  onChangeQuality,
  onChangeFps,
  onChangeFormat,
  onChangeAudioBitrate,
  onStartDownload,
  onStartPlaylistDownloads,
  onCancelDownload,
  onCancelPlaylist,
  onRemoveDownload,
  onRetryDownload,
  onClearSessionCompleted,
  onOpenFile,
  onOpenFolder,
  onNotifyError,
}: HomeViewProps) {
  const { t } = useI18n();
  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  useSmoothScroll(scrollRef, contentRef, downloads.length > 0);

  const { inProgressEntries, completedEntries } = useMemo(() => {
    const playlistGroups = new Map<string, DownloadItem[]>();
    for (const item of downloads) {
      if (item.playlistId) {
        const list = playlistGroups.get(item.playlistId) ?? [];
        list.push(item);
        playlistGroups.set(item.playlistId, list);
      }
    }

    const active: HomeFeedEntry[] = [];
    const done: HomeFeedEntry[] = [];
    const emittedPlaylists = new Set<string>();

    for (const item of downloads) {
      const pid = item.playlistId;
      if (pid) {
        const group = playlistGroups.get(pid);
        if (group && group.length > 1) {
          if (emittedPlaylists.has(pid)) continue;
          emittedPlaylists.add(pid);
          const allCompleted = group.every((x) => x.status === "completed");
          const entry: HomeFeedEntry = {
            kind: "playlist",
            key: `playlist-${pid}`,
            playlistId: pid,
            items: group,
          };
          if (allCompleted) {
            done.push(entry);
          } else {
            active.push(entry);
          }
          continue;
        }
      }

      const single: HomeFeedEntry = { kind: "single", key: item.id, item };
      if (item.status === "completed") {
        done.push(single);
      } else if (
        isActiveStatus(item.status) ||
        item.status === "error" ||
        item.status === "cancelled"
      ) {
        active.push(single);
      }
    }

    return { inProgressEntries: active, completedEntries: done };
  }, [downloads]);

  const inputBarElement = (
    <InputBar
      mode={mode}
      quality={quality}
      fps={fps}
      format={format}
      audioBitrate={audioBitrate}
      defaultVideoFormat={defaultVideoFormat}
      defaultAudioFormat={defaultAudioFormat}
      localFiles={localFiles}
      localProbing={localProbing}
      localSubmitting={localSubmitting}
      dragActive={dragActive}
      onBrowseLocalFiles={onBrowseLocalFiles}
      onRemoveLocalFile={onRemoveLocalFile}
      onClearLocalFiles={onClearLocalFiles}
      onSubmitConversions={onStartConversions}
      onChangeMode={onChangeMode}
      onChangeQuality={onChangeQuality}
      onChangeFps={onChangeFps}
      onChangeFormat={onChangeFormat}
      onChangeAudioBitrate={onChangeAudioBitrate}
      onSubmit={onStartDownload}
      onSubmitPlaylist={onStartPlaylistDownloads}
      onError={onNotifyError}
    />
  );

  // Launch Home State (Figma 1:2) — no opacity/transform wrapper on .hero-home so
  // InputBar's backdrop-filter blur stays active immediately from frame 0
  if (downloads.length === 0) {
    const heroTitle =
      t.home.heroTitles[heroTitleIndex % t.home.heroTitles.length] ?? t.home.heroTitles[0];
    return (
      <section className="hero-home" key="hero-home" aria-label={t.home.ariaHome}>
        <HomeBackdrop reducedAnimations={reducedAnimations} />
        <div className="hero-center">
          <h1 key={heroTitleIndex} className="hero-title">
            {heroTitle}
          </h1>
          <div className="hero-input-wrap">{inputBarElement}</div>
        </div>
      </section>
    );
  }

  const renderEntry = (entry: HomeFeedEntry, idx: number) => (
    <div
      key={entry.key}
      className="kino-stagger-item"
      style={{ "--stagger-index": Math.min(idx, 6) } as CSSProperties}
    >
      {entry.kind === "playlist" ? (
        <PlaylistCard
          playlistId={entry.playlistId}
          items={entry.items}
          onCancelItem={onCancelDownload}
          onCancelPlaylist={onCancelPlaylist}
          onRemoveItem={onRemoveDownload}
          onRetryItem={onRetryDownload}
          onOpenFile={onOpenFile}
          onOpenFolder={onOpenFolder}
        />
      ) : (
        <DownloadCard
          item={entry.item}
          onCancel={onCancelDownload}
          onRemove={onRemoveDownload}
          onRetry={onRetryDownload}
          onOpenFile={onOpenFile}
          onOpenFolder={onOpenFolder}
        />
      )}
    </div>
  );

  return (
    <section className="downloads-view" key="session-downloads" aria-label={t.home.ariaDownloads}>
      <div className="kino-fade-top" aria-hidden="true" />

      <div ref={scrollRef} className="downloads-scroll kino-scroll">
        <div ref={contentRef} className="downloads-column kino-view-enter">
          {inProgressEntries.length > 0 && (
            <div className="downloads-section">
              <div className="downloads-section-head">
                <h2 className="downloads-section-title">{t.home.inProgress}</h2>
              </div>
              <div className="downloads-list">
                {inProgressEntries.map((entry, idx) => renderEntry(entry, idx))}
              </div>
            </div>
          )}

          {completedEntries.length > 0 && (
            <div className="downloads-section">
              <div className="downloads-section-head">
                <h2 className="downloads-section-title">{t.home.completed}</h2>
                <div className="downloads-section-actions">
                  <button
                    type="button"
                    className="kino-text-action"
                    onClick={onClearSessionCompleted}
                  >
                    {t.home.hideCompleted}
                  </button>
                </div>
              </div>
              <div className="downloads-list">
                {completedEntries.map((entry, idx) => renderEntry(entry, idx))}
              </div>
            </div>
          )}
        </div>
      </div>

      <div className="kino-fade-bottom" aria-hidden="true" />
      <div className="downloads-floating-input">{inputBarElement}</div>
    </section>
  );
}
