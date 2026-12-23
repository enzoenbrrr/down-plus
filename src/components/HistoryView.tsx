import { useMemo, useRef, useState, type CSSProperties } from "react";
import { useSmoothScroll } from "../hooks/useSmoothScroll";
import { useI18n } from "../i18n";
import type { DownloadItem } from "../types/kino";
import { DownloadCard } from "./DownloadCard";
import { UiIcon } from "./UiIcon";

type HistoryFilter = "all" | "video" | "audio";

interface HistoryViewProps {
  downloads: DownloadItem[];
  onCancelDownload: (id: string) => void;
  onRemoveDownload: (id: string) => void;
  onRetryDownload: (item: DownloadItem) => void;
  onClearCompleted: () => void;
  onOpenFile: (path: string) => void;
  onOpenFolder: (path: string, fallbackDir: string) => void;
  onGoHome: () => void;
}

export function HistoryView({
  downloads,
  onCancelDownload,
  onRemoveDownload,
  onRetryDownload,
  onClearCompleted,
  onOpenFile,
  onOpenFolder,
  onGoHome,
}: HistoryViewProps) {
  const { t } = useI18n();
  const [filter, setFilter] = useState<HistoryFilter>("all");
  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  useSmoothScroll(scrollRef, contentRef);

  const hasVideo = useMemo(
    () => downloads.some((item) => item.mode === "video"),
    [downloads]
  );
  const hasAudio = useMemo(
    () => downloads.some((item) => item.mode === "audio"),
    [downloads]
  );
  const hasCompleted = useMemo(
    () => downloads.some((item) => item.status === "completed"),
    [downloads]
  );

  const visibleItems = useMemo(() => {
    if (filter === "all") return downloads;
    return downloads.filter((item) => item.mode === filter);
  }, [downloads, filter]);

  const subtitleText =
    downloads.length === 0
      ? t.history.emptySubtitle
      : t.history.countSubtitle(downloads.length);

  return (
    <section className="downloads-view" aria-label={t.history.aria}>
      <div className="kino-fade-top" aria-hidden="true" />

      <div ref={scrollRef} className="panel-scroll kino-scroll">
        <div ref={contentRef} className="panel-column kino-view-enter">
          <div className="panel-header">
            <div>
              <h1 className="panel-title">{t.history.title}</h1>
              <p className="panel-subtitle">{subtitleText}</p>
            </div>

            {hasCompleted && (
              <button
                type="button"
                className="kino-btn"
                onClick={onClearCompleted}
              >
                {t.history.clearHistory}
              </button>
            )}
          </div>

          {downloads.length > 0 && hasVideo && hasAudio && (
            <div className="history-filters" role="group" aria-label={t.history.filterAria}>
              <button
                type="button"
                className={`chip-btn ${filter === "all" ? "is-active" : ""}`}
                onClick={() => setFilter("all")}
              >
                {t.history.filterAll(downloads.length)}
              </button>
              <button
                type="button"
                className={`chip-btn ${filter === "video" ? "is-active" : ""}`}
                onClick={() => setFilter("video")}
              >
                {t.history.filterVideo}
              </button>
              <button
                type="button"
                className={`chip-btn ${filter === "audio" ? "is-active" : ""}`}
                onClick={() => setFilter("audio")}
              >
                {t.history.filterAudio}
              </button>
            </div>
          )}

          {visibleItems.length === 0 ? (
            <div className="history-empty-card">
              <div className="history-empty-icon" aria-hidden="true">
                <UiIcon name="time-past" size={24} />
              </div>
              <h2 className="history-empty-title">{t.history.emptyTitle}</h2>
              <p className="history-empty-desc">
                {t.history.emptyDesc}
              </p>
              <button
                type="button"
                className="kino-btn kino-btn-accent"
                onClick={onGoHome}
              >
                {t.history.emptyCta}
              </button>
            </div>
          ) : (
            <div className="downloads-list">
              {visibleItems.map((item, idx) => (
                <div
                  key={item.id}
                  className="kino-stagger-item"
                  style={{ "--stagger-index": Math.min(idx, 6) } as CSSProperties}
                >
                  <DownloadCard
                    item={item}
                    onCancel={onCancelDownload}
                    onRemove={onRemoveDownload}
                    onRetry={onRetryDownload}
                    onOpenFile={onOpenFile}
                    onOpenFolder={onOpenFolder}
                  />
                </div>
              ))}
            </div>
          )}
        </div>
      </div>

      <div className="kino-fade-bottom history-fade-bottom" aria-hidden="true" />
    </section>
  );
}
