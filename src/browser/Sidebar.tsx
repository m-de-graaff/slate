import { useState } from "react";
import Icon from "../Icon";
import { browserApi, type TabInfo } from "./api";
import type { Manifest } from "../extensions/api";
import { ExtensionIcon } from "../extensions/ExtensionsSettings";

type Props = {
  tabs: TabInfo[];
  active: number | null;
  collapsed: boolean;
  held: string[];
  /** Shown at the foot of the sidebar. */
  profileName?: string;
  ephemeral?: boolean;
  onToggleCollapsed: () => void;
  onSettings: () => void;
  onLock: () => void;
  /** Downloads waiting or running. */
  downloading?: number;
  onDownloads?: () => void;
  onLibrary?: () => void;
  onHistory?: () => void;
  /** The app section shown instead of the page, marked as current. */
  section?: Section | null;
  /** A tab was chosen or opened: the page should be in front again. */
  onBrowse?: () => void;
  /** Installed extensions that have a view of their own to open. */
  extensions?: Manifest[];
  onExtension?: (id: string) => void;
  /** Opens where extensions are installed and managed. */
  onExtensions?: () => void;
};

export type Section = "library" | "history" | "downloads" | "settings" | "extensions" | `ext:${string}`;

function actionClass(section: Section, current: Section | null | undefined): string {
  return section === current ? "sidebar-action current" : "sidebar-action";
}

function tabLabel(tab: TabInfo): string {
  const title = tab.title || tab.url || "New tab";
  return tab.audible ? `${title}, playing audio` : title;
}

export default function Sidebar({
  tabs,
  active,
  collapsed,
  held,
  profileName,
  ephemeral = false,
  onToggleCollapsed,
  onSettings,
  onLock,
  downloading = 0,
  onDownloads,
  onLibrary,
  onHistory,
  section = null,
  onBrowse,
  extensions = [],
  onExtension,
  onExtensions,
}: Props) {
  const [showHeld, setShowHeld] = useState(false);
  const heldLabel = held.length === 1 ? "1 popup held" : `${held.length} popups held`;
  return (
    <aside className="sidebar">
      <div className="sidebar-head">
        {!collapsed && (
          <span className="brand" aria-hidden="true">
            <span className="brand-mark" />
            Slate
          </span>
        )}
        <button
          type="button"
          className="icon-button"
          aria-label={collapsed ? "Expand sidebar" : "Collapse sidebar"}
          title={collapsed ? "Expand sidebar" : "Collapse sidebar"}
          onClick={onToggleCollapsed}
        >
          <Icon name={collapsed ? "chevronsRight" : "chevronsLeft"} />
        </button>
      </div>
      <button
        type="button"
        className="sidebar-action new-tab"
        aria-label="New tab"
        onClick={() => {
          onBrowse?.();
          void browserApi.open();
        }}
      >
        <Icon name="plus" />
        {!collapsed && (
          <span aria-hidden="true" className="sidebar-action-text">
            New tab
          </span>
        )}
        {!collapsed && (
          <kbd aria-hidden="true">Ctrl T</kbd>
        )}
      </button>
      {!collapsed && tabs.length > 0 && (
        <div className="sidebar-label" aria-hidden="true">
          Tabs
        </div>
      )}
      <nav aria-label="Tabs" className="tab-list">
        {tabs.map((tab) => (
          <div key={tab.id} className={tab.id === active ? "tab active" : "tab"}>
            <button
              type="button"
              className="tab-title"
              aria-label={tabLabel(tab)}
              aria-current={tab.id === active ? "page" : undefined}
              title={tab.title}
              onClick={() => {
                onBrowse?.();
                void browserApi.activate(tab.id);
              }}
            >
              <span aria-hidden="true" className={tab.loading ? "tab-icon loading" : "tab-icon"}>
                {tab.audible ? <Icon name="volume" size={13} /> : (tab.title || tab.site || "•").slice(0, 1).toUpperCase()}
              </span>
              {!collapsed && (
                <span aria-hidden="true" className="tab-text">
                  {tab.title || tab.url || "New tab"}
                </span>
              )}
            </button>
            {!collapsed && (
              <button
                type="button"
                className="tab-close"
                aria-label={`Close ${tab.title || "tab"}`}
                onClick={() => void browserApi.close(tab.id)}
              >
                <Icon name="close" size={13} />
              </button>
            )}
          </div>
        ))}
      </nav>
      {held.length > 0 && (
        <button
          type="button"
          className="sidebar-action held"
          aria-label={heldLabel}
          aria-expanded={showHeld && !collapsed}
          onClick={() => {
            if (collapsed) {
              onToggleCollapsed();
              setShowHeld(true);
            } else {
              setShowHeld((value) => !value);
            }
          }}
        >
          <Icon name="popup" />
          {!collapsed && (
            <span aria-hidden="true" className="sidebar-action-text">
              {heldLabel}
            </span>
          )}
          {collapsed && (
            <span aria-hidden="true" className="badge">
              {held.length}
            </span>
          )}
        </button>
      )}
      {held.length > 0 && showHeld && !collapsed && (
        <ul className="held-list" aria-label="Held popups">
          {held.map((url) => (
            <li key={url}>
              <button
                type="button"
                className="held-open"
                aria-label={`Open ${url}`}
                title={url}
                onClick={() => {
                  onBrowse?.();
                  void browserApi.openHeld(url);
                }}
              >
                <span aria-hidden="true">{url}</span>
              </button>
            </li>
          ))}
          <li>
            <button type="button" className="held-clear" aria-label="Clear held popups" onClick={() => void browserApi.clearHeld()}>
              <span aria-hidden="true">Clear all</span>
            </button>
          </li>
        </ul>
      )}
      <div className="sidebar-spacer" />
      {!collapsed && profileName && (
        <div className="profile-chip" aria-hidden="true" title={ephemeral ? "The open profile. Ephemeral: nothing is kept" : "The open profile"}>
          <span className={ephemeral ? "profile-dot ephemeral" : "profile-dot"} />
          <span className="profile-name">{profileName}</span>
          {ephemeral && <span className="profile-tag">Ephemeral</span>}
        </div>
      )}
      {onLibrary && (
        <button
          type="button"
          className={actionClass("library", section)}
          aria-label="Library"
          aria-current={section === "library" ? "page" : undefined}
          onClick={onLibrary}
        >
          <Icon name="film" />
          {!collapsed && (
            <span aria-hidden="true" className="sidebar-action-text">
              Library
            </span>
          )}
        </button>
      )}
      {onHistory && (
        <button
          type="button"
          className={actionClass("history", section)}
          aria-label="History"
          aria-current={section === "history" ? "page" : undefined}
          onClick={onHistory}
        >
          <Icon name="clock" />
          {!collapsed && (
            <span aria-hidden="true" className="sidebar-action-text">
              History
            </span>
          )}
        </button>
      )}
      {onDownloads && (
        <button
          type="button"
          className={actionClass("downloads", section)}
          aria-current={section === "downloads" ? "page" : undefined}
          aria-label={downloading > 0 ? `Downloads, ${downloading} in progress` : "Downloads"}
          onClick={onDownloads}
        >
          <Icon name="download" />
          {!collapsed && (
            <span aria-hidden="true" className="sidebar-action-text">
              Downloads
            </span>
          )}
          {downloading > 0 && (
            <span aria-hidden="true" className="badge count">
              {downloading}
            </span>
          )}
        </button>
      )}
      {onExtensions && (
        <nav aria-label="Extensions" className="sidebar-extensions">
          {extensions.map((extension) => (
            <button
              key={extension.id}
              type="button"
              className={actionClass(`ext:${extension.id}`, section)}
              aria-label={extension.name}
              aria-current={section === `ext:${extension.id}` ? "page" : undefined}
              title={extension.name}
              onClick={() => onExtension?.(extension.id)}
            >
              <ExtensionIcon extension={extension} />
              {!collapsed && (
                <span aria-hidden="true" className="sidebar-action-text">
                  {extension.name}
                </span>
              )}
            </button>
          ))}
          <button
            type="button"
            className={actionClass("extensions", section)}
            aria-label="Extensions"
            aria-current={section === "extensions" ? "page" : undefined}
            onClick={onExtensions}
          >
            <Icon name="puzzle" />
            {!collapsed && (
              <span aria-hidden="true" className="sidebar-action-text">
                Extensions
              </span>
            )}
          </button>
        </nav>
      )}
      <button
        type="button"
        className={actionClass("settings", section)}
        aria-label="Settings"
        aria-current={section === "settings" ? "page" : undefined}
        onClick={onSettings}
      >
        <Icon name="settings" />
        {!collapsed && (
          <span aria-hidden="true" className="sidebar-action-text">
            Settings
          </span>
        )}
      </button>
      <button type="button" className="sidebar-action" aria-label="Lock" onClick={onLock}>
        <Icon name="lock" />
        {!collapsed && (
          <span aria-hidden="true" className="sidebar-action-text">
            Lock
          </span>
        )}
      </button>
    </aside>
  );
}
