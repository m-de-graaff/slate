import { useState, type ReactNode } from "react";
import type { ProfileInfo } from "../api";
import BlockingSettings from "../browser/BlockingSettings";
import NetworkSettings from "../browser/NetworkSettings";
import PrivacySettings from "../browser/PrivacySettings";
import SearchSettings from "../browser/SearchSettings";
import type { ToolsStatus } from "../capture/api";
import ToolsSettings from "../capture/ToolsSettings";
import Icon, { type IconName } from "../Icon";
import type { Installed } from "../extensions/api";
import ExtensionsSettings from "../extensions/ExtensionsSettings";
import MarksSettings from "../scripts/MarksSettings";
import PhoneSettings from "../sync/PhoneSettings";
import UpdateSettings from "../updates/UpdateSettings";
import { ChangePasscode, CreateProfile, DeleteProfile, RenameProfile, SettingsForm } from "./Home";

export type SettingsPage = "profile" | "security" | "browsing" | "videos" | "scripts" | "devices" | "extensions" | "about";

type Props = {
  profile: ProfileInfo;
  onProfileChange: (info: ProfileInfo) => void;
  onLocked: () => void;
  tools: ToolsStatus | null;
  initial?: SettingsPage;
  onExtensionsChange?: (extensions: Installed[]) => void;
  /** An extension whose settings to show on the Extensions page. */
  showExtension?: { id: string; n: number } | null;
};

const PAGES: { id: SettingsPage; label: string; icon: IconName; description: string }[] = [
  { id: "profile", label: "Profile", icon: "user", description: "This profile's name and passcode, and the profiles next to it." },
  { id: "security", label: "Security", icon: "lock", description: "When the app locks itself, and the key that hides everything at once." },
  { id: "browsing", label: "Browsing", icon: "globe", description: "Search, what is remembered, what is blocked, and how site names are looked up." },
  { id: "videos", label: "Videos", icon: "film", description: "The tools that save what a page plays." },
  { id: "scripts", label: "Scripts", icon: "pulse", description: "Marks on the videos of web pages that have a script, from your own folder and from looking online." },
  { id: "devices", label: "Phones", icon: "phone", description: "Phones that can open this profile's videos." },
  { id: "extensions", label: "Extensions", icon: "puzzle", description: "What has been added to Slate in this profile, and what each addition may do." },
  { id: "about", label: "About", icon: "info", description: "This version of Slate, and updates." },
];

export default function Settings({ profile, onProfileChange, onLocked, tools, initial = "profile", onExtensionsChange, showExtension = null }: Props) {
  const [page, setPage] = useState<SettingsPage>(initial);
  const current = PAGES.find((p) => p.id === page) ?? PAGES[0];

  let content: ReactNode;
  switch (page) {
    case "profile":
      content = profile.ephemeral ? (
        <>
          <p className="callout">Ephemeral session. Nothing from it is kept after you lock or close the app.</p>
          <CreateProfile />
        </>
      ) : (
        <>
          <RenameProfile profile={profile} onProfileChange={onProfileChange} />
          <ChangePasscode />
          <CreateProfile />
          <DeleteProfile onLocked={onLocked} />
        </>
      );
      break;
    case "security":
      content = <SettingsForm />;
      break;
    case "browsing":
      content = (
        <>
          <SearchSettings />
          <PrivacySettings ephemeral={profile.ephemeral} />
          <BlockingSettings />
          <NetworkSettings />
        </>
      );
      break;
    case "videos":
      content = <ToolsSettings tools={tools} />;
      break;
    case "scripts":
      content = <MarksSettings />;
      break;
    case "devices":
      content = <PhoneSettings ephemeral={profile.ephemeral} />;
      break;
    case "extensions":
      content = <ExtensionsSettings ephemeral={profile.ephemeral} onChange={onExtensionsChange} show={showExtension} />;
      break;
    case "about":
      content = <UpdateSettings />;
      break;
  }

  return (
    <div className="settings-layout">
      <nav className="settings-nav" aria-label="Settings">
        {PAGES.map((item) => (
          <button
            key={item.id}
            type="button"
            className={item.id === page ? "settings-nav-item current" : "settings-nav-item"}
            aria-current={item.id === page ? "page" : undefined}
            onClick={() => setPage(item.id)}
          >
            <Icon name={item.icon} size={15} />
            {item.label}
          </button>
        ))}
      </nav>
      <div className="settings-view">
        <main>
          <header className="settings-header">
            <h1>{page === "profile" ? profile.name : current.label}</h1>
            <p>{current.description}</p>
          </header>
          {content}
        </main>
      </div>
    </div>
  );
}
