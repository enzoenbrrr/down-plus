import {
  memo,
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import { createPortal } from "react-dom";
import { useI18n } from "../i18n";
import type { CoflixEpisode, CoflixMediaData, CoflixServer } from "../types/kino";
import { UiIcon } from "./UiIcon";

export function makeCoflixEpisodeKey(season: number, episode: number): string {
  return `S${season}E${episode}`;
}

export function formatSeasonEpisodeCode(season: number, episode: number): string {
  return `S${String(season).padStart(2, "0")}E${String(episode).padStart(2, "0")}`;
}

export function formatCoflixServerLabel(server: CoflixServer): string {
  const host = server.host.trim();
  const lang = server.language.trim();
  if (host && lang) return `${host} • ${lang}`;
  return host || lang || "Coflix";
}

function scoreCoflixServer(
  server: CoflixServer,
  preferredLang: string | null,
  preferredHost: string | null
): number {
  let score = 0;
  const lang = server.language.trim().toUpperCase();
  const host = server.host.trim().toLowerCase();

  if (preferredHost && host === preferredHost.trim().toLowerCase()) {
    score += 1000;
  }
  if (preferredLang && lang === preferredLang.trim().toUpperCase()) {
    score += 400;
  }
  if (server.direct && server.sourceGroup === 1) {
    score += 160;
  }

  if (lang === "VF" || lang === "VFF" || lang === "FRENCH" || lang === "FR") score += 55;
  else if (lang === "VFQ" || lang === "TRUEFRENCH") score += 45;
  else if (lang === "VOSTFR") score += 30;
  else if (lang === "VO") score += 15;

  if (host.includes("vidzy")) score += 95;
  else if (host.includes("voe")) score += 90;
  else if (host.includes("uqload")) score += 65;
  else if (host.includes("lecteurvideo")) score += 45;
  else if (
    host.includes("filemoon") ||
    host.includes("lulustream") ||
    host.includes("wishonly") ||
    host.includes("streamwish")
  ) {
    score += 35;
  } else if (
    host.includes("darkibox") ||
    host.includes("vidmoly") ||
    host.includes("vidoza") ||
    host.includes("emmmmbed")
  ) {
    score += 15;
  }

  if (server.top) score += 8;
  if (server.active) score += 4;
  return score;
}

export function pickDefaultCoflixServer(
  servers: CoflixServer[],
  preferredLang: string | null = null,
  preferredHost: string | null = null
): CoflixServer | null {
  if (!servers || servers.length === 0) return null;
  let best = servers[0];
  let bestScore = scoreCoflixServer(best, preferredLang, preferredHost);
  for (let i = 1; i < servers.length; i++) {
    const s = scoreCoflixServer(servers[i], preferredLang, preferredHost);
    if (s > bestScore) {
      bestScore = s;
      best = servers[i];
    }
  }
  return best;
}

type PopoverEl = HTMLDivElement & {
  showPopover?: (options?: { source?: HTMLElement }) => void;
  hidePopover?: () => void;
};

interface CoflixPanelProps {
  coflix: CoflixMediaData;
  showPreview: boolean;
  isDisabled: boolean;
  // Movie state
  selectedMovieServerIndex: number | null;
  onSelectMovieServer: (index: number) => void;
  // Series state
  activeSeason: number;
  onChangeSeason: (season: number) => void;
  selectedEpisodeKeys: Set<string>;
  queuedEpisodeKeys: Set<string>;
  submittingEpisodeKey: string | null;
  episodeServerOverrides: Record<string, CoflixServer>;
  preferredLang: string | null;
  preferredHost: string | null;
  resolvingEpisodeKey: string | null;
  onToggleEpisode: (season: number, episode: number) => void;
  onToggleSeasonAll: (season: number) => void;
  onSelectEntireSeries: () => void;
  onClearAllEpisodes: () => void;
  onSelectEpisodeServer: (season: number, episode: number, server: CoflixServer) => void;
  onRequestEpisodeServers: (ep: CoflixEpisode) => Promise<void>;
  onApplyPreset: (lang: string | null, host: string | null) => void;
  onQuickDownloadEpisode: (ep: CoflixEpisode) => Promise<void>;
}

export const CoflixPanel = memo(function CoflixPanel({
  coflix,
  showPreview,
  isDisabled,
  selectedMovieServerIndex,
  onSelectMovieServer,
  activeSeason,
  onChangeSeason,
  selectedEpisodeKeys,
  queuedEpisodeKeys,
  submittingEpisodeKey,
  episodeServerOverrides,
  preferredLang,
  preferredHost,
  resolvingEpisodeKey,
  onToggleEpisode,
  onToggleSeasonAll,
  onSelectEntireSeries,
  onClearAllEpisodes,
  onSelectEpisodeServer,
  onRequestEpisodeServers,
  onApplyPreset,
  onQuickDownloadEpisode,
}: CoflixPanelProps) {
  const { t } = useI18n();
  const uid = useId().replace(/:/g, "");
  const presetPopId = `coflix-preset-${uid}`;
  const serverPopId = `coflix-srv-pop-${uid}`;

  // Movie language filter
  const [movieLangFilter, setMovieLangFilter] = useState<string>("ALL");

  // Shared viewport-aware popover state for per-episode server picker
  const [openPickerEpisode, setOpenPickerEpisode] = useState<{
    season: number;
    episode: number;
  } | null>(null);
  const serverPopRef = useRef<HTMLDivElement>(null);
  const triggerAnchorRef = useRef<HTMLElement | null>(null);

  const tablistRef = useRef<HTMLDivElement>(null);

  const isSeries = coflix.seasons.length > 0;

  useEffect(() => {
    setMovieLangFilter("ALL");
    setOpenPickerEpisode(null);
  }, [coflix.postId, coflix.slug]);

  const closePopoverById = useCallback((id: string) => {
    const el = document.getElementById(id) as PopoverEl | null;
    if (el && typeof el.hidePopover === "function") {
      try {
        el.hidePopover();
      } catch {
        // Ignore if already closed
      }
    }
  }, []);

  // Keep active season tab scrolled smoothly into view (Modern Web Guidance `tabs` pattern)
  useEffect(() => {
    if (!isSeries || !tablistRef.current) return;
    const activeTab = tablistRef.current.querySelector<HTMLButtonElement>(
      `[data-season="${activeSeason}"]`
    );
    activeTab?.scrollIntoView({
      block: "nearest",
      inline: "nearest",
      container: "nearest",
    } as ScrollIntoViewOptions);
  }, [isSeries, activeSeason]);

  // Listen to native popover toggle to clear open episode state on light-dismiss
  useEffect(() => {
    const el = serverPopRef.current;
    if (!el) return;
    const onToggle = (ev: Event) => {
      const nextState = (ev as Event & { newState?: string }).newState;
      if (nextState !== "open") {
        setOpenPickerEpisode(null);
      }
    };
    el.addEventListener("toggle", onToggle);
    return () => el.removeEventListener("toggle", onToggle);
  }, []);

  const positionAndShowServerPopover = useCallback((triggerEl: HTMLElement) => {
    const pop = serverPopRef.current as PopoverEl | null;
    if (!pop) return;
    triggerAnchorRef.current = triggerEl;

    const supportsAnchor =
      typeof CSS !== "undefined" &&
      CSS.supports("position-area", "block-end span-inline-start") &&
      CSS.supports("anchor-name", "--a");

    try {
      if (pop.matches(":popover-open")) {
        pop.hidePopover?.();
      }
    } catch {
      // Ignore
    }

    if (supportsAnchor) {
      pop.style.removeProperty("left");
      pop.style.removeProperty("top");
      try {
        pop.showPopover?.({ source: triggerEl });
      } catch {
        pop.showPopover?.();
      }
    } else {
      try {
        pop.showPopover?.();
      } catch {
        // Ignore
      }
      requestAnimationFrame(() => {
        const tr = triggerEl.getBoundingClientRect();
        const pr = pop.getBoundingClientRect();
        const pad = 12;
        const left = Math.max(
          pad,
          Math.min(tr.right - pr.width, window.innerWidth - pr.width - pad)
        );
        const fitsBelow = tr.bottom + 6 + pr.height <= window.innerHeight - pad;
        const top = fitsBelow
          ? tr.bottom + 6
          : Math.max(pad, tr.top - pr.height - 6);
        pop.style.left = `${left}px`;
        pop.style.top = `${top}px`;
      });
    }
  }, []);

  const handleOpenEpisodeServerPicker = useCallback(
    (ep: CoflixEpisode, triggerEl: HTMLElement) => {
      setOpenPickerEpisode({ season: ep.season, episode: ep.number });
      positionAndShowServerPopover(triggerEl);
      if (!ep.serversLoaded && ep.servers.length === 0) {
        onRequestEpisodeServers(ep).catch(() => {});
      }
    },
    [positionAndShowServerPopover, onRequestEpisodeServers]
  );

  // --- Movie Mode: Server selector strip ---
  const movieLanguages = useMemo(() => {
    const langs = new Set<string>();
    for (const srv of coflix.servers) {
      if (srv.language.trim()) langs.add(srv.language.trim().toUpperCase());
    }
    return Array.from(langs);
  }, [coflix.servers]);

  const visibleMovieServers = useMemo(() => {
    if (movieLangFilter === "ALL") return coflix.servers;
    return coflix.servers.filter(
      (s) => s.language.trim().toUpperCase() === movieLangFilter
    );
  }, [coflix.servers, movieLangFilter]);

  if (!isSeries) {
    if (coflix.servers.length === 0) return null;
    const effectiveMovieServer =
      coflix.servers.find((s) => s.index === selectedMovieServerIndex) ??
      pickDefaultCoflixServer(coflix.servers);

    return (
      <div className="kino-coflix-movie-section">
        <div className="kino-coflix-movie-head">
          <span className="kino-coflix-section-label">
            <UiIcon name="play-alt" size={11} />
            <span>{t.input.movieServersHeading}</span>
          </span>

          {movieLanguages.length > 1 && (
            <div className="kino-coflix-lang-pills" role="group">
              <button
                type="button"
                className={`kino-coflix-lang-pill ${movieLangFilter === "ALL" ? "is-active" : ""}`}
                tabIndex={showPreview ? 0 : -1}
                onClick={() => setMovieLangFilter("ALL")}
              >
                {t.input.serverLangAll}
              </button>
              {movieLanguages.map((lg) => (
                <button
                  key={lg}
                  type="button"
                  className={`kino-coflix-lang-pill ${movieLangFilter === lg ? "is-active" : ""}`}
                  tabIndex={showPreview ? 0 : -1}
                  onClick={() => setMovieLangFilter(lg)}
                >
                  {lg}
                </button>
              ))}
            </div>
          )}
        </div>

        <div className="kino-coflix-server-chips kino-scroll" data-lenis-prevent>
          {visibleMovieServers.map((srv) => {
            const isSelected = effectiveMovieServer?.index === srv.index;
            return (
              <button
                key={`${srv.sourceGroup}-${srv.index}`}
                type="button"
                className={`kino-coflix-server-chip ${isSelected ? "is-selected" : ""} ${srv.direct ? "is-direct" : ""}`}
                tabIndex={showPreview ? 0 : -1}
                disabled={isDisabled}
                onClick={() => onSelectMovieServer(srv.index)}
              >
                {srv.direct && <UiIcon name="bolt" size={10} className="kino-direct-bolt" />}
                <span className="kino-coflix-server-chip-host">{srv.host}</span>
                {srv.language && (
                  <span className="kino-coflix-server-chip-lang">{srv.language}</span>
                )}
              </button>
            );
          })}
        </div>
      </div>
    );
  }

  // --- Series / Anime / Dorama Mode ---
  const currentSeasonObj =
    coflix.seasons.find((s) => s.number === activeSeason) ?? coflix.seasons[0];
  const currentEpisodes = currentSeasonObj?.episodes ?? [];

  const selectionStats = useMemo(() => {
    const selectedSeasons = new Set<number>();
    const countBySeason = new Map<number, number>();
    let totalSelected = 0;

    for (const season of coflix.seasons) {
      let sCount = 0;
      for (const ep of season.episodes) {
        if (selectedEpisodeKeys.has(makeCoflixEpisodeKey(season.number, ep.number))) {
          sCount++;
          totalSelected++;
          selectedSeasons.add(season.number);
        }
      }
      if (sCount > 0) countBySeason.set(season.number, sCount);
    }
    return {
      totalSelected,
      seasonsCount: selectedSeasons.size,
      countBySeason,
    };
  }, [coflix.seasons, selectedEpisodeKeys]);

  const currentSeasonSelectedCount =
    selectionStats.countBySeason.get(currentSeasonObj?.number ?? 0) ?? 0;
  const allCurrentSeasonSelected =
    currentEpisodes.length > 0 && currentSeasonSelectedCount === currentEpisodes.length;

  // Aggregate known languages & hosts across loaded episodes for the quick Preset popover
  const { knownLanguages, knownHosts } = useMemo(() => {
    const langs = new Set<string>();
    const hosts = new Set<string>();
    for (const season of coflix.seasons) {
      for (const ep of season.episodes) {
        for (const s of ep.servers) {
          if (s.language.trim()) langs.add(s.language.trim().toUpperCase());
          if (s.host.trim()) hosts.add(s.host.trim());
        }
      }
    }
    return {
      knownLanguages: Array.from(langs),
      knownHosts: Array.from(hosts).slice(0, 12),
    };
  }, [coflix.seasons]);

  const activePickerEpisodeObj = useMemo(() => {
    if (!openPickerEpisode) return null;
    const season = coflix.seasons.find((s) => s.number === openPickerEpisode.season);
    return season?.episodes.find((e) => e.number === openPickerEpisode.episode) ?? null;
  }, [coflix.seasons, openPickerEpisode]);

  const activePickerKey = activePickerEpisodeObj
    ? makeCoflixEpisodeKey(activePickerEpisodeObj.season, activePickerEpisodeObj.number)
    : null;

  const activePickerSelectedServer = useMemo(() => {
    if (!activePickerEpisodeObj || !activePickerKey) return null;
    return (
      episodeServerOverrides[activePickerKey] ??
      pickDefaultCoflixServer(activePickerEpisodeObj.servers, preferredLang, preferredHost)
    );
  }, [activePickerEpisodeObj, activePickerKey, episodeServerOverrides, preferredLang, preferredHost]);

  const presetButtonLabel =
    preferredHost && preferredLang
      ? `${preferredHost} • ${preferredLang}`
      : preferredHost
        ? preferredHost
        : preferredLang
          ? `${t.input.serverPickerLabel} • ${preferredLang}`
          : t.input.serverPresetBestDirect;

  const serverPickerPortal =
    typeof document !== "undefined"
      ? createPortal(
          <div
            ref={serverPopRef}
            id={serverPopId}
            {...({ popover: "auto" } as Record<string, string>)}
            className="kino-popover kino-coflix-server-popover"
            style={{ positionAnchor: `--coflix-ep-anchor-${uid}` } as CSSProperties}
          >
            {activePickerEpisodeObj && (
              <>
                <span className="kino-popover-group-label">
                  {formatSeasonEpisodeCode(
                    activePickerEpisodeObj.season,
                    activePickerEpisodeObj.number
                  )}{" "}
                  · {t.input.serverPickerLabel}
                </span>

                {!activePickerEpisodeObj.serversLoaded ||
                resolvingEpisodeKey === activePickerKey ? (
                  <div className="kino-coflix-pop-loading">
                    <span className="kino-skeleton kino-skeleton-ep-size" />
                    <span>{t.input.serverLoading}</span>
                  </div>
                ) : activePickerEpisodeObj.servers.length === 0 ? (
                  <div className="kino-coflix-pop-empty">
                    {activePickerEpisodeObj.resolveError || t.input.serverUnavailable}
                  </div>
                ) : (
                  <div className="kino-coflix-pop-list kino-scroll" data-lenis-prevent>
                    {activePickerEpisodeObj.servers.map((srv) => {
                      const isCurrent =
                        activePickerSelectedServer?.index === srv.index &&
                        activePickerSelectedServer?.sourceGroup === srv.sourceGroup;
                      return (
                        <button
                          key={`${srv.sourceGroup}-${srv.index}`}
                          type="button"
                          className={`kino-popover-option kino-coflix-srv-opt ${isCurrent ? "is-selected" : ""}`}
                          onClick={() => {
                            onSelectEpisodeServer(
                              activePickerEpisodeObj.season,
                              activePickerEpisodeObj.number,
                              srv
                            );
                            closePopoverById(serverPopId);
                          }}
                        >
                          <span className="kino-coflix-srv-opt-main">
                            {srv.direct && (
                              <UiIcon name="bolt" size={10} className="kino-direct-bolt" />
                            )}
                            <span className="kino-coflix-srv-opt-host">{srv.host}</span>
                            {srv.language && (
                              <span className="kino-coflix-srv-opt-lang">{srv.language}</span>
                            )}
                          </span>
                          <span className="kino-coflix-srv-opt-right">
                            <span
                              className={`kino-coflix-srv-kind ${srv.direct ? "is-direct" : ""}`}
                            >
                              {srv.direct
                                ? t.input.serverDirectBadge
                                : t.input.serverEmbedBadge}
                            </span>
                            {isCurrent && <UiIcon name="check" size={11} />}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                )}
              </>
            )}
          </div>,
          document.body
        )
      : null;

  return (
    <div className="kino-coflix-series-section">
      {/* Season Tabs (Modern Web Guidance accessible single-row horizontal tablist) */}
      <div className="kino-coflix-seasons-bar">
        <div
          ref={tablistRef}
          className="kino-coflix-tablist"
          role="tablist"
          aria-label={t.input.seasonsTabsAria}
          {...({ focusgroup: "tablist nomemory" } as Record<string, string>)}
        >
          {coflix.seasons.map((season) => {
            const isSelectedTab = season.number === currentSeasonObj?.number;
            const sSelectedCount = selectionStats.countBySeason.get(season.number) ?? 0;
            return (
              <button
                key={season.number}
                id={`${uid}-season-tab-${season.number}`}
                type="button"
                role="tab"
                data-season={season.number}
                aria-selected={isSelectedTab}
                {...(isSelectedTab ? ({ focusgroupstart: "" } as Record<string, string>) : {})}
                className="kino-coflix-season-tab"
                tabIndex={showPreview ? 0 : -1}
                onClick={() => onChangeSeason(season.number)}
              >
                <span>{t.input.seasonTabLabel(season.number)}</span>
                <span className="kino-coflix-season-ep-count">{season.episodeCount}</span>
                {sSelectedCount > 0 && (
                  <span className="kino-coflix-season-sel-dot" title={`${sSelectedCount}`}>
                    {sSelectedCount}
                  </span>
                )}
              </button>
            );
          })}
        </div>
      </div>

      {/* Compact Toolbar: selection actions + default lecteur preset */}
      <div className="kino-coflix-toolbar">
        <div className="kino-coflix-toolbar-left">
          <span className="kino-episodes-count">
            {selectionStats.totalSelected > 0
              ? t.input.episodesMultiSeasonSelected(
                  selectionStats.totalSelected,
                  selectionStats.seasonsCount
                )
              : t.input.episodesSelectedCount(0, coflix.episodeCount)}
          </span>

          {currentSeasonObj && (
            <button
              type="button"
              className="kino-episodes-toggle"
              tabIndex={showPreview ? 0 : -1}
              disabled={isDisabled}
              onClick={() => onToggleSeasonAll(currentSeasonObj.number)}
            >
              {allCurrentSeasonSelected
                ? t.input.deselectSeasonAll(currentSeasonObj.number)
                : t.input.selectSeasonAll(currentSeasonObj.number)}
            </button>
          )}

          {coflix.seasons.length > 1 && (
            <button
              type="button"
              className="kino-episodes-toggle"
              tabIndex={showPreview ? 0 : -1}
              disabled={isDisabled}
              onClick={
                selectionStats.totalSelected === coflix.episodeCount
                  ? onClearAllEpisodes
                  : onSelectEntireSeries
              }
            >
              {selectionStats.totalSelected === coflix.episodeCount
                ? t.input.clearAllEpisodes
                : t.input.selectEntireSeries}
            </button>
          )}
        </div>

        <div className="kino-coflix-toolbar-right">
          <button
            type="button"
            className={`kino-coflix-preset-btn ${preferredLang || preferredHost ? "is-active" : ""}`}
            tabIndex={showPreview ? 0 : -1}
            disabled={isDisabled}
            {...({ popovertarget: presetPopId } as Record<string, string>)}
            title={t.input.serverApplyPreset}
          >
            <UiIcon name="play-alt" size={11} />
            <span>{presetButtonLabel}</span>
            <UiIcon name="angle-small-down" size={11} />
          </button>

          <div
            id={presetPopId}
            {...({ popover: "auto" } as Record<string, string>)}
            className="kino-popover kino-coflix-preset-popover"
          >
            <span className="kino-popover-group-label">{t.input.serverApplyPreset}</span>
            <button
              type="button"
              className={`kino-popover-option ${!preferredLang && !preferredHost ? "is-selected" : ""}`}
              onClick={() => {
                onApplyPreset(null, null);
                closePopoverById(presetPopId);
              }}
            >
              <span>{t.input.serverPresetBestDirect}</span>
              {!preferredLang && !preferredHost && <UiIcon name="check" size={11} />}
            </button>

            {knownLanguages.length > 0 && (
              <>
                <div className="kino-popover-divider" />
                {knownLanguages.map((lg) => (
                  <button
                    key={`lang-${lg}`}
                    type="button"
                    className={`kino-popover-option ${preferredLang === lg && !preferredHost ? "is-selected" : ""}`}
                    onClick={() => {
                      onApplyPreset(lg, preferredHost);
                      closePopoverById(presetPopId);
                    }}
                  >
                    <span>{lg}</span>
                    {preferredLang === lg && <UiIcon name="check" size={11} />}
                  </button>
                ))}
              </>
            )}

            {knownHosts.length > 0 && (
              <>
                <div className="kino-popover-divider" />
                {knownHosts.map((host) => (
                  <button
                    key={`host-${host}`}
                    type="button"
                    className={`kino-popover-option ${preferredHost === host ? "is-selected" : ""}`}
                    onClick={() => {
                      onApplyPreset(preferredLang, host);
                      closePopoverById(presetPopId);
                    }}
                  >
                    <span>{host}</span>
                    {preferredHost === host && <UiIcon name="check" size={11} />}
                  </button>
                ))}
              </>
            )}
          </div>
        </div>
      </div>

      {/* Spacious Episode List */}
      <div
        role="tabpanel"
        aria-labelledby={
          currentSeasonObj ? `${uid}-season-tab-${currentSeasonObj.number}` : undefined
        }
        className="kino-coflix-tabpanel"
      >
        <ul
          className="kino-episodes-list kino-coflix-episodes-list kino-scroll"
          data-lenis-prevent
          aria-label={t.input.episodesListAria}
        >
          {currentEpisodes.map((ep) => {
            const epKey = makeCoflixEpisodeKey(ep.season, ep.number);
            const epCode = formatSeasonEpisodeCode(ep.season, ep.number);
            const isSelected = selectedEpisodeKeys.has(epKey);
            const isQueued = queuedEpisodeKeys.has(epKey);
            const isEpSubmitting = submittingEpisodeKey === epKey;
            const isLoadingSrv = !ep.serversLoaded || resolvingEpisodeKey === epKey;
            const activeServer =
              episodeServerOverrides[epKey] ??
              pickDefaultCoflixServer(ep.servers, preferredLang, preferredHost);
            const hasOverride = Boolean(episodeServerOverrides[epKey]);
            const serverCount = ep.servers.length;

            return (
              <li
                key={epKey}
                className={`kino-episode-row kino-coflix-ep-row ${isSelected ? "is-selected" : ""} ${isQueued ? "is-queued" : ""}`}
              >
                <button
                  type="button"
                  className="kino-episode-select-btn"
                  tabIndex={showPreview ? 0 : -1}
                  disabled={isDisabled}
                  aria-pressed={isSelected}
                  aria-label={epCode}
                  onClick={() => onToggleEpisode(ep.season, ep.number)}
                >
                  <span
                    className={`kino-episode-check ${isSelected ? "is-checked" : ""}`}
                    aria-hidden="true"
                  >
                    {isSelected && <UiIcon name="check" size={10} />}
                  </span>

                  <span className="kino-episode-badge kino-coflix-ep-code">{epCode}</span>
                </button>

                <div className="kino-coflix-ep-actions">
                  <button
                    type="button"
                    className={`kino-coflix-ep-server-btn ${hasOverride ? "is-custom" : ""} ${activeServer?.direct ? "is-direct" : ""} ${!isLoadingSrv && serverCount === 0 ? "is-empty" : ""}`}
                    tabIndex={showPreview ? 0 : -1}
                    disabled={isDisabled}
                    aria-label={t.input.serverPickerAria(epCode)}
                    style={
                      openPickerEpisode?.season === ep.season &&
                      openPickerEpisode?.episode === ep.number
                        ? ({ anchorName: `--coflix-ep-anchor-${uid}` } as CSSProperties)
                        : undefined
                    }
                    onClick={(e) => handleOpenEpisodeServerPicker(ep, e.currentTarget)}
                  >
                    {isLoadingSrv ? (
                      <span
                        className="kino-skeleton kino-skeleton-ep-srv"
                        aria-hidden="true"
                      />
                    ) : activeServer ? (
                      <>
                        {activeServer.direct && (
                          <UiIcon name="bolt" size={9.5} className="kino-direct-bolt" />
                        )}
                        <span className="kino-coflix-ep-srv-text">
                          {formatCoflixServerLabel(activeServer)}
                        </span>
                        {serverCount > 1 && (
                          <UiIcon
                            name="angle-small-down"
                            size={11}
                            className="kino-coflix-ep-srv-caret"
                          />
                        )}
                      </>
                    ) : (
                      <span className="kino-coflix-ep-srv-text">
                        {t.input.serverUnavailable}
                      </span>
                    )}
                  </button>

                  {isQueued ? (
                    <span className="kino-episode-queued-pill">
                      <UiIcon name="check" size={10} />
                      <span>{t.input.episodeQueuedLabel}</span>
                    </span>
                  ) : (
                    <button
                      type="button"
                      className="kino-episode-dl-btn"
                      tabIndex={showPreview ? 0 : -1}
                      disabled={isDisabled || isEpSubmitting}
                      onClick={() => onQuickDownloadEpisode(ep).catch(() => {})}
                      title={t.input.downloadEpisodeTitle(epCode)}
                      aria-label={t.input.downloadEpisodeTitle(epCode)}
                    >
                      <UiIcon name="download" size={12} />
                    </button>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      </div>

      {serverPickerPortal}
    </div>
  );
});
