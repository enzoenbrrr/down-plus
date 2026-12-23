import { memo } from "react";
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

export const ErrorToast = memo(function ErrorToast({
  toasts,
  onDismiss,
  onPause,
  onResume,
}: ErrorToastProps) {
  const { t } = useI18n();
  if (toasts.length === 0) return null;

  return (
    <div className="kino-toast-stack" aria-live="assertive" aria-atomic="false">
      {toasts.map((toast) => (
        <div
          key={toast.id}
          className={`kino-toast-slot ${toast.closing ? "is-closing" : ""}`}
        >
          <div className="kino-toast-slot-inner">
            <div
              className={`kino-toast ${toast.closing ? "is-closing" : ""}`}
              role="alert"
              onPointerEnter={() => onPause?.(toast.id)}
              onPointerLeave={() => onResume?.(toast.id)}
            >
              <span className="kino-toast-icon" aria-hidden="true">
                <UiIcon name="exclamation" size={16} />
              </span>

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
  );
});
