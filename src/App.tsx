import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, type ProfileInfo } from "./api";
import Launch from "./screens/Launch";
import Browser from "./screens/Browser";

export default function App() {
  const [ready, setReady] = useState(false);
  const [profile, setProfile] = useState<ProfileInfo | null>(null);

  useEffect(() => {
    let cancelled = false;
    api
      .sessionStatus()
      .then((info) => {
        if (!cancelled) setProfile(info);
      })
      .catch(() => {
        if (!cancelled) setProfile(null);
      })
      .finally(() => {
        if (!cancelled) setReady(true);
      });
    const unlisten = listen("session-locked", () => setProfile(null));
    return () => {
      cancelled = true;
      void unlisten.then((stop) => stop());
    };
  }, []);

  if (!ready) return null;
  if (!profile) return <Launch onUnlocked={setProfile} />;
  return (
    <Browser
      key={profile.id}
      profile={profile}
      onProfileChange={setProfile}
      onLocked={() => setProfile(null)}
    />
  );
}
