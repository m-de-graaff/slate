import { useState } from "react";
import { browserApi, type TabInfo } from "./api";

type Props = {
  tabs: TabInfo[];
  active: number | null;
  collapsed: boolean;
  held: string[];
  onToggleCollapsed: () => void;
  onSettings: () => void;
  onLock: () => void;
};

function tabLabel(tab: TabInfo): string {
  const title = tab.title || tab.url || "New tab";
  return tab.audible ? `${title}, playing audio` : title;
}

export default function Sidebar({
  tabs,
  active,
  collapsed,
  held,
  onToggleCollapsed,
  onSettings,
  onLock,
}: Props) {
  const [showHeld, setShowHeld] = useState(false);
  const heldLabel = held.length === 1 ? "1 popup held" : `${held.length} popups held`;
  return (
    <aside className="sidebar">
      <button
        type="button"
        className="sidebar-action"
        aria-label={collapsed ? "Expand sidebar" : "Collapse sidebar"}
        onClick={onToggleCollapsed}
      >
        <span aria-hidden="true">{collapsed ? "»" : "«"}</span>
      </button>
      <nav aria-label="Tabs" className="tab-list">
        {tabs.map((tab) => (
          <div key={tab.id} className={tab.id === active ? "tab active" : "tab"}>
            <button
              type="button"
              className="tab-title"
              aria-label={tabLabel(tab)}
              aria-current={tab.id === active ? "page" : undefined}
              title={tab.title}
              onClick={() => void browserApi.activate(tab.id)}
            >
              <span aria-hidden="true">
                {tab.audible ? "♪ " : ""}
                {collapsed ? (tab.title || "•").slice(0, 1).toUpperCase() : tab.title || tab.url}
              </span>
            </button>
            {!collapsed && (
              <button
                type="button"
                className="tab-close"
                aria-label={`Close ${tab.title || "tab"}`}
                onClick={() => void browserApi.close(tab.id)}
              >
                <span aria-hidden="true">×</span>
              </button>
            )}
          </div>
        ))}
      </nav>
      <button
        type="button"
        className="sidebar-action"
        aria-label="New tab"
        onClick={() => void browserApi.open()}
      >
        <span aria-hidden="true">{collapsed ? "+" : "+ New tab"}</span>
      </button>
      {held.length > 0 && (
        <button
          type="button"
          className="sidebar-action"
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
          <span aria-hidden="true">{collapsed ? held.length : heldLabel}</span>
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
                onClick={() => void browserApi.openHeld(url)}
              >
                <span aria-hidden="true">{url}</span>
              </button>
            </li>
          ))}
          <li>
            <button type="button" aria-label="Clear held popups" onClick={() => void browserApi.clearHeld()}>
              <span aria-hidden="true">Clear</span>
            </button>
          </li>
        </ul>
      )}
      <div className="sidebar-spacer" />
      <button type="button" className="sidebar-action" aria-label="Settings" onClick={onSettings}>
        <span aria-hidden="true">{collapsed ? "⚙" : "Settings"}</span>
      </button>
      <button type="button" className="sidebar-action" aria-label="Lock" onClick={onLock}>
        <span aria-hidden="true">{collapsed ? "🔒" : "Lock"}</span>
      </button>
    </aside>
  );
}
