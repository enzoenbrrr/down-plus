import { memo } from "react";
import { useI18n } from "../i18n";
import type { AppUpdateProgress, AvailableAppUpdate } from "../utils/updater";
import { UiIcon } from "./UiIcon";

interface UpdateBannerProps {
  update: AvailableAppUpdate;
  installing: boolean;
  progress: AppUpdateProgress | null;
  error: string | null;
  onInstall: () => void;
  onDismiss: () => void;
}

export const UpdateBanner = memo(function UpdateBanner({
  update,
  installing,
  progress,
  error,
  onInstall,
  onDismiss,
}: UpdateBannerProps) {
  const { t } = useI18n();
  const statusText = installing
    ? progress?.phase === "installing"
      ? t.updateBanner.installingPhase
      : progress?.percent != null
        ? t.updateBanner.downloadingPct(progress.percent)
        : t.updateBanner.downloadingGeneric
    : update.notes?.trim() || t.updateBanner.defaultNotes;

  return (
    <aside className="update-banner" role="status" aria-live="polite">
      <span className="update-banner-glow" aria-hidden="true" />
      <div className="update-banner-head">
        <div className="update-banner-title-wrap">
          <span className="update-banner-dot" aria-hidden="true" />
          <strong className="update-banner-title">
            {t.updateBanner.availableTitle(update.version)}
          </strong>
        </div>

        {!installing && (
          <button
            type="button"
            className="kino-toast-close"
            onClick={onDismiss}
            aria-label={t.updateBanner.closeAria}
            title={t.updateBanner.later}
          >
            <UiIcon name="cross-small" size={14} />
          </button>
        )}
      </div>

      <p className="update-banner-desc" title={statusText}>
        {error ? error : statusText}
      </p>

      {installing && (
        <progress
          className="kino-progress setup-progress-bar"
          max={100}
          value={progress?.percent ?? undefined}
          aria-label={t.updateBanner.progressAria}
        />
      )}

      {!installing && (
        <div className="update-banner-actions">
          <button type="button" className="kino-text-action" onClick={onDismiss}>
            {t.updateBanner.later}
          </button>
          <button type="button" className="kino-btn kino-btn-accent" onClick={onInstall}>
            {error ? t.updateBanner.retry : t.updateBanner.updateNow}
          </button>
        </div>
      )}
    </aside>
  );
});
