import { memo, useEffect, useId, useMemo, useRef, useState } from "react";
import { useI18n } from "../i18n";
import type { PlaylistMediaData } from "../types/kino";
import { formatDuration } from "../utils/formatters";
import { UiIcon } from "./UiIcon";

interface YoutubePlaylistPanelProps {
  playlist: PlaylistMediaData;
  showPreview: boolean;
  isDisabled: boolean;
  selectedIds: Set<string>;
  onToggleVideo: (id: string) => void;
  onSetSelection: (next: Set<string>) => void;
}

export const YoutubePlaylistPanel = memo(function YoutubePlaylistPanel({
  playlist,
  showPreview,
  isDisabled,
  selectedIds,
  onToggleVideo,
  onSetSelection,
}: YoutubePlaylistPanelProps) {
  const { lang, t } = useI18n();
  const uid = useId().replace(/:/g, "");
  const selectAllId = `ytpl-all-${uid}`;
  const selectAllRef = useRef<HTMLInputElement>(null);
  const [failedThumbs, setFailedThumbs] = useState<Set<string>>(() => new Set());

  useEffect(() => {
    setFailedThumbs(new Set());
  }, [playlist.playlistId]);

  const selectedCount = useMemo(() => {
    let n = 0;
    for (const item of playlist.items) {
      if (selectedIds.has(item.id)) n++;
    }
    return n;
  }, [playlist.items, selectedIds]);

  const totalCount = playlist.items.length;
  const allSelected = totalCount > 0 && selectedCount === totalCount;
  const someSelected = selectedCount > 0 && selectedCount < totalCount;

  // Keep native indeterminate DOM state synchronized (Modern Web Guidance `checkbox` pattern)
  useEffect(() => {
    if (selectAllRef.current) {
      selectAllRef.current.indeterminate = someSelected;
    }
  }, [someSelected]);

  function handleToggleAll() {
    if (totalCount === 0) return;
    if (allSelected) {
      onSetSelection(new Set());
    } else {
      onSetSelection(new Set(playlist.items.map((it) => it.id)));
    }
  }

  return (
    <div className="kino-ytpl-section">
      <div className="kino-ytpl-toolbar">
        <label
          htmlFor={selectAllId}
          className={`kino-ytpl-select-all ${isDisabled ? "is-disabled" : ""}`}
        >
          <input
            ref={selectAllRef}
            id={selectAllId}
            type="checkbox"
            className="kino-select-checkbox"
            checked={allSelected}
            disabled={isDisabled || totalCount === 0}
            tabIndex={showPreview ? 0 : -1}
            onChange={handleToggleAll}
          />
          <span>{allSelected ? t.input.deselectAllEpisodes : t.input.selectAllEpisodes}</span>
        </label>

        <span className="kino-ytpl-counter">
          {selectedCount} / {totalCount}
        </span>
      </div>

      <ul
        className="kino-ytpl-list kino-scroll"
        data-lenis-prevent
        aria-label={t.input.ytPlaylistListAria}
      >
        {playlist.items.map((video) => {
          const isSelected = selectedIds.has(video.id);
          const durLabel = formatDuration(video.durationSecs ?? null, lang);
          const thumbFailed = failedThumbs.has(video.id);
          const cbId = `ytpl-item-${uid}-${video.index}`;

          return (
            <li key={video.id} className={`kino-ytpl-row ${isSelected ? "is-selected" : ""}`}>
              <label htmlFor={cbId} className="kino-ytpl-row-label">
                <input
                  id={cbId}
                  type="checkbox"
                  className="kino-select-checkbox"
                  checked={isSelected}
                  disabled={isDisabled}
                  tabIndex={showPreview ? 0 : -1}
                  onChange={() => onToggleVideo(video.id)}
                />

                <span className="kino-ytpl-thumb" aria-hidden="true">
                  {video.thumbnail && !thumbFailed ? (
                    <img
                      src={video.thumbnail}
                      alt=""
                      loading="lazy"
                      decoding="async"
                      referrerPolicy="no-referrer"
                      className="kino-ytpl-thumb-img"
                      onError={() =>
                        setFailedThumbs((prev) => {
                          const next = new Set(prev);
                          next.add(video.id);
                          return next;
                        })
                      }
                    />
                  ) : (
                    <UiIcon name="play" size={10} className="kino-ytpl-thumb-fallback" />
                  )}
                </span>

                <span className="kino-ytpl-title" title={video.title}>
                  {video.title}
                </span>

                {durLabel && <span className="kino-ytpl-dur">{durLabel}</span>}
              </label>
            </li>
          );
        })}
      </ul>
    </div>
  );
});
