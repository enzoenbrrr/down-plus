import { memo, useMemo, useState, type CSSProperties } from "react";
import { useI18n } from "../i18n";
import type { DownloadItem } from "../types/kino";
import { getFallbackPalette } from "../utils/colorExtract";
import { formatFileSize, isActiveStatus, localizeStageLabel } from "../utils/formatters";
import { SourceBadge } from "./SourceBadge";
import { UiIcon } from "./UiIcon";

interface PlaylistCardProps {
  playlistId: string;
  items: DownloadItem[];
  onCancelItem: (id: string) => void;
  onCancelPlaylist: (playlistId: string) => void;
  onRemoveItem: (id: string) => void;
  onRetryItem: (item: DownloadItem) => void;
  onOpenFile: (path: string) => void;
  onOpenFolder: (path: string, fallbackDir: string) => void;
}

function formatEpisodeTag(item: DownloadItem): string {
  if (item.seasonNumber && item.episodeNumber) {
    return `S${String(item.seasonNumber).padStart(2, "0")}E${String(item.episodeNumber).padStart(2, "0")}`;
  }
  if (item.episodeNumber) {
    return `EP${String(item.episodeNumber).padStart(2, "0")}`;
  }
  if (item.playlistIndex) {
    return `#${item.playlistIndex}`;
  }
  return "•";
}

export const PlaylistCard = memo(function PlaylistCard({
  playlistId,
  items,
  onCancelItem,
  onCancelPlaylist,
  onRemoveItem,
  onRetryItem,
  onOpenFile,
  onOpenFolder,
}: PlaylistCardProps) {
  const { lang, t } = useI18n();
  const [expanded, setExpanded] = useState(true);
  const [imgError, setImgError] = useState(false);

  const ordered = useMemo(() => {
    return [...items].sort((a, b) => {
      const ia = a.playlistIndex ?? Number.MAX_SAFE_INTEGER;
      const ib = b.playlistIndex ?? Number.MAX_SAFE_INTEGER;
      if (ia !== ib) return ia - ib;
      return (
        (a.seasonNumber ?? 0) - (b.seasonNumber ?? 0) ||
        (a.episodeNumber ?? 0) - (b.episodeNumber ?? 0)
      );
    });
  }, [items]);

  const head = ordered[0];
  const playlistTitle = head?.playlistTitle || head?.title || "Playlist";
  const isSeriesPlaylist = ordered.some(
    (it) => Boolean(it.seasonNumber) || Boolean(it.episodeNumber)
  );
  const isLandscapeThumb =
    !isSeriesPlaylist &&
    (head?.meta.aspectRatio === null ||
      head?.meta.aspectRatio === undefined ||
      head.meta.aspectRatio >= 1.15);
  const palette = useMemo(
    () => head?.cardColors ?? getFallbackPalette(playlistId + playlistTitle),
    [head?.cardColors, playlistId, playlistTitle]
  );

  const stats = useMemo(() => {
    let done = 0;
    let running = 0;
    let queued = 0;
    let failed = 0;
    let progressSum = 0;
    let totalDoneBytes = 0;
    let activeItem: DownloadItem | null = null;

    for (const item of ordered) {
      if (item.status === "completed") {
        done++;
        progressSum += 100;
        if (item.fileSize) totalDoneBytes += item.fileSize;
      } else if (item.status === "queued") {
        queued++;
      } else if (isActiveStatus(item.status)) {
        running++;
        if (!activeItem) activeItem = item;
        progressSum += Math.max(0, Math.min(100, item.progress));
      } else if (item.status === "error" || item.status === "cancelled") {
        failed++;
      }
    }
    const total = ordered.length;
    const avgProgress = total > 0 ? Math.round(progressSum / total) : 0;
    return { done, running, queued, failed, total, avgProgress, totalDoneBytes, activeItem };
  }, [ordered]);

  const hasActiveOrQueued = stats.running > 0 || stats.queued > 0;
  const allCompleted = stats.total > 0 && stats.done === stats.total;
  const totalSizeLabel = allCompleted && stats.totalDoneBytes > 0
    ? formatFileSize(stats.totalDoneBytes, lang)
    : null;
  const activeTag = stats.activeItem ? formatEpisodeTag(stats.activeItem) : null;

  const cardStyle = {
    "--card-bg-start": palette.bgStart,
    "--card-bg-end": palette.bgEnd,
    "--card-glow": palette.glow,
  } as CSSProperties;

  if (!head) return null;

  return (
    <section
      className={`playlist-card ${hasActiveOrQueued ? "is-active" : "is-finished"}`}
      style={cardStyle}
      aria-label={playlistTitle}
    >
      <div className="playlist-card-head">
        <div className={`playlist-thumb-box ${isLandscapeThumb ? "is-landscape" : ""}`}>
          {head.thumbnail && !imgError ? (
            <img
              src={head.thumbnail}
              alt=""
              className="download-thumb-img"
              loading="lazy"
              onError={() => setImgError(true)}
            />
          ) : (
            <div className="download-thumb-fallback" aria-hidden="true">
              <UiIcon name="film" size={16} />
            </div>
          )}
        </div>

        <div className="playlist-head-body">
          <div className="playlist-title-row">
            <h3 className="download-title playlist-title" title={playlistTitle}>
              {playlistTitle}
            </h3>

            <div className="playlist-head-actions">
              {hasActiveOrQueued && (
                <button
                  type="button"
                  className="download-card-btn"
                  onClick={() => onCancelPlaylist(playlistId)}
                >
                  {t.card.cancel}
                </button>
              )}
              {allCompleted && (
                <UiIcon
                  name="check-circle"
                  size={13}
                  className="download-done-icon"
                  label={t.card.doneAlt}
                />
              )}
              <button
                type="button"
                className="playlist-chevron-btn"
                onClick={() => setExpanded((prev) => !prev)}
                aria-expanded={expanded}
                aria-label={expanded ? t.input.playlistHideQueue : t.input.playlistShowQueue}
                title={expanded ? t.input.playlistHideQueue : t.input.playlistShowQueue}
              >
                <UiIcon name={expanded ? "angle-small-up" : "angle-small-down"} size={14} />
              </button>
            </div>
          </div>

          <div className="playlist-meta-row">
            <SourceBadge
              url={head.url}
              extractor={head.meta.extractor}
              referer={head.referer}
            />
            <span className="playlist-meta-sep" aria-hidden="true">·</span>
            <span className="playlist-summary-text">
              {stats.done}/{stats.total}
            </span>
            {!expanded && activeTag && (
              <>
                <span className="playlist-meta-sep" aria-hidden="true">·</span>
                <span className="playlist-active-tag">{activeTag}</span>
              </>
            )}
            {totalSizeLabel && (
              <>
                <span className="playlist-meta-sep" aria-hidden="true">·</span>
                <span className="playlist-summary-text">{totalSizeLabel}</span>
              </>
            )}
          </div>

          {hasActiveOrQueued && (
            <div className="download-progress-row playlist-global-progress">
              <span className="download-percent" aria-live="off">
                {stats.avgProgress}%
              </span>
              <progress
                className="kino-progress"
                max={100}
                value={stats.avgProgress}
                aria-label={t.card.progressFor(playlistTitle)}
              />
            </div>
          )}
        </div>
      </div>

      {expanded && (
        <ul className="playlist-items-list kino-scroll" data-lenis-prevent>
          {ordered.map((item) => {
            const isQueued = item.status === "queued";
            const isRunning = isActiveStatus(item.status) && !isQueued;
            const isDone = item.status === "completed";
            const isCancelled = item.status === "cancelled";
            const isError = item.status === "error";
            const isErrOrCancel = isError || isCancelled;
            const epTag = formatEpisodeTag(item);
            const stageLabel = localizeStageLabel(item.stageLabel, lang);
            const sizeLabel = formatFileSize(item.fileSize, lang);
            const pct = Math.round(item.progress);
            const isIndeterminate =
              item.status === "fetching_info" ||
              (item.status === "encoding" && item.progress <= 0);
            const liveDetail = isIndeterminate && pct === 0
              ? stageLabel || "…"
              : item.status === "encoding"
                ? stageLabel
                  ? `${pct}% · ${stageLabel}`
                  : `${pct}%`
                : `${pct}%${item.speed ? ` · ${item.speed}` : ""}`;

            return (
              <li
                key={item.id}
                className={`playlist-row is-${item.status} ${!isSeriesPlaylist ? "has-video-title" : ""}`}
              >
                <span
                  className={`playlist-row-code ${!isSeriesPlaylist ? "is-compact" : ""}`}
                  title={
                    !isSeriesPlaylist
                      ? item.title
                      : item.serverLabel
                        ? `${epTag} · ${item.serverLabel}`
                        : epTag
                  }
                >
                  {epTag}
                </span>

                {!isSeriesPlaylist && (
                  <span className="playlist-row-title" title={item.title}>
                    {item.title}
                  </span>
                )}

                <div className="playlist-row-center">
                  {isRunning && (
                    <div className="playlist-row-progress">
                      <progress
                        className="kino-progress playlist-mini-progress"
                        max={100}
                        value={isIndeterminate ? undefined : item.progress}
                        aria-label={t.card.progressFor(isSeriesPlaylist ? epTag : item.title)}
                      />
                      <span className="playlist-row-live">{liveDetail}</span>
                    </div>
                  )}

                  {isQueued && (
                    <span className="playlist-row-muted">{t.input.playlistWaitingLabel}</span>
                  )}

                  {isDone && sizeLabel && (
                    <span className="playlist-row-muted">{sizeLabel}</span>
                  )}

                  {isCancelled && (
                    <span className="playlist-row-cancelled">
                      <span className="playlist-row-cancelled-dot" aria-hidden="true" />
                      <span>{stageLabel || t.card.cancelledFallback}</span>
                    </span>
                  )}

                  {isError && (
                    <span
                      className="playlist-row-error"
                      title={item.error || stageLabel || undefined}
                    >
                      <span className="playlist-row-error-dot" aria-hidden="true" />
                      <span className="playlist-row-error-text">
                        {item.error || stageLabel || t.card.cancelledFallback}
                      </span>
                    </span>
                  )}
                </div>

                <div className="playlist-row-actions">
                  {isRunning && sizeLabel && (
                    <span className="playlist-row-size">~{sizeLabel}</span>
                  )}

                  {(isQueued || isRunning) && (
                    <button
                      type="button"
                      className="playlist-row-icon-btn"
                      onClick={() => onCancelItem(item.id)}
                      title={t.card.cancelTitle}
                      aria-label={t.card.cancelTitle}
                    >
                      <UiIcon name="cross-small" size={12} />
                    </button>
                  )}

                  {isDone && (
                    <>
                      {item.outputPath && (
                        <button
                          type="button"
                          className="playlist-row-icon-btn"
                          onClick={() => onOpenFile(item.outputPath!)}
                          title={t.card.openFile}
                          aria-label={t.card.openFile}
                        >
                          <UiIcon name="play" size={10.5} />
                        </button>
                      )}
                      <button
                        type="button"
                        className="playlist-row-icon-btn"
                        onClick={() =>
                          onOpenFolder(item.outputPath || item.outputDir, item.outputDir)
                        }
                        title={t.card.openFolder}
                        aria-label={t.card.openFolder}
                      >
                        <UiIcon name="folder" size={10.5} />
                      </button>
                      <UiIcon
                        name="check-circle"
                        size={12}
                        className="download-done-icon"
                        label={t.card.doneAlt}
                      />
                    </>
                  )}

                  {isErrOrCancel && (
                    <>
                      <button
                        type="button"
                        className="playlist-row-icon-btn"
                        onClick={() => onRetryItem(item)}
                        title={t.card.retry}
                        aria-label={t.card.retry}
                      >
                        <UiIcon name="refresh" size={10.5} />
                      </button>
                      <button
                        type="button"
                        className="playlist-row-icon-btn"
                        onClick={() => onRemoveItem(item.id)}
                        title={t.card.delete}
                        aria-label={t.card.delete}
                      >
                        <UiIcon name="cross-small" size={12} />
                      </button>
                    </>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
});
