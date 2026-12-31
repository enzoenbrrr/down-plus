import {
  memo,
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { createPortal } from "react-dom";
import dotMuted from "../assets/figma/dot-muted.svg";
import { useI18n } from "../i18n";
import type { DownloadItem } from "../types/kino";
import {
  extractThumbnailPalette,
  getFallbackPalette,
  type CardPalette,
} from "../utils/colorExtract";
import {
  formatCompactCount,
  formatDuration,
  formatFileSize,
  formatFpsLabel,
  formatQualityLabel,
  isActiveStatus,
  localizeStageLabel,
} from "../utils/formatters";
import { extractThumbnailColors } from "../utils/tauriBridge";
import { SourceBadge } from "./SourceBadge";
import { UiIcon } from "./UiIcon";

interface DownloadCardProps {
  item: DownloadItem;
  onCancel: (id: string) => void;
  onRemove: (id: string) => void;
  onRetry: (item: DownloadItem) => void;
  onOpenFile: (path: string) => void;
  onOpenFolder: (path: string, fallbackDir: string) => void;
}

type PopoverDivElement = HTMLDivElement & {
  showPopover?: (options?: { source?: HTMLElement }) => void;
  hidePopover?: () => void;
};

function formatCardDisplayTitle(item: DownloadItem): string {
  const raw = item.title.trim();
  if (item.seasonNumber && item.episodeNumber) {
    const code = `S${String(item.seasonNumber).padStart(2, "0")}E${String(item.episodeNumber).padStart(2, "0")}`;
    const base = (item.playlistTitle || item.customFilename || "").trim();
    if (base) {
      const strippedBase = base
        .replace(new RegExp(`\\s*[-—–:]\\s*${code}.*$`, "i"), "")
        .trim();
      if (strippedBase) return `${strippedBase} - ${code}`;
    }
    const idx = raw.toUpperCase().indexOf(code);
    if (idx !== -1) {
      return raw.slice(0, idx + code.length).trim();
    }
  }
  return raw;
}

export const DownloadCard = memo(function DownloadCard({
  item,
  onCancel,
  onRemove,
  onRetry,
  onOpenFile,
  onOpenFolder,
}: DownloadCardProps) {
  const { lang, t } = useI18n();
  const [palette, setPalette] = useState<CardPalette>(
    () => item.cardColors ?? getFallbackPalette(item.id + item.title)
  );
  const [imgError, setImgError] = useState(false);
  const [menuMounted, setMenuMounted] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);

  const uid = useId().replace(/:/g, "");
  const menuId = `card-ctx-${uid}`;
  const anchorName = `--card-ctx-${uid}`;

  const cardRef = useRef<HTMLElement>(null);
  const anchorRef = useRef<HTMLSpanElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const menuListRef = useRef<HTMLDivElement>(null);
  const openedByKeyboardRef = useRef(false);
  const pendingOpenPosRef = useRef<{ x: number; y: number } | null>(null);

  useEffect(() => {
    setImgError(false);
    if (item.cardColors) {
      setPalette(item.cardColors);
      return;
    }

    let cancelled = false;
    async function resolveColors() {
      if (item.thumbnail) {
        try {
          const rustColors = await extractThumbnailColors(item.thumbnail);
          if (!cancelled && rustColors) {
            setPalette(rustColors);
            return;
          }
        } catch {
          // Fall through to canvas/fallback extraction
        }
      }
      const fallback = await extractThumbnailPalette(item.thumbnail, item.id + item.title);
      if (!cancelled) setPalette(fallback);
    }

    resolveColors();
    return () => {
      cancelled = true;
    };
  }, [item.cardColors, item.thumbnail, item.id, item.title]);

  const closeContextMenu = useCallback(() => {
    const popover = menuRef.current as PopoverDivElement | null;
    if (!popover || typeof popover.hidePopover !== "function") return;
    try {
      if (popover.matches(":popover-open")) {
        popover.hidePopover();
      }
    } catch {
      try {
        popover.hidePopover();
      } catch {
        // Ignore if already closed
      }
    }
  }, []);

  const showPopoverAt = useCallback((x: number, y: number) => {
    const popover = menuRef.current as PopoverDivElement | null;
    const anchor = anchorRef.current;
    if (!popover || !anchor) return;

    try {
      if (popover.matches(":popover-open")) {
        popover.hidePopover?.();
      }
    } catch {
      // Ignore on browsers without :popover-open
    }

    const supportsAnchor =
      typeof CSS !== "undefined" &&
      CSS.supports("anchor-name", "--a") &&
      CSS.supports("position-area", "block-end span-inline-end");

    if (supportsAnchor) {
      anchor.style.left = `${x}px`;
      anchor.style.top = `${y}px`;
      popover.style.removeProperty("left");
      popover.style.removeProperty("top");
    } else {
      popover.style.left = `${x}px`;
      popover.style.top = `${y}px`;
    }

    try {
      if (typeof popover.showPopover === "function") {
        popover.showPopover({ source: anchor });
      }
    } catch {
      try {
        popover.showPopover?.();
      } catch {
        // Ignore
      }
    }

    if (!supportsAnchor) {
      requestAnimationFrame(() => {
        const rect = popover.getBoundingClientRect();
        const pad = 12;
        const clampedX = Math.max(pad, Math.min(x, window.innerWidth - rect.width - pad));
        const clampedY = Math.max(pad, Math.min(y, window.innerHeight - rect.height - pad));
        popover.style.left = `${clampedX}px`;
        popover.style.top = `${clampedY}px`;
      });
    }
  }, []);

  useEffect(() => {
    if (!menuMounted) return;
    const popover = menuRef.current;
    if (!popover) return;

    const handleToggle = (event: Event) => {
      const nextState = (event as Event & { newState?: string }).newState;
      const isOpen = nextState === "open";
      setMenuOpen(isOpen);
      if (isOpen) {
        if (openedByKeyboardRef.current) {
          const firstEnabled = popover.querySelector<HTMLButtonElement>(
            '[role="menuitem"]:not(:disabled)'
          );
          firstEnabled?.focus({ preventScroll: true });
        } else {
          menuListRef.current?.focus({ preventScroll: true });
        }
      }
    };

    popover.addEventListener("toggle", handleToggle);

    // If mounted lazily from a first right-click, open immediately at the captured cursor coords
    if (pendingOpenPosRef.current) {
      const { x, y } = pendingOpenPosRef.current;
      pendingOpenPosRef.current = null;
      showPopoverAt(x, y);
    }

    return () => {
      popover.removeEventListener("toggle", handleToggle);
    };
  }, [menuMounted, showPopoverAt]);

  useEffect(() => {
    if (!menuOpen) return;
    const dismiss = () => closeContextMenu();
    window.addEventListener("scroll", dismiss, { capture: true, passive: true });
    window.addEventListener("resize", dismiss);
    return () => {
      window.removeEventListener("scroll", dismiss, { capture: true });
      window.removeEventListener("resize", dismiss);
    };
  }, [menuOpen, closeContextMenu]);

  const active = isActiveStatus(item.status);
  const isCompleted = item.status === "completed";
  const isCancelled = item.status === "cancelled";
  const isError = item.status === "error";
  const isErrorOrCancelled = isError || isCancelled;
  const canOpenFile = isCompleted && Boolean(item.outputPath);

  function handleContextMenu(e: ReactMouseEvent<HTMLElement>) {
    e.preventDefault();

    let x = e.clientX;
    let y = e.clientY;
    const isKeyboardTrigger = x === 0 && y === 0;
    openedByKeyboardRef.current = isKeyboardTrigger;
    if (isKeyboardTrigger && cardRef.current) {
      const rect = cardRef.current.getBoundingClientRect();
      x = rect.left + rect.width / 2;
      y = rect.top + rect.height / 2;
    }

    if (!menuMounted) {
      pendingOpenPosRef.current = { x, y };
      setMenuMounted(true);
      return;
    }

    showPopoverAt(x, y);
  }

  function handleMenuKeyDown(e: ReactKeyboardEvent<HTMLDivElement>) {
    const items = Array.from(
      e.currentTarget.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)')
    );
    if (items.length === 0) return;
    const idx = items.indexOf(document.activeElement as HTMLButtonElement);

    if (e.key === "ArrowDown") {
      e.preventDefault();
      items[idx === -1 ? 0 : (idx + 1) % items.length]?.focus();
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      items[idx === -1 ? items.length - 1 : (idx - 1 + items.length) % items.length]?.focus();
    } else if (e.key === "Home") {
      e.preventDefault();
      items[0]?.focus();
    } else if (e.key === "End") {
      e.preventDefault();
      items[items.length - 1]?.focus();
    }
  }

  const views = formatCompactCount(item.meta.viewCount, lang);
  const likes = formatCompactCount(item.meta.likeCount, lang);
  const duration = formatDuration(item.meta.durationSecs, lang);
  const sizeLabel = formatFileSize(item.fileSize, lang);
  const stageLabel = localizeStageLabel(item.stageLabel, lang);
  const displayTitle = formatCardDisplayTitle(item);

  const aspect = item.meta.aspectRatio;
  const thumbVariant =
    aspect !== null && aspect < 0.85
      ? "is-portrait"
      : item.mode === "audio" || (aspect !== null && aspect >= 0.85 && aspect <= 1.15)
        ? "is-square"
        : "is-landscape";

  const cardStyle = {
    "--card-bg-start": palette.bgStart,
    "--card-bg-end": palette.bgEnd,
    "--card-glow": palette.glow,
  } as CSSProperties;

  const isIndeterminate =
    item.status === "queued" ||
    item.status === "fetching_info" ||
    (item.status === "encoding" && item.progress <= 0);
  const roundedPercent = Math.round(item.progress);

  const specParts: string[] = [];
  if (item.mode === "audio") {
    specParts.push(t.input.audioLabel);
    if (item.quality) specParts.push(formatQualityLabel(item.quality, lang));
    specParts.push(item.format);
  } else {
    if (item.quality) specParts.push(formatQualityLabel(item.quality, lang));
    if (item.fps) specParts.push(formatFpsLabel(item.fps, lang));
    specParts.push(item.format);
  }

  const contextMenuPortal =
    menuMounted && typeof document !== "undefined"
      ? createPortal(
          <>
            <span
              ref={anchorRef}
              className="kino-context-anchor"
              style={{ anchorName } as CSSProperties}
              aria-hidden="true"
            />
            <div
              ref={menuRef}
              id={menuId}
              {...({ popover: "auto" } as Record<string, string>)}
              className="kino-popover kino-context-menu"
              style={{ positionAnchor: anchorName } as CSSProperties}
              onContextMenu={(e) => e.preventDefault()}
            >
              <div
                ref={menuListRef}
                className="kino-context-menu-list"
                role="menu"
                tabIndex={-1}
                aria-label={t.card.actionsFor(item.title)}
                {...({ focusgroup: "menu nomemory" } as Record<string, string>)}
                onKeyDown={handleMenuKeyDown}
              >
                <button
                  type="button"
                  role="menuitem"
                  className="kino-context-item"
                  disabled={!canOpenFile}
                  onPointerEnter={() => menuListRef.current?.focus({ preventScroll: true })}
                  onClick={() => {
                    closeContextMenu();
                    if (item.outputPath) {
                      onOpenFile(item.outputPath);
                    }
                  }}
                >
                  <UiIcon name="play" size={13} className="kino-context-icon" />
                  <span>{t.card.openFile}</span>
                </button>

                <button
                  type="button"
                  role="menuitem"
                  className="kino-context-item"
                  onPointerEnter={() => menuListRef.current?.focus({ preventScroll: true })}
                  onClick={() => {
                    closeContextMenu();
                    onOpenFolder(item.outputPath || item.outputDir, item.outputDir);
                  }}
                >
                  <UiIcon name="folder" size={13} className="kino-context-icon" />
                  <span>{t.card.openFolder}</span>
                </button>
              </div>
            </div>
          </>,
          document.body
        )
      : null;

  return (
    <>
      <article
        ref={cardRef}
        className={`download-card ${thumbVariant === "is-portrait" ? "is-portrait" : ""} ${isError ? "is-error" : ""} ${isCancelled ? "is-cancelled" : ""} ${menuOpen ? "is-menu-open" : ""}`}
        style={cardStyle}
        onContextMenu={handleContextMenu}
      >
        <div className={`download-thumb-box ${thumbVariant}`}>
          {item.thumbnail && !imgError ? (
            <img
              src={item.thumbnail}
              alt=""
              className="download-thumb-img"
              loading="lazy"
              onError={() => setImgError(true)}
            />
          ) : (
            <div className="download-thumb-fallback" aria-hidden="true">
              <span>
                {item.mode === "audio"
                  ? t.card.audioBadge
                  : item.meta.extractor || t.card.mediaBadge}
              </span>
              <span>{item.format}</span>
            </div>
          )}
        </div>

        <div className={`download-body ${active || isErrorOrCancelled ? "has-footer-row" : ""}`}>
          <div className="download-title-row">
            <h3 className="download-title" title={displayTitle}>
              {displayTitle}
            </h3>

            <div className="download-meta-actions">
              {isCompleted && (
                <>
                  <button
                    type="button"
                    className="download-card-btn"
                    onClick={() => onRemove(item.id)}
                    title={t.card.removeTitle}
                  >
                    {t.card.remove}
                  </button>
                  <UiIcon
                    name="check-circle"
                    size={13}
                    className="download-done-icon"
                    label={t.card.doneAlt}
                  />
                </>
              )}
              {active && (
                <button
                  type="button"
                  className="download-card-btn"
                  onClick={() => onCancel(item.id)}
                  title={t.card.cancelTitle}
                >
                  {t.card.cancel}
                </button>
              )}
              {isErrorOrCancelled && (
                <>
                  <button
                    type="button"
                    className="download-card-btn"
                    onClick={() => onRetry(item)}
                  >
                    {t.card.retry}
                  </button>
                  <button
                    type="button"
                    className="download-card-btn"
                    onClick={() => onRemove(item.id)}
                  >
                    {t.card.delete}
                  </button>
                </>
              )}
            </div>
          </div>

          <div className="download-meta-items">
            <SourceBadge
              url={item.url}
              extractor={item.meta.extractor}
              referer={item.referer}
            />
            {item.meta.uploader && (
              <span className="download-meta-chip is-truncatable" title={item.meta.uploader}>
                <span className="download-meta-text">{item.meta.uploader}</span>
              </span>
            )}
            {!item.meta.uploader && item.meta.genre && (
              <span className="download-meta-chip is-truncatable" title={item.meta.genre}>
                <UiIcon name="theater-masks" size={12} />
                <span className="download-meta-text">{item.meta.genre}</span>
              </span>
            )}
            {!item.meta.uploader && item.meta.releaseYear && (
              <span className="download-meta-chip">
                <UiIcon name="calendar" size={12} />
                <span>{item.meta.releaseYear}</span>
              </span>
            )}
            {views && (
              <span className="download-meta-chip">
                <UiIcon name="eye" size={12} />
                <span>{views}</span>
              </span>
            )}
            {likes && (
              <span className="download-meta-chip">
                <UiIcon name="social-network" size={12} />
                <span>{likes}</span>
              </span>
            )}
            {duration && (
              <span className="download-meta-chip">
                <UiIcon name="clock" size={12} />
                <span>{duration}</span>
              </span>
            )}
          </div>

          <div className="download-specs">
            {specParts.map((part, index) => (
              <span key={`${part}-${index}`} className="download-spec-item">
                {index > 0 && <img src={dotMuted} alt="" width={4} height={4} />}
                <span>{part}</span>
              </span>
            ))}

            {sizeLabel && (
              <>
                <img src={dotMuted} alt="" width={4} height={4} className="download-spec-dot" />
                <span className="download-spec-item">
                  {isCompleted ? sizeLabel : `~${sizeLabel}`}
                </span>
              </>
            )}

            {active && (item.speed || item.eta || stageLabel) && (
              <>
                <img src={dotMuted} alt="" width={4} height={4} className="download-spec-dot" />
                <span
                  className="download-specs-live"
                  title={
                    (item.status === "downloading" || item.status === "encoding") && item.speed
                      ? `${item.speed}${item.eta ? ` • ${item.eta}` : ""}`
                      : stageLabel ?? undefined
                  }
                >
                  {(item.status === "downloading" || item.status === "encoding") && item.speed
                    ? `${item.speed}${item.eta ? ` • ${item.eta}` : ""}`
                    : stageLabel}
                </span>
              </>
            )}
          </div>

          {active && (
            <div className="download-progress-row">
              <span className="download-percent" aria-live="off">
                {isIndeterminate && roundedPercent === 0 ? "…" : `${roundedPercent}%`}
              </span>
              <progress
                className="kino-progress"
                max={100}
                value={isIndeterminate ? undefined : item.progress}
                aria-label={t.card.progressFor(item.title)}
              />
            </div>
          )}

          {isCancelled && (
            <div className="download-status-row is-cancelled">
              <span className="download-status-pill is-cancelled">
                <span className="download-status-dot" aria-hidden="true" />
                <span>{stageLabel || t.card.cancelledFallback}</span>
              </span>
            </div>
          )}

          {isError && (
            <div className="download-status-row is-error">
              <span className="download-status-dot is-error" aria-hidden="true" />
              <span
                className="download-error-msg"
                title={item.error || stageLabel || undefined}
              >
                {item.error || stageLabel || t.card.cancelledFallback}
              </span>
            </div>
          )}
        </div>
      </article>

      {contextMenuPortal}
    </>
  );
});
