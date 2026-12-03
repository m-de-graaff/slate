import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, test, vi } from "vitest";
import SearchSettings from "./SearchSettings";
import { api, type Settings } from "../api";

vi.mock("../api", async () => {
  const actual = await vi.importActual<typeof import("../api")>("../api");
  return { ...actual, api: { getSettings: vi.fn(), setSearchEngine: vi.fn() } };
});

const settings: Settings = {
  panic_hotkey: "Ctrl+Shift+F12",
  idle_lock_secs: 300,
  lock_on_minimize: true,
  lock_on_os_lock: true,
  dns: "cloudflare",
  search: "duckduckgo",
};

test("shows the chosen engine and saves a new choice", async () => {
  vi.mocked(api.getSettings).mockResolvedValue(settings);
  vi.mocked(api.setSearchEngine).mockResolvedValue({ ...settings, search: "brave" });
  const user = userEvent.setup();
  render(<SearchSettings />);
  const select = await screen.findByRole("combobox", { name: "Search from the address bar with" });
  expect(select).toHaveValue("duckduckgo");
  await user.selectOptions(select, "brave");
  expect(api.setSearchEngine).toHaveBeenCalledWith("brave");
  expect(select).toHaveValue("brave");
});
