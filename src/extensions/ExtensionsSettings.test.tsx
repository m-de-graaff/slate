import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import type { Installed, Manifest, Offered } from "./api";
import ExtensionsSettings from "./ExtensionsSettings";

const api = vi.hoisted(() => ({
  list: vi.fn(),
  inspect: vi.fn(),
  install: vi.fn(),
  remove: vi.fn(),
  setEnabled: vi.fn(),
  call: vi.fn(),
}));

vi.mock("./api", async () => {
  const actual = await vi.importActual<typeof import("./api")>("./api");
  return { ...actual, extensionsApi: api };
});

function manifest(extra: Partial<Manifest> = {}): Manifest {
  return {
    manifest: 1,
    id: "script-finder",
    name: "Script Finder",
    version: "0.1.0",
    description: "Finds scripts.",
    permissions: ["net:faptap.net", "storage"],
    needs: [],
    provides: ["scripts"],
    entries: { settings: { file: "settings.html", on: "desktop" } },
    ...extra,
  };
}

function installed(extra: Partial<Installed> = {}): Installed {
  return { manifest: manifest(), enabled: true, source: "file", sha256: "ab".repeat(32), installed_at: 1, ...extra };
}

function offered(extra: Partial<Offered["change"]> = {}): Offered {
  return {
    manifest: manifest(),
    sha256: "ab".repeat(32),
    change: {
      from: null,
      permissions: [
        { permission: "net:faptap.net", says: "Connect to faptap.net", added: false },
        { permission: "storage", says: "Keep its own data in this profile", added: false },
      ],
      missing: [],
      ...extra,
    },
  };
}

const file = () => new File([new Uint8Array([80, 75, 3, 4])], "script-finder.slate");

beforeEach(() => {
  for (const mock of Object.values(api)) mock.mockReset();
  api.list.mockResolvedValue([]);
});

test("nothing is installed until the user has seen what the extension asks for and agreed", async () => {
  const user = userEvent.setup();
  const onChange = vi.fn();
  api.inspect.mockResolvedValue([offered()]);
  api.install.mockResolvedValue([installed()]);
  render(<ExtensionsSettings ephemeral={false} onChange={onChange} />);
  expect(await screen.findByText("No extensions are installed.")).toBeInTheDocument();

  await user.upload(screen.getByLabelText("Extension file"), file());
  const offer = await screen.findByRole("group", { name: "Install extensions" });
  expect(within(offer).getByRole("heading", { name: "Install Script Finder 0.1.0?" })).toBeInTheDocument();
  expect(within(offer).getByText("Connect to faptap.net")).toBeInTheDocument();
  expect(within(offer).getByText("Keep its own data in this profile")).toBeInTheDocument();
  expect(api.install).not.toHaveBeenCalled();

  await user.click(within(offer).getByRole("button", { name: "Install" }));
  expect(api.install).toHaveBeenCalledTimes(1);
  expect(await screen.findByText("Script Finder")).toBeInTheDocument();
  expect(screen.queryByRole("group", { name: "Install extensions" })).not.toBeInTheDocument();
  expect(onChange).toHaveBeenCalledWith([installed()]);
});

test("cancelling installs nothing", async () => {
  const user = userEvent.setup();
  api.inspect.mockResolvedValue([offered()]);
  render(<ExtensionsSettings ephemeral={false} />);
  await user.upload(screen.getByLabelText("Extension file"), file());
  await user.click(await screen.findByRole("button", { name: "Cancel" }));
  expect(api.install).not.toHaveBeenCalled();
  expect(screen.queryByRole("group", { name: "Install extensions" })).not.toBeInTheDocument();
});

test("an update points out the permissions it adds", async () => {
  const user = userEvent.setup();
  api.list.mockResolvedValue([installed()]);
  api.inspect.mockResolvedValue([
    offered({ from: "0.1.0", permissions: [{ permission: "net:example.com", says: "Connect to example.com", added: true }] }),
  ]);
  render(<ExtensionsSettings ephemeral={false} />);
  await user.upload(screen.getByLabelText("Extension file"), file());
  expect(await screen.findByRole("heading", { name: "Update Script Finder 0.1.0?" })).toBeInTheDocument();
  expect(screen.getByText("(new in this version)")).toBeInTheDocument();
});

test("an extension that needs another cannot be installed without it", async () => {
  const user = userEvent.setup();
  api.inspect.mockResolvedValue([offered({ missing: ["sync"] })]);
  render(<ExtensionsSettings ephemeral={false} />);
  await user.upload(screen.getByLabelText("Extension file"), file());
  expect(await screen.findByText("Needs sync installed first.")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Install" })).toBeDisabled();
});

test("a file that is not an extension says so", async () => {
  const user = userEvent.setup();
  api.inspect.mockRejectedValue("bad_extension");
  render(<ExtensionsSettings ephemeral={false} />);
  await user.upload(screen.getByLabelText("Extension file"), file());
  expect(await screen.findByRole("alert")).toHaveTextContent("That file is not a Slate extension.");
});

test("removing asks first, because it deletes what the extension stored", async () => {
  const user = userEvent.setup();
  api.list.mockResolvedValue([installed()]);
  api.remove.mockResolvedValue([]);
  render(<ExtensionsSettings ephemeral={false} />);
  await user.click(await screen.findByRole("button", { name: "Remove" }));
  expect(api.remove).not.toHaveBeenCalled();
  expect(screen.getByText("Remove it and everything it stored?")).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Remove Script Finder" }));
  expect(api.remove).toHaveBeenCalledWith("script-finder");
  expect(await screen.findByText("No extensions are installed.")).toBeInTheDocument();
});

test("an extension can be switched off without removing it", async () => {
  const user = userEvent.setup();
  api.list.mockResolvedValue([installed()]);
  api.setEnabled.mockResolvedValue([installed({ enabled: false })]);
  render(<ExtensionsSettings ephemeral={false} />);
  await user.click(await screen.findByRole("checkbox", { name: "Script Finder on" }));
  expect(api.setEnabled).toHaveBeenCalledWith("script-finder", false);
  expect(await screen.findByRole("checkbox", { name: "Script Finder on" })).not.toBeChecked();
  // Switched off, its settings page is not offered: nothing of it runs.
  expect(screen.queryByRole("button", { name: "Settings" })).not.toBeInTheDocument();
});

test("its settings open in a frame that may run scripts and nothing else", async () => {
  const user = userEvent.setup();
  api.list.mockResolvedValue([installed()]);
  render(<ExtensionsSettings ephemeral={false} />);
  await user.click(await screen.findByRole("button", { name: "Settings" }));
  const frame = screen.getByTitle("Script Finder");
  expect(frame).toHaveAttribute("sandbox", "allow-scripts");
  expect(frame).toHaveAttribute("src", "http://ext.localhost/script-finder/settings.html");
});

test("asked to show an extension, its settings are open and in sight, each time it is asked", async () => {
  const scrolled = vi.fn();
  Element.prototype.scrollIntoView = scrolled;
  const other = installed({ manifest: manifest({ id: "notes", name: "Notes" }), sha256: "cd".repeat(32) });
  api.list.mockResolvedValue([other, installed()]);
  const { rerender } = render(<ExtensionsSettings ephemeral={false} show={{ id: "script-finder", n: 1 }} />);
  const frame = await screen.findByTitle("Script Finder");
  expect(frame).toHaveAttribute("src", "http://ext.localhost/script-finder/settings.html");
  expect(screen.queryByTitle("Notes")).toBeNull();
  expect(scrolled).toHaveBeenCalledTimes(1);
  expect(scrolled.mock.contexts[0]).toBe(frame.closest("li"));

  // Closed by the user, then asked for again.
  await userEvent.click(within(frame.closest("li")!).getByRole("button", { name: "Settings" }));
  expect(screen.queryByTitle("Script Finder")).toBeNull();
  rerender(<ExtensionsSettings ephemeral={false} show={{ id: "script-finder", n: 2 }} />);
  expect(screen.getByTitle("Script Finder")).toBeInTheDocument();
  expect(scrolled).toHaveBeenCalledTimes(2);
});
