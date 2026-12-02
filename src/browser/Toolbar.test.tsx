import { createRef } from "react";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Toolbar from "./Toolbar";
import { browserApi, type TabInfo } from "./api";

vi.mock("./api", () => ({
  browserApi: {
    navigate: vi.fn(),
    back: vi.fn(),
    forward: vi.fn(),
    reload: vi.fn(),
    stop: vi.fn(),
    setSiteBlocking: vi.fn(),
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
};

function renderToolbar(tab: TabInfo | null = base, sitesOff: string[] = []) {
  const addressRef = createRef<HTMLInputElement>();
  const view = render(<Toolbar tab={tab} addressRef={addressRef} sitesOff={sitesOff} />);
  return { addressRef, ...view };
}

beforeEach(() => {
  vi.clearAllMocks();
  mocked.navigate.mockResolvedValue();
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
  rerender(<Toolbar tab={{ ...base, url: "https://example.com/next" }} addressRef={addressRef} sitesOff={[]} />);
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
  rerender(<Toolbar tab={{ ...base, loading: true }} addressRef={addressRef} sitesOff={[]} />);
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
