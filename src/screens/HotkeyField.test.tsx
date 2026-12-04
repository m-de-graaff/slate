import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { beforeEach, expect, test, vi } from "vitest";
import HotkeyField from "./HotkeyField";
import { api } from "../api";

vi.mock("../api", async () => {
  const actual = await vi.importActual<typeof import("../api")>("../api");
  return { ...actual, api: { setHotkeyPaused: vi.fn().mockResolvedValue(undefined) } };
});

const mocked = vi.mocked(api);

function Harness({ initial = "Ctrl+Shift+F12" }: { initial?: string }) {
  const [value, setValue] = useState(initial);
  return (
    <>
      <HotkeyField id="panic" value={value} onChange={setValue} />
      <output>{value}</output>
    </>
  );
}

beforeEach(() => vi.clearAllMocks());

test("shows the current key and records a new combination when clicked", async () => {
  const user = userEvent.setup();
  render(<Harness />);
  const field = screen.getByRole("button", { name: /Panic key: Ctrl \+ Shift \+ F12/ });
  await user.click(field);
  expect(screen.getByText("Press a key or mouse button")).toBeInTheDocument();
  expect(mocked.setHotkeyPaused).toHaveBeenCalledWith(true);
  fireEvent.keyDown(window, { code: "ControlLeft", key: "Control", ctrlKey: true });
  fireEvent.keyDown(window, { code: "ShiftLeft", key: "Shift", ctrlKey: true, shiftKey: true });
  fireEvent.keyDown(window, { code: "Digit3", key: "#", ctrlKey: true, shiftKey: true });
  expect(screen.getByRole("status")).toHaveTextContent("Ctrl+Shift+3");
  expect(mocked.setHotkeyPaused).toHaveBeenLastCalledWith(false);
});

test("a side mouse button can be the panic key, with or without modifiers", async () => {
  const user = userEvent.setup();
  render(<Harness />);
  await user.click(screen.getByRole("button", { name: /Panic key/ }));
  fireEvent.mouseDown(window, { button: 3 });
  expect(screen.getByRole("status")).toHaveTextContent(/^Mouse4$/);
  expect(screen.getByText("Mouse 4 (back)")).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: /Panic key/ }));
  fireEvent.mouseDown(window, { button: 4, altKey: true });
  expect(screen.getByRole("status")).toHaveTextContent("Alt+Mouse5");
});

test("a plain letter needs a modifier, and Escape cancels", async () => {
  const user = userEvent.setup();
  render(<Harness />);
  await user.click(screen.getByRole("button", { name: /Panic key/ }));
  fireEvent.keyDown(window, { code: "KeyK", key: "k" });
  expect(screen.getByText(/K on its own would stop it being typed/)).toBeInTheDocument();
  fireEvent.keyDown(window, { code: "F9", key: "F9" });
  expect(screen.getByRole("status")).toHaveTextContent(/^F9$/);
  await user.click(screen.getByRole("button", { name: /Panic key/ }));
  fireEvent.keyDown(window, { code: "Escape", key: "Escape" });
  expect(screen.getByRole("status")).toHaveTextContent(/^F9$/);
  expect(screen.queryByText("Press a key or mouse button")).not.toBeInTheDocument();
});
