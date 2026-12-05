import { createRef } from "react";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Toolbar from "./Toolbar";
import { browserApi, type TabInfo } from "./api";
import type { Manifest } from "../extensions/api";

vi.mock("./api", () => ({
  browserApi: {
    navigate: vi.fn(),
    back: vi.fn(),
    forward: vi.fn(),
    reload: vi.fn(),
    stop: vi.fn(),
    setSiteBlocking: vi.fn(),
    suggest: vi.fn(),
  },
}));

const mocked = vi.mocked(browserApi);

const base: TabInfo = {
  id: 7,
  url: "https://example.com/page",
  title: "Example",
  loading: false,
  can_go_back: true,
  can_go_forward: false,
  audible: false,
  site: "example.com",
  blocked: 0,
  http_warning: null,
  media: [],
};

function renderToolbar(tab: TabInfo | null = base, sitesOff: string[] = [], bookmarked = false) {
  const addressRef = createRef<HTMLInputElement>();
  const onToggleBookmark = vi.fn();
  const view = render(
    <Toolbar
      tab={tab}
      addressRef={addressRef}
      sitesOff={sitesOff}
      bookmarked={bookmarked}
      onToggleBookmark={onToggleBookmark}
    />,
  );
  return { addressRef, onToggleBookmark, ...view };
}

beforeEach(() => {
  vi.clearAllMocks();
  mocked.navigate.mockResolvedValue();
  mocked.suggest.mockResolvedValue([]);
});

test("shows the tab's address and exposes the input through the ref", () => {
  const { addressRef } = renderToolbar();
  const address = screen.getByLabelText("Address or search");
  expect(address).toHaveValue("https://example.com/page");
  expect(addressRef.current).toBe(address);
});

test("typing and pressing Enter navigates the tab", async () => {
  renderToolbar();
  const address = screen.getByLabelText("Address or search");
  await userEvent.clear(address);
  await userEvent.type(address, "cats{Enter}");
  expect(mocked.navigate).toHaveBeenCalledWith(7, "cats");
});

test("Escape abandons the edit and shows the tab's address again", async () => {
  renderToolbar();
  const address = screen.getByLabelText("Address or search");
  await userEvent.clear(address);
  await userEvent.type(address, "half typed{Escape}");
  expect(address).toHaveValue("https://example.com/page");
  expect(mocked.navigate).not.toHaveBeenCalled();
});

test("the address follows the tab when it is not being edited", () => {
  const { rerender, addressRef } = renderToolbar();
  rerender(<Toolbar tab={{ ...base, url: "https://example.com/next" }} addressRef={addressRef} sitesOff={[]} bookmarked={false} onToggleBookmark={() => {}} />);
  expect(screen.getByLabelText("Address or search")).toHaveValue("https://example.com/next");
});

test("back and forward follow the tab's history", async () => {
  renderToolbar();
  expect(screen.getByRole("button", { name: "Forward" })).toBeDisabled();
  await userEvent.click(screen.getByRole("button", { name: "Back" }));
  expect(mocked.back).toHaveBeenCalledWith(7);
});

test("reload becomes stop while loading", async () => {
  const { rerender, addressRef } = renderToolbar();
  await userEvent.click(screen.getByRole("button", { name: "Reload" }));
  expect(mocked.reload).toHaveBeenCalledWith(7);
  rerender(<Toolbar tab={{ ...base, loading: true }} addressRef={addressRef} sitesOff={[]} bookmarked={false} onToggleBookmark={() => {}} />);
  await userEvent.click(screen.getByRole("button", { name: "Stop" }));
  expect(mocked.stop).toHaveBeenCalledWith(7);
});

test("a failed navigation shows why", async () => {
  mocked.navigate.mockRejectedValue("invalid_address");
  renderToolbar();
  const address = screen.getByLabelText("Address or search");
  await userEvent.clear(address);
  await userEvent.type(address, " {Enter}");
  expect(await screen.findByRole("alert")).toHaveTextContent("Enter an address or a search.");
});

test("with no tab everything is disabled", () => {
  renderToolbar(null);
  expect(screen.getByLabelText("Address or search")).toBeDisabled();
  expect(screen.getByRole("button", { name: "Back" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Reload" })).toBeDisabled();
});

test("the blocking switch shows the count and switches blocking off for the site", async () => {
  renderToolbar({ ...base, blocked: 12 });
  const button = screen.getByRole("button", { name: "Blocking is on for example.com, 12 blocked" });
  expect(button).toHaveAttribute("aria-pressed", "true");
  expect(button).toHaveTextContent("12");
  await userEvent.click(button);
  expect(mocked.setSiteBlocking).toHaveBeenCalledWith(7, false);
});

test("the blocking switch says when blocking is off and switches it back on", async () => {
  renderToolbar(base, ["example.com"]);
  const button = screen.getByRole("button", { name: "Blocking is off for example.com" });
  expect(button).toHaveAttribute("aria-pressed", "false");
  expect(button).toHaveTextContent("Off");
  await userEvent.click(button);
  expect(mocked.setSiteBlocking).toHaveBeenCalledWith(7, true);
});

test("the blocking switch is disabled where there is no site", () => {
  renderToolbar({ ...base, url: "", site: "" });
  expect(screen.getByRole("button", { name: "Blocking" })).toBeDisabled();
});

test("the bookmark button says what it will do and reports the click", async () => {
  const { onToggleBookmark } = renderToolbar();
  const button = screen.getByRole("button", { name: "Bookmark this page" });
  expect(button).toHaveAttribute("aria-pressed", "false");
  await userEvent.click(button);
  expect(onToggleBookmark).toHaveBeenCalledTimes(1);
});

test("a bookmarked page offers to remove the bookmark; a blank tab cannot be bookmarked", () => {
  const { unmount } = renderToolbar(base, [], true);
  expect(screen.getByRole("button", { name: "Remove bookmark" })).toHaveAttribute("aria-pressed", "true");
  unmount();
  renderToolbar({ ...base, url: "", site: "" });
  expect(screen.getByRole("button", { name: "Bookmark this page" })).toBeDisabled();
});

const found = [
  { url: "https://cats.example/", title: "Cats", bookmark: true },
  { url: "https://example.org/cats", title: "More cats", bookmark: false },
];

test("typing lists suggestions under the address bar", async () => {
  mocked.suggest.mockResolvedValue(found);
  renderToolbar();
  const address = screen.getByRole("combobox", { name: "Address or search" });
  expect(address).toHaveAttribute("aria-expanded", "false");
  await userEvent.click(address);
  await userEvent.keyboard("cat");
  expect(mocked.suggest).toHaveBeenLastCalledWith("cat");
  const options = await screen.findAllByRole("option");
  expect(options.map((option) => option.textContent)).toEqual([
    "Cats — https://cats.example/ (bookmark)",
    "More cats — https://example.org/cats",
  ]);
  expect(address).toHaveAttribute("aria-expanded", "true");
  expect(address).toHaveAttribute("aria-controls", screen.getByRole("listbox").id);
});

test("arrow keys choose a suggestion and Enter opens it", async () => {
  mocked.suggest.mockResolvedValue(found);
  renderToolbar();
  const address = screen.getByRole("combobox", { name: "Address or search" });
  await userEvent.click(address);
  await userEvent.keyboard("cat");
  await screen.findAllByRole("option");
  await userEvent.keyboard("{ArrowDown}{ArrowDown}");
  const options = screen.getAllByRole("option");
  expect(options[1]).toHaveAttribute("aria-selected", "true");
  expect(address).toHaveAttribute("aria-activedescendant", options[1].id);
  await userEvent.keyboard("{ArrowUp}{Enter}");
  expect(mocked.navigate).toHaveBeenCalledWith(7, "https://cats.example/");
  expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
});

test("Enter without a chosen suggestion loads what was typed; clicking one opens it", async () => {
  mocked.suggest.mockResolvedValue(found);
  renderToolbar();
  const address = screen.getByRole("combobox", { name: "Address or search" });
  await userEvent.click(address);
  await userEvent.keyboard("cat{Enter}");
  expect(mocked.navigate).toHaveBeenCalledWith(7, "cat");
  await userEvent.click(address);
  await userEvent.keyboard("s");
  await userEvent.click((await screen.findAllByRole("option"))[1]);
  expect(mocked.navigate).toHaveBeenLastCalledWith(7, "https://example.org/cats");
});

test("Escape and leaving the field close the list", async () => {
  mocked.suggest.mockResolvedValue(found);
  renderToolbar();
  const address = screen.getByRole("combobox", { name: "Address or search" });
  await userEvent.click(address);
  await userEvent.keyboard("cat");
  await screen.findAllByRole("option");
  await userEvent.keyboard("{Escape}");
  expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
  await userEvent.click(address);
  await userEvent.keyboard("c");
  await screen.findAllByRole("option");
  await userEvent.tab();
  expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
});

test("the save button says how many videos the page loaded", async () => {
  const onSave = vi.fn();
  render(
    <Toolbar
      tab={{ ...base, media: [{ url: "https://cdn.example/a.mp4", kind: "file" }] }}
      addressRef={{ current: null }}
      sitesOff={[]}
      bookmarked={false}
      onToggleBookmark={() => {}}
      onSave={onSave}
    />,
  );
  await userEvent.click(screen.getByRole("button", { name: "Save video, 1 found on this page" }));
  expect(onSave).toHaveBeenCalled();
});

test("the marks button shows only when asked for, with the page's count of videos that have a script", async () => {
  const onMarks = vi.fn();
  const toolbar = (marked: number, on = true) => (
    <Toolbar tab={base} addressRef={{ current: null }} sitesOff={[]} bookmarked={false} onToggleBookmark={() => {}} onMarks={on ? onMarks : undefined} marked={marked} />
  );
  const { rerender } = render(toolbar(0, false));
  expect(screen.queryByRole("button", { name: /^Videos with scripts/ })).not.toBeInTheDocument();
  rerender(toolbar(0));
  const button = screen.getByRole("button", { name: "Videos with scripts" });
  expect(button).not.toHaveClass("on");
  expect(button).toHaveAttribute("aria-expanded", "false");
  rerender(toolbar(4));
  const counted = screen.getByRole("button", { name: "Videos with scripts, 4 on this page" });
  expect(counted).toHaveClass("on");
  expect(counted).toHaveTextContent("4");
  await userEvent.click(counted);
  expect(onMarks).toHaveBeenCalled();
});

const syncExtension: Manifest = {
  manifest: 1,
  id: "sync",
  name: "Sync",
  version: "1",
  description: "",
  permissions: [],
  needs: [],
  provides: [],
  entries: { bar: { file: "bar.html", on: "desktop" } },
};

function renderWithExtension(state: { active?: boolean; dot?: boolean; title?: string; open?: boolean } = {}) {
  const onExtension = vi.fn();
  const button = { manifest: syncExtension, active: false, dot: false, title: "", open: false, ...state };
  render(
    <Toolbar tab={base} addressRef={createRef<HTMLInputElement>()} sitesOff={[]} bookmarked={false} onToggleBookmark={() => {}} extensions={[button]} onExtension={onExtension} />,
  );
  return { onExtension };
}

test("an extension with a bar has a button named after it, which asks for its bar", async () => {
  const { onExtension } = renderWithExtension();
  const button = screen.getByRole("button", { name: "Sync" });
  expect(button).toHaveAttribute("aria-expanded", "false");
  expect(button).not.toHaveClass("on");
  expect(button.querySelector(".dot")).toBeNull();
  await userEvent.click(button);
  expect(onExtension).toHaveBeenCalledWith("sync");
});

test("an extension's button is lit while the extension says it is active, or its bar is open", () => {
  renderWithExtension({ active: true, title: "A device follows this video" });
  const button = screen.getByRole("button", { name: "Sync" });
  expect(button).toHaveClass("on");
  expect(button).toHaveAttribute("title", "A device follows this video");
  expect(button).toHaveAttribute("aria-expanded", "false");
});

test("an extension's button shows a dot when there is something to see, and that its bar is open", () => {
  renderWithExtension({ dot: true, open: true });
  const button = screen.getByRole("button", { name: "Sync" });
  expect(button).toHaveClass("on");
  expect(button).toHaveAttribute("aria-expanded", "true");
  expect(button.querySelector(".dot")).not.toBeNull();
});

test("without extensions the toolbar has no buttons of theirs", () => {
  renderToolbar();
  expect(screen.queryByRole("button", { name: "Sync" })).toBeNull();
});
