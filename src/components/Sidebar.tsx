import { memo } from "react";
import popcornMask from "../assets/figma/popcorn-mask.svg";
import popcornSvg from "../assets/figma/popcorn.svg";
import { useI18n } from "../i18n";
import type { NavSection } from "../types/kino";
import { UiIcon } from "./UiIcon";

interface SidebarProps {
  activeSection: NavSection;
  onSelectSection: (section: NavSection) => void;
  hasUpdateAvailable: boolean;
  onOpenUpdates: () => void;
  collapsed: boolean;
  onToggleCollapse: () => void;
  onOpenGithub: () => void;
  onOpenReleaseNotes: () => void;
}

export const Sidebar = memo(function Sidebar({
  activeSection,
  onSelectSection,
  hasUpdateAvailable,
  onOpenUpdates,
  collapsed,
  onToggleCollapse,
  onOpenGithub,
  onOpenReleaseNotes,
}: SidebarProps) {
  const { t } = useI18n();

  return (
    <aside
      className={`kino-sidebar ${collapsed ? "is-collapsed" : ""}`}
      aria-label={t.nav.mainAria}
    >
      <div className="kino-brand-row">
        <button
          type="button"
          className="kino-brand"
          onClick={() => onSelectSection("home")}
          tabIndex={collapsed ? -1 : 0}
          aria-hidden={collapsed}
          aria-label={`DOWN+ ${t.nav.home}`}
          title="DOWN+"
        >
          <div className="kino-popcorn" aria-hidden="true">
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
          <span className="kino-brand-title">
            DOWN<span className="kino-brand-plus">+</span>
          </span>
        </button>

        <button
          type="button"
          className="kino-sidebar-toggle-btn"
          onClick={onToggleCollapse}
          title={collapsed ? t.nav.expandSidebar : t.nav.collapseSidebar}
          aria-label={collapsed ? t.nav.expandSidebar : t.nav.collapseSidebar}
          aria-expanded={!collapsed}
        >
          <UiIcon
            name="arrow-left-from-line"
            size={12}
            className={`kino-toggle-chevron ${collapsed ? "is-flipped" : ""}`}
          />
        </button>
      </div>

      <nav className="kino-nav" aria-label={t.nav.sectionsAria}>
        <button
          type="button"
          className={`kino-nav-item ${activeSection === "home" ? "is-active" : ""}`}
          aria-current={activeSection === "home" ? "page" : undefined}
          title={collapsed ? t.nav.home : undefined}
          aria-label={t.nav.home}
          onClick={() => onSelectSection("home")}
        >
          <span className="kino-nav-icon-slot" aria-hidden="true">
            <UiIcon name="video-camera-alt" size={16} className="kino-nav-icon-home" />
          </span>
          <span className="kino-nav-label" aria-hidden={collapsed}>
            {t.nav.home}
          </span>
        </button>

        <button
          type="button"
          className={`kino-nav-item ${activeSection === "history" ? "is-active" : ""}`}
          aria-current={activeSection === "history" ? "page" : undefined}
          title={collapsed ? t.nav.history : undefined}
          aria-label={t.nav.history}
          onClick={() => onSelectSection("history")}
        >
          <span className="kino-nav-icon-slot" aria-hidden="true">
            <UiIcon name="time-past" size={16} className="kino-nav-icon-history" />
          </span>
          <span className="kino-nav-label" aria-hidden={collapsed}>
            {t.nav.history}
          </span>
        </button>

        <button
          type="button"
          className={`kino-nav-item ${activeSection === "settings" ? "is-active" : ""}`}
          aria-current={activeSection === "settings" ? "page" : undefined}
          title={collapsed ? t.nav.settings : undefined}
          aria-label={t.nav.settings}
          onClick={() => onSelectSection("settings")}
        >
          <span className="kino-nav-icon-slot" aria-hidden="true">
            <UiIcon name="tools" size={16} className="kino-nav-icon-settings" />
          </span>
          <span className="kino-nav-label" aria-hidden={collapsed}>
            {t.nav.settings}
          </span>
        </button>

        {hasUpdateAvailable && (
          <button
            type="button"
            className="kino-nav-item is-update-btn"
            title={t.nav.updateAvailableTooltip}
            aria-label={t.nav.updateAvailableTooltip}
            onClick={onOpenUpdates}
          >
            <span className="kino-nav-icon-slot" aria-hidden="true">
              <UiIcon name="refresh" size={16} className="kino-update-refresh-icon" />
            </span>
            <span className="kino-nav-label" aria-hidden={collapsed}>
              {t.nav.updateAvailable}
            </span>
            <span className="kino-nav-dot is-pulse" aria-hidden="true" />
          </button>
        )}
      </nav>

      <div className="kino-sidebar-footer">
        <button
          type="button"
          className="kino-github-btn"
          onClick={onOpenGithub}
          title={t.nav.openGithub}
          aria-label={t.nav.openGithub}
        >
          <svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
            <path
              fillRule="evenodd"
              clipRule="evenodd"
              d="M8 0.5C3.86 0.5 0.5 3.86 0.5 8c0 3.31 2.15 6.12 5.13 7.11.38.07.51-.16.51-.36 0-.18-.01-.77-.01-1.39-2.09.45-2.53-.89-2.53-.89-.34-.87-.83-1.1-.83-1.1-.68-.46.05-.45.05-.45.75.05 1.15.77 1.15.77.67 1.14 1.75.81 2.18.62.07-.48.26-.81.47-1-1.67-.19-3.42-.83-3.42-3.71 0-.82.29-1.49.77-2.01-.08-.19-.34-.95.07-1.98 0 0 .63-.2 2.06.77a7.17 7.17 0 0 1 3.76 0c1.43-.97 2.06-.77 2.06-.77.41 1.03.15 1.79.07 1.98.48.52.77 1.19.77 2.01 0 2.89-1.76 3.52-3.43 3.71.27.23.51.69.51 1.39 0 1-.01 1.81-.01 2.06 0 .2.14.43.52.36A7.503 7.503 0 0 0 15.5 8C15.5 3.86 12.14 0.5 8 0.5Z"
            />
          </svg>
        </button>
        <button
          type="button"
          className="kino-dev-version"
          tabIndex={collapsed ? -1 : 0}
          aria-hidden={collapsed}
          title={t.nav.openReleaseNotes}
          aria-label={t.nav.openReleaseNotes}
          onClick={onOpenReleaseNotes}
        >
          {t.nav.devVersion}
        </button>
      </div>
    </aside>
  );
});
