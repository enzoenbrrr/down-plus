import {
  useEffect,
  useId,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import { useSmoothScroll } from "../hooks/useSmoothScroll";
import { useI18n } from "../i18n";
import {
  APP_LANGUAGES,
  AUDIO_BITRATES,
  AUDIO_FORMATS,
  COOKIE_BROWSERS,
  VIDEO_FORMATS,
  VIDEO_FPS_OPTIONS,
  VIDEO_QUALITIES,
  type AppLanguage,
  type AppSettings,
  type ToolsStatus,
  type UpdateLogEvent,
} from "../types/kino";
import { formatFpsLabel, formatQualityLabel } from "../utils/formatters";
import type { AppUpdateProgress, AvailableAppUpdate } from "../utils/updater";
import { UiIcon } from "./UiIcon";

interface DropdownOption {
  value: string;
  label: string;
}

interface SettingsDropdownProps {
  id: string;
  label: string;
  hideLabel?: boolean;
  value: string;
  options: readonly DropdownOption[];
  onChange: (nextValue: string) => void;
}

function SettingsDropdown({
  id,
  label,
  hideLabel = false,
  value,
  options,
  onChange,
}: SettingsDropdownProps) {
  const uid = useId().replace(/:/g, "");
  const popId = `settings-pop-${uid}`;
  const anchorName = `--settings-sel-${uid}`;
  const popoverRef = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);

  const selectedLabel = options.find((o) => o.value === value)?.label ?? value;

  useEffect(() => {
    const el = popoverRef.current;
    if (!el) return;
    const onToggle = (ev: Event) => {
      const next = (ev as Event & { newState?: string }).newState;
      setOpen(next === "open");
    };
    el.addEventListener("toggle", onToggle);
    return () => el.removeEventListener("toggle", onToggle);
  }, []);

  function closePopover() {
    const el = popoverRef.current as (HTMLDivElement & { hidePopover?: () => void }) | null;
    if (el && typeof el.hidePopover === "function") {
      try {
        el.hidePopover();
      } catch {
        // Ignore if already closed
      }
    }
  }

  function handleOptionKeyDown(e: ReactKeyboardEvent<HTMLDivElement>) {
    const buttons = Array.from(
      e.currentTarget.querySelectorAll<HTMLButtonElement>('[role="option"]')
    );
    if (buttons.length === 0) return;
    const idx = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (e.key === "ArrowDown") {
      e.preventDefault();
      buttons[(idx + 1) % buttons.length]?.focus();
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      buttons[(idx - 1 + buttons.length) % buttons.length]?.focus();
    } else if (e.key === "Home") {
      e.preventDefault();
      buttons[0]?.focus();
    } else if (e.key === "End") {
      e.preventDefault();
      buttons[buttons.length - 1]?.focus();
    }
  }

  return (
    <div className="settings-select-field">
      {!hideLabel && (
        <label className="settings-select-label" htmlFor={id}>
          {label}
        </label>
      )}

      <button
        id={id}
        type="button"
        className={`kino-select kino-select-trigger ${open ? "is-open" : ""}`}
        style={{ anchorName } as CSSProperties}
        aria-label={hideLabel ? label : undefined}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={popId}
        {...({ popovertarget: popId } as Record<string, string>)}
      >
        <span className="kino-select-value">{selectedLabel}</span>
        <UiIcon
          name="angle-small-down"
          size={14}
          className={`kino-select-chevron ${open ? "is-open" : ""}`}
        />
      </button>

      <div
        ref={popoverRef}
        id={popId}
        role="listbox"
        aria-label={label}
        {...({ popover: "auto" } as Record<string, string>)}
        className="kino-popover kino-select-popover"
        data-lenis-prevent
        style={{ positionAnchor: anchorName } as CSSProperties}
        onKeyDown={handleOptionKeyDown}
      >
        {options.map((opt) => {
          const isSelected = opt.value === value;
          return (
            <button
              key={opt.value}
              type="button"
              role="option"
              aria-selected={isSelected}
              className={`kino-popover-option ${isSelected ? "is-selected" : ""}`}
              onClick={() => {
                onChange(opt.value);
                closePopover();
              }}
            >
              <span>{opt.label}</span>
              {isSelected && <UiIcon name="check" size={11} />}
            </button>
          );
        })}
      </div>
    </div>
  );
}

interface SettingsViewProps {
  settings: AppSettings;
  toolsStatus: ToolsStatus | null;
  updateLogs: UpdateLogEvent[];
  checkingAllUpdates: boolean;
  updatingTool: string | null;
  onUpdateSettings: (next: AppSettings) => Promise<void>;
  onPickOutputFolder: () => Promise<void>;
  onResetOutputFolder: () => Promise<void>;
  onOpenOutputFolder: () => Promise<void>;
  onCheckAllUpdates: () => Promise<void>;
  onUpdateYtdlp: () => Promise<void>;
  onUpdateFfmpeg: () => Promise<void>;
  onInstallDeno: () => Promise<void>;
  onClearYtdlpCache: () => Promise<void>;
  appVersion: string;
  appUpdate: AvailableAppUpdate | null;
  appUpdateCheckedOnce: boolean;
  installingAppUpdate: boolean;
  appUpdateProgress: AppUpdateProgress | null;
  appUpdateError: string | null;
  onInstallAppUpdate: () => Promise<void>;
  scrollToUpdatesNonce?: number;
  onConsumeScrollToUpdates?: () => void;
}

export function SettingsView({
  settings,
  toolsStatus,
  updateLogs,
  checkingAllUpdates,
  updatingTool,
  onUpdateSettings,
  onPickOutputFolder,
  onResetOutputFolder,
  onOpenOutputFolder,
  onCheckAllUpdates,
  onUpdateYtdlp,
  onUpdateFfmpeg,
  onInstallDeno,
  onClearYtdlpCache,
  appVersion,
  appUpdate,
  appUpdateCheckedOnce,
  installingAppUpdate,
  appUpdateProgress,
  appUpdateError,
  onInstallAppUpdate,
  scrollToUpdatesNonce = 0,
  onConsumeScrollToUpdates,
}: SettingsViewProps) {
  const { lang, t } = useI18n();
  const [savedToast, setSavedToast] = useState(false);
  const [highlightUpdates, setHighlightUpdates] = useState(false);
  const timerRef = useRef<number | null>(null);
  const highlightTimerRef = useRef<number | null>(null);
  const logBoxRef = useRef<HTMLDivElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const updatesCardRef = useRef<HTMLDivElement>(null);
  const lenisRef = useSmoothScroll(scrollRef, contentRef);

  useEffect(() => {
    if (!scrollToUpdatesNonce) return;
    let raf2 = 0;
    const raf1 = window.requestAnimationFrame(() => {
      raf2 = window.requestAnimationFrame(() => {
        const target = updatesCardRef.current;
        if (!target) return;
        if (lenisRef.current) {
          lenisRef.current.scrollTo(target, { offset: -28, duration: 0.85 });
        } else {
          target.scrollIntoView({ behavior: "smooth", block: "start" });
        }
        setHighlightUpdates(true);
        onConsumeScrollToUpdates?.();
        if (highlightTimerRef.current) window.clearTimeout(highlightTimerRef.current);
        highlightTimerRef.current = window.setTimeout(() => setHighlightUpdates(false), 1800);
      });
    });
    return () => {
      window.cancelAnimationFrame(raf1);
      if (raf2) window.cancelAnimationFrame(raf2);
    };
  }, [scrollToUpdatesNonce, lenisRef, onConsumeScrollToUpdates]);

  useEffect(() => {
    return () => {
      if (highlightTimerRef.current) window.clearTimeout(highlightTimerRef.current);
    };
  }, []);

  useEffect(() => {
    if (logBoxRef.current) {
      logBoxRef.current.scrollTop = logBoxRef.current.scrollHeight;
    }
  }, [updateLogs]);

  async function patchSettings(partial: Partial<AppSettings>) {
    const next = { ...settings, ...partial };
    await onUpdateSettings(next);
    setSavedToast(true);
    if (timerRef.current) window.clearTimeout(timerRef.current);
    timerRef.current = window.setTimeout(() => setSavedToast(false), 1800);
  }

  const cpuThreads = toolsStatus?.cpuThreads ?? 16;

  return (
    <section className="downloads-view" aria-label={t.settings.aria}>
      <div className="kino-fade-top" aria-hidden="true" />

      <div ref={scrollRef} className="panel-scroll kino-scroll">
        <div ref={contentRef} className="panel-column kino-view-enter">
          <div className="panel-header">
            <div>
              <h1 className="panel-title">{t.settings.title}</h1>
            </div>
            {savedToast && (
              <span className="panel-saved-pill" role="status">
                {t.settings.saved}
              </span>
            )}
          </div>

          {/* 1. Langue */}
          <div className="settings-card">
            <div className="settings-card-header settings-lang-header">
              <div>
                <h2 className="settings-card-title">{t.settings.languageTitle}</h2>
                <p className="settings-card-desc">{t.settings.languageDesc}</p>
              </div>
              <div className="settings-lang-select">
                <SettingsDropdown
                  id="sel-app-language"
                  label={t.settings.languageLabel}
                  hideLabel
                  value={settings.language}
                  options={APP_LANGUAGES.map((l) => ({ value: l.id, label: l.label }))}
                  onChange={(val) => patchSettings({ language: val as AppLanguage })}
                />
              </div>
            </div>
          </div>

          {/* 2. Accessibilité */}
          <div className="settings-card">
            <div className="settings-card-header">
              <div>
                <h2 className="settings-card-title">{t.settings.accessibilityTitle}</h2>
                <p className="settings-card-desc">{t.settings.accessibilityDesc}</p>
              </div>
              <label className="kino-switch" title={t.settings.reducedAnimationsAria}>
                <input
                  type="checkbox"
                  checked={settings.reducedAnimations}
                  onChange={(e) =>
                    patchSettings({ reducedAnimations: e.target.checked })
                  }
                  aria-label={t.settings.reducedAnimationsAria}
                />
              </label>
            </div>
          </div>

          {/* 2. Dossier de sortie */}
          <div className="settings-card">
            <div className="settings-card-header">
              <h2 className="settings-card-title">{t.settings.outputFolderTitle}</h2>
            </div>

            <div className="settings-folder-row">
              <div className="settings-path-box" title={settings.outputDir}>
                {settings.outputDir}
              </div>
              <button
                type="button"
                className="kino-btn kino-btn-accent"
                onClick={onPickOutputFolder}
              >
                {t.settings.browse}
              </button>
              <button
                type="button"
                className="kino-btn"
                onClick={onOpenOutputFolder}
              >
                {t.settings.open}
              </button>
              <button
                type="button"
                className="kino-btn"
                onClick={onResetOutputFolder}
                title={t.settings.resetDefaultTitle}
              >
                {t.settings.resetDefault}
              </button>
            </div>
          </div>

          {/* 3. Formats de sortie par défaut (Listes déroulantes) */}
          <div className="settings-card">
            <div className="settings-card-header">
              <h2 className="settings-card-title">{t.settings.defaultFormatsTitle}</h2>
            </div>

            <div className="settings-select-grid">
              <SettingsDropdown
                id="sel-video-format"
                label={t.settings.videoFormat}
                value={settings.defaultVideoFormat}
                options={VIDEO_FORMATS.map((fmt) => ({ value: fmt, label: fmt }))}
                onChange={(val) => patchSettings({ defaultVideoFormat: val })}
              />

              <SettingsDropdown
                id="sel-video-quality"
                label={t.settings.videoQuality}
                value={settings.defaultVideoQuality}
                options={VIDEO_QUALITIES.map((q) => ({
                  value: q,
                  label: formatQualityLabel(q, lang),
                }))}
                onChange={(val) => patchSettings({ defaultVideoQuality: val })}
              />

              <SettingsDropdown
                id="sel-video-fps"
                label={t.settings.fps}
                value={settings.defaultFps}
                options={VIDEO_FPS_OPTIONS.map((fpsOpt) => ({
                  value: fpsOpt,
                  label: formatFpsLabel(fpsOpt, lang),
                }))}
                onChange={(val) => patchSettings({ defaultFps: val })}
              />

              <SettingsDropdown
                id="sel-audio-format"
                label={t.settings.audioFormat}
                value={settings.defaultAudioFormat}
                options={AUDIO_FORMATS.map((fmt) => ({ value: fmt, label: fmt }))}
                onChange={(val) => patchSettings({ defaultAudioFormat: val })}
              />

              <SettingsDropdown
                id="sel-audio-bitrate"
                label={t.settings.audioBitrate}
                value={settings.defaultAudioBitrate}
                options={AUDIO_BITRATES.map((br) => ({ value: br, label: br }))}
                onChange={(val) => patchSettings({ defaultAudioBitrate: val })}
              />
            </div>
          </div>

          {/* 4. Performances & YouTube */}
          <div className="settings-card">
            <div className="settings-card-header">
              <div>
                <h2 className="settings-card-title">{t.settings.perfTitle}</h2>
                <p className="settings-card-desc">{t.settings.perfDesc(cpuThreads)}</p>
              </div>
              <label className="kino-switch" title={t.settings.multithreadingAria}>
                <input
                  type="checkbox"
                  checked={settings.multithreadingEnabled}
                  onChange={(e) =>
                    patchSettings({ multithreadingEnabled: e.target.checked })
                  }
                  aria-label={t.settings.multithreadingAria}
                />
              </label>
            </div>

            <div className="settings-grid-2">
              <div className="settings-field">
                <label className="settings-label-row" htmlFor="kino-thread-slider">
                  <span>{t.settings.threads}</span>
                  <span className="settings-label-value">
                    {settings.multithreadingEnabled ? `${settings.threadCount}` : "1"}
                  </span>
                </label>
                <input
                  id="kino-thread-slider"
                  type="range"
                  className="kino-slider"
                  min={1}
                  max={32}
                  step={1}
                  disabled={!settings.multithreadingEnabled}
                  value={settings.threadCount}
                  aria-valuetext={t.settings.threadsValue(settings.threadCount)}
                  style={
                    {
                      "--attr-min": 1,
                      "--attr-max": 32,
                      "--control-value": settings.threadCount,
                    } as CSSProperties
                  }
                  onChange={(e) =>
                    patchSettings({ threadCount: Number(e.target.value) })
                  }
                />
              </div>

              <div className="settings-field">
                <label className="settings-label-row" htmlFor="kino-concurrent-slider">
                  <span>{t.settings.concurrent}</span>
                  <span className="settings-label-value">
                    {t.settings.concurrentMax(settings.maxConcurrentDownloads)}
                  </span>
                </label>
                <input
                  id="kino-concurrent-slider"
                  type="range"
                  className="kino-slider"
                  min={1}
                  max={6}
                  step={1}
                  value={settings.maxConcurrentDownloads}
                  aria-valuetext={t.settings.concurrentAria(settings.maxConcurrentDownloads)}
                  style={
                    {
                      "--attr-min": 1,
                      "--attr-max": 6,
                      "--control-value": settings.maxConcurrentDownloads,
                    } as CSSProperties
                  }
                  onChange={(e) =>
                    patchSettings({ maxConcurrentDownloads: Number(e.target.value) })
                  }
                />
              </div>
            </div>

            <div className="settings-inline-bar">
              <div className="settings-inline-select">
                <SettingsDropdown
                  id="sel-cookies-browser"
                  label={t.settings.cookiesLabel}
                  value={settings.cookiesBrowser ?? ""}
                  options={COOKIE_BROWSERS.map((b) => ({
                    value: b.id ?? "",
                    label: b.id === null ? t.settings.cookiesNone : b.label,
                  }))}
                  onChange={(val) =>
                    patchSettings({
                      cookiesBrowser: val === "" ? null : val,
                    })
                  }
                />
              </div>

              <button
                type="button"
                className="kino-btn"
                disabled={updatingTool !== null}
                onClick={onClearYtdlpCache}
              >
                {t.settings.clearCache}
              </button>
            </div>
          </div>

          {/* 6. Mises à jour & Moteurs */}
          <div
            id="settings-updates-section"
            ref={updatesCardRef}
            className={`settings-card ${highlightUpdates ? "is-highlight" : ""}`}
          >
            <div className="settings-card-header">
              <h2 className="settings-card-title">{t.settings.updatesTitle}</h2>
              <button
                type="button"
                className="kino-btn kino-btn-accent"
                disabled={checkingAllUpdates || updatingTool !== null || installingAppUpdate}
                onClick={onCheckAllUpdates}
              >
                <UiIcon
                  name="refresh"
                  size={12}
                  className={checkingAllUpdates ? "kino-spin" : undefined}
                />
                <span>{checkingAllUpdates ? t.settings.checking : t.settings.checkAllUpdates}</span>
              </button>
            </div>

            {(() => {
              const appIsUpToDate = appUpdateCheckedOnce && !appUpdate && !appUpdateError;
              const ytdlp = toolsStatus?.ytdlp;
              const ffmpeg = toolsStatus?.ffmpeg;
              const jsRuntime = toolsStatus?.jsRuntime;

              const ytdlpUpToDate = Boolean(
                ytdlp?.installed && ytdlp.latestVersion && !ytdlp.updateAvailable
              );
              const ffmpegUpToDate = Boolean(
                ffmpeg?.installed && ffmpeg.latestVersion && !ffmpeg.updateAvailable
              );
              const jsUpToDate = Boolean(
                jsRuntime?.installed && jsRuntime.latestVersion && !jsRuntime.updateAvailable
              );

              const showYtdlpAction = Boolean(
                toolsStatus &&
                  (!ytdlp?.installed || ytdlp.updateAvailable || updatingTool === "yt-dlp")
              );
              const showFfmpegAction = Boolean(
                toolsStatus &&
                  (!ffmpeg?.installed || ffmpeg.updateAvailable || updatingTool === "FFmpeg")
              );
              const showJsAction = Boolean(
                toolsStatus &&
                  (!jsRuntime?.installed || jsRuntime.updateAvailable || updatingTool === "Deno")
              );

              return (
                <>
                  {/* DOWN+ App Row */}
                  <div className="tool-row">
                    <div className="tool-info">
                      <div className="tool-name-line">
                        <span className="tool-name">DOWN+</span>
                        <span
                          className={`tool-badge ${
                            appIsUpToDate ? "is-ok" : appUpdate ? "is-outdated" : ""
                          }`}
                        >
                          v{appVersion}
                        </span>
                        {appUpdate && (
                          <span className="tool-badge is-update">→ v{appUpdate.version}</span>
                        )}
                      </div>
                      {appUpdateError && <span className="tool-path">{appUpdateError}</span>}
                    </div>

                    {appUpdate || installingAppUpdate ? (
                      <button
                        type="button"
                        className="kino-btn kino-btn-accent"
                        disabled={installingAppUpdate}
                        onClick={onInstallAppUpdate}
                      >
                        {installingAppUpdate
                          ? appUpdateProgress?.percent != null
                            ? `${appUpdateProgress.percent}%`
                            : t.settings.installing
                          : t.settings.update}
                      </button>
                    ) : appIsUpToDate ? (
                      <span className="tool-status-pill is-ok">
                        <UiIcon name="check" size={11} />
                        <span>{t.settings.upToDate}</span>
                      </span>
                    ) : null}
                  </div>

                  {installingAppUpdate && (
                    <progress
                      className="kino-progress setup-progress-bar"
                      max={100}
                      value={appUpdateProgress?.percent ?? undefined}
                      aria-label={t.settings.appUpdateProgressAria}
                    />
                  )}

                  {/* yt-dlp Row */}
                  <div className="tool-row" title={ytdlp?.path ?? undefined}>
                    <div className="tool-info">
                      <div className="tool-name-line">
                        <span className="tool-name">yt-dlp</span>
                        {!toolsStatus ? (
                          <span className="tool-badge">…</span>
                        ) : ytdlp?.installed ? (
                          <span
                            className={`tool-badge ${
                              ytdlpUpToDate ? "is-ok" : ytdlp.updateAvailable ? "is-outdated" : ""
                            }`}
                          >
                            v{ytdlp.version ?? "?"}
                          </span>
                        ) : (
                          <span className="tool-badge is-missing">{t.settings.missing}</span>
                        )}
                        {ytdlp?.updateAvailable && ytdlp.latestVersion && (
                          <span className="tool-badge is-update">→ v{ytdlp.latestVersion}</span>
                        )}
                      </div>
                    </div>

                    {showYtdlpAction ? (
                      <button
                        type="button"
                        className="kino-btn kino-btn-accent"
                        disabled={updatingTool !== null}
                        onClick={onUpdateYtdlp}
                      >
                        {updatingTool === "yt-dlp"
                          ? t.settings.updating
                          : ytdlp?.installed
                            ? t.settings.update
                            : t.settings.install}
                      </button>
                    ) : ytdlpUpToDate ? (
                      <span className="tool-status-pill is-ok">
                        <UiIcon name="check" size={11} />
                        <span>{t.settings.upToDate}</span>
                      </span>
                    ) : null}
                  </div>

                  {/* FFmpeg Row */}
                  <div className="tool-row" title={ffmpeg?.path ?? undefined}>
                    <div className="tool-info">
                      <div className="tool-name-line">
                        <span className="tool-name">FFmpeg</span>
                        {!toolsStatus ? (
                          <span className="tool-badge">…</span>
                        ) : ffmpeg?.installed ? (
                          <span
                            className={`tool-badge ${
                              ffmpegUpToDate ? "is-ok" : ffmpeg.updateAvailable ? "is-outdated" : ""
                            }`}
                          >
                            v{ffmpeg.version ?? "?"}
                          </span>
                        ) : (
                          <span className="tool-badge is-missing">{t.settings.missing}</span>
                        )}
                        {ffmpeg?.updateAvailable && ffmpeg.latestVersion && (
                          <span className="tool-badge is-update">→ v{ffmpeg.latestVersion}</span>
                        )}
                      </div>
                    </div>

                    {showFfmpegAction ? (
                      <button
                        type="button"
                        className="kino-btn kino-btn-accent"
                        disabled={updatingTool !== null}
                        onClick={onUpdateFfmpeg}
                      >
                        {updatingTool === "FFmpeg"
                          ? t.settings.updating
                          : ffmpeg?.installed
                            ? t.settings.update
                            : t.settings.install}
                      </button>
                    ) : ffmpegUpToDate ? (
                      <span className="tool-status-pill is-ok">
                        <UiIcon name="check" size={11} />
                        <span>{t.settings.upToDate}</span>
                      </span>
                    ) : null}
                  </div>

                  {/* JS Runtime Row */}
                  <div className="tool-row" title={jsRuntime?.path ?? undefined}>
                    <div className="tool-info">
                      <div className="tool-name-line">
                        <span className="tool-name">
                          {t.settings.jsEngine(jsRuntime?.name ?? "Deno")}
                        </span>
                        {!toolsStatus ? (
                          <span className="tool-badge">…</span>
                        ) : jsRuntime?.installed ? (
                          <span
                            className={`tool-badge ${
                              jsUpToDate ? "is-ok" : jsRuntime.updateAvailable ? "is-outdated" : ""
                            }`}
                          >
                            v{jsRuntime.version ?? "?"}
                          </span>
                        ) : (
                          <span className="tool-badge is-missing">{t.settings.missing}</span>
                        )}
                        {jsRuntime?.updateAvailable && jsRuntime.latestVersion && (
                          <span className="tool-badge is-update">→ v{jsRuntime.latestVersion}</span>
                        )}
                      </div>
                    </div>

                    {showJsAction ? (
                      <button
                        type="button"
                        className="kino-btn kino-btn-accent"
                        disabled={updatingTool !== null}
                        onClick={onInstallDeno}
                      >
                        {updatingTool === "Deno"
                          ? t.settings.installing
                          : jsRuntime?.installed
                            ? t.settings.update
                            : t.settings.installDeno}
                      </button>
                    ) : jsUpToDate ? (
                      <span className="tool-status-pill is-ok">
                        <UiIcon name="check" size={11} />
                        <span>{t.settings.upToDate}</span>
                      </span>
                    ) : null}
                  </div>
                </>
              );
            })()}

            {updateLogs.length > 0 && (
              <div
                ref={logBoxRef}
                className="update-log-box kino-scroll"
                data-lenis-prevent
                role="log"
                aria-live="polite"
              >
                {updateLogs.map((entry, idx) => (
                  <div key={idx}>
                    [{entry.tool}] {entry.line}
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      </div>
    </section>
  );
}
