import { memo, useEffect, useRef } from "react";
import { useI18n } from "../i18n";
import { UiIcon } from "./UiIcon";

export interface ToastItem {
  id: string;
  title: string;
  message: string;
  closing?: boolean;
  durationMs?: number;
}

interface ErrorToastProps {
  toasts: ToastItem[];
  onDismiss: (id: string) => void;
  onPause?: (id: string) => void;
  onResume?: (id: string) => void;
}

type ManualPopoverDiv = HTMLDivElement & {
  showPopover?: () => void;
  hidePopover?: () => void;
};

type AriaNotifyDocument = Document & {
  ariaNotify?: (message: string, options?: { priority?: "normal" | "high" }) => void;
};

export const ErrorToast = memo(function ErrorToast({
  toasts,
  onDismiss,
  onPause,
  onResume,
}: ErrorToastProps) {
  const { t } = useI18n();
  const regionRef = useRef<HTMLDivElement>(null);
  const announcedIdsRef = useRef<Set<string>>(new Set());

  // Promote toast stack into the native top layer via `popover="manual"` when non-empty
  useEffect(() => {
    const el = regionRef.current as ManualPopoverDiv | null;
    if (!el || typeof el.showPopover !== "function") return;

    if (toasts.length > 0) {
      try {
        if (!el.matches(":popover-open")) {
          el.showPopover();
        }
      } catch {
        try {
          el.showPopover();
        } catch {
          // Ignore if already open
        }
      }
    } else {
      try {
        if (el.matches(":popover-open")) {
          el.hidePopover?.();
        }
      } catch {
        // Ignore if already closed
      }
    }
  }, [toasts.length]);

  // Announce newly added toasts via `document.ariaNotify()` when available (Modern Web Guidance)
  useEffect(() => {
    const doc = document as AriaNotifyDocument;
    const activeIds = new Set(toasts.map((x) => x.id));
    for (const oldId of announcedIdsRef.current) {
      if (!activeIds.has(oldId)) announcedIdsRef.current.delete(oldId);
    }

    if (typeof doc.ariaNotify === "function") {
      for (const toast of toasts) {
        if (!toast.closing && !announcedIdsRef.current.has(toast.id)) {
          announcedIdsRef.current.add(toast.id);
          const announcement = toast.message
            ? `${toast.title} — ${toast.message}`
            : toast.title;
          try {
            doc.ariaNotify(announcement, { priority: "high" });
          } catch {
            // Fall back silently to live region
          }
        }
      }
    }
  }, [toasts]);

  const latestActive = [...toasts].reverse().find((item) => !item.closing) ?? null;

  return (
    <>
      {/* Persistent fallback live region for screen readers lacking `ariaNotify()` */}
      <div className="sr-only" aria-live="assertive" aria-atomic="true">
        {latestActive ? `${latestActive.title} — ${latestActive.message}` : ""}
      </div>

      <div
        ref={regionRef}
        className="kino-toast-stack"
        role="region"
        aria-label="Notifications"
        {...({ popover: "manual" } as Record<string, string>)}
      >
        {toasts.map((toast) => (
          <div
            key={toast.id}
            className={`kino-toast-slot ${toast.closing ? "is-closing" : ""}`}
          >
            <div className="kino-toast-slot-inner">
              <div
                className={`kino-toast ${toast.closing ? "is-closing" : ""}`}
                onPointerEnter={() => onPause?.(toast.id)}
                onPointerLeave={() => onResume?.(toast.id)}
                onFocusCapture={() => onPause?.(toast.id)}
                onBlurCapture={(e) => {
                  if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
                    onResume?.(toast.id);
                  }
                }}
              >
                <span className="kino-toast-accent" aria-hidden="true" />

                <div className="kino-toast-content">
                  <strong className="kino-toast-title">{toast.title}</strong>
                  <p className="kino-toast-message" title={toast.message}>
                    {toast.message}
                  </p>
                </div>

                <button
                  type="button"
                  className="kino-toast-close"
                  onClick={() => onDismiss(toast.id)}
                  aria-label={t.toasts.closeAria}
                  title={t.toasts.closeTitle}
                >
                  <UiIcon name="cross-small" size={14} />
                </button>

                <span
                  className="kino-toast-timer"
                  style={{ animationDuration: `${toast.durationMs ?? 6000}ms` }}
                  aria-hidden="true"
                />
              </div>
            </div>
          </div>
        ))}
      </div>
    </>
  );
});
