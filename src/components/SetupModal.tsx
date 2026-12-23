import popcornMask from "../assets/figma/popcorn-mask.svg";
import popcornSvg from "../assets/figma/popcorn.svg";
import { useI18n } from "../i18n";
import type { ToolsStatus, UpdateLogEvent } from "../types/kino";

interface SetupModalProps {
  toolsStatus: ToolsStatus;
  installing: boolean;
  activeTool: string | null;
  completedSteps: number;
  totalSteps: number;
  latestLog: UpdateLogEvent | null;
  error: string | null;
  finished: boolean;
  closing: boolean;
  onInstallAll: () => void;
  onDismiss: () => void;
}

interface EngineRow {
  key: "yt-dlp" | "FFmpeg" | "Deno";
  name: string;
  desc: string;
  installed: boolean;
  version: string | null;
  installedLabel?: string;
}

export function SetupModal({
  toolsStatus,
  installing,
  activeTool,
  completedSteps,
  totalSteps,
  latestLog,
  error,
  finished,
  closing,
  onInstallAll,
  onDismiss,
}: SetupModalProps) {
  const { t } = useI18n();
  const rows: EngineRow[] = [
    {
      key: "yt-dlp",
      name: "yt-dlp",
      desc: t.setup.ytdlpDesc,
      installed: toolsStatus.ytdlp.installed,
      version: toolsStatus.ytdlp.version,
    },
    {
      key: "FFmpeg",
      name: "FFmpeg & FFprobe",
      desc: t.setup.ffmpegDesc,
      installed: toolsStatus.ffmpeg.installed,
      version: toolsStatus.ffmpeg.version,
    },
    {
      key: "Deno",
      name: toolsStatus.jsRuntime.installed
        ? t.setup.denoInstalledName(toolsStatus.jsRuntime.name)
        : t.setup.denoName,
      desc: t.setup.denoDesc,
      installed: toolsStatus.jsRuntime.installed,
      version: toolsStatus.jsRuntime.version,
    },
  ];

  const missingCount = rows.filter((r) => !r.installed).length;
  const progressValue =
    totalSteps > 0 ? Math.min(100, Math.round((completedSteps / totalSteps) * 100)) : 0;

  return (
    <div
      className={`setup-backdrop ${closing ? "is-closing" : ""}`}
      role="dialog"
      aria-modal="true"
      aria-labelledby="setup-modal-title"
    >
      <div className={`setup-card ${closing ? "is-closing" : ""}`}>
        <div className="setup-brand" aria-hidden="true">
          <div className="kino-popcorn">
            <div
              className="kino-popcorn-masked"
              style={{
                maskImage: `url("${popcornMask}")`,
                WebkitMaskImage: `url("${popcornMask}")`,
              }}
            >
              <img src={popcornSvg} alt="" width={24} height={24} />
            </div>
          </div>
          <span className="setup-brand-name">
            DOWN<span className="kino-brand-plus">+</span>
          </span>
        </div>

        <div className="setup-header">
          <h1 id="setup-modal-title" className="setup-title">
            {finished ? t.setup.readyTitle : t.setup.prepTitle}
          </h1>
          <p className="setup-subtitle">
            {finished ? t.setup.readySubtitle : t.setup.missingSubtitle(missingCount)}
          </p>
        </div>

        <div className="setup-list" role="list">
          {rows.map((row) => {
            const isCurrent = installing && activeTool === row.key;
            return (
              <div
                key={row.key}
                role="listitem"
                className={`setup-row ${row.installed ? "is-installed" : ""} ${isCurrent ? "is-working" : ""}`}
              >
                <div className="setup-row-info">
                  <span className="setup-row-name">{row.name}</span>
                  <span className="setup-row-desc">{row.desc}</span>
                </div>

                {row.installed ? (
                  <span className="tool-badge is-ok">
                    {row.version ? t.setup.installedVersion(row.version) : t.setup.installed}
                  </span>
                ) : isCurrent ? (
                  <span className="tool-badge is-update setup-pulse">
                    {t.setup.installingBadge}
                  </span>
                ) : (
                  <span className="tool-badge is-missing">{t.setup.toInstallBadge}</span>
                )}
              </div>
            );
          })}
        </div>

        {(installing || finished) && (
          <div className="setup-progress-block" aria-live="polite">
            <div className="setup-progress-meta">
              <span className="setup-progress-step">
                {finished
                  ? t.setup.finishedStep
                  : t.setup.stepLabel(
                      Math.min(completedSteps + 1, Math.max(totalSteps, 1)),
                      Math.max(totalSteps, 1),
                      activeTool
                    )}
              </span>
              <span className="setup-progress-pct">
                {finished ? "100%" : `${progressValue}%`}
              </span>
            </div>

            <progress
              className="kino-progress setup-progress-bar"
              max={100}
              value={finished ? 100 : undefined}
              aria-label={t.setup.progressAria}
            />

            {latestLog && !finished && (
              <p className="setup-progress-log" title={latestLog.line}>
                {latestLog.line}
              </p>
            )}
          </div>
        )}

        {error && !installing && (
          <div className="setup-error-box" role="alert">
            {error}
          </div>
        )}

        <div className="setup-actions">
          <button
            type="button"
            className="kino-text-action"
            disabled={installing}
            onClick={onDismiss}
          >
            {finished ? t.setup.continueBtn : t.setup.laterBtn}
          </button>

          {!finished && (
            <button
              type="button"
              className="kino-btn kino-btn-accent setup-primary-btn"
              disabled={installing || missingCount === 0}
              onClick={onInstallAll}
            >
              {installing
                ? t.setup.installingBtn
                : error
                  ? t.setup.retryBtn
                  : missingCount === 1
                    ? t.setup.installOneBtn
                    : t.setup.installAllBtn}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
