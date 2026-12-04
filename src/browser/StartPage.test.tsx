import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, test, vi } from "vitest";
import StartPage from "./StartPage";

const bookmarks = [
  { url: "https://www.example.com/a", title: "Example A" },
  { url: "https://other.example/", title: "Other" },
];

test("without bookmarks there is a search field and a hint about bookmarking", () => {
  render(<StartPage bookmarks={[]} onOpen={() => {}} onRemove={() => {}} />);
  expect(screen.getByRole("textbox", { name: "Search or enter an address" })).toBeInTheDocument();
  expect(screen.getByText("Pages you bookmark with the star appear here.")).toBeInTheDocument();
  expect(screen.queryByRole("list", { name: "Bookmarks" })).not.toBeInTheDocument();
});

test("bookmarks are listed with their title and host, and open on click", async () => {
  const onOpen = vi.fn();
  render(<StartPage bookmarks={bookmarks} onOpen={onOpen} onRemove={() => {}} />);
  expect(screen.getByRole("list", { name: "Bookmarks" })).toBeInTheDocument();
  const first = screen.getByRole("button", { name: "Example A, www.example.com" });
  await userEvent.click(first);
  expect(onOpen).toHaveBeenCalledWith("https://www.example.com/a");
});

test("each bookmark can be removed", async () => {
  const onRemove = vi.fn();
  render(<StartPage bookmarks={bookmarks} onOpen={() => {}} onRemove={onRemove} />);
  await userEvent.click(screen.getByRole("button", { name: "Remove bookmark Other" }));
  expect(onRemove).toHaveBeenCalledWith("https://other.example/");
});

test("the search field opens what is typed in this tab, and ignores blank input", async () => {
  const onOpen = vi.fn();
  const user = userEvent.setup();
  render(<StartPage bookmarks={[]} onOpen={onOpen} onRemove={() => {}} />);
  const field = screen.getByRole("textbox", { name: "Search or enter an address" });
  await user.type(field, "   {Enter}");
  expect(onOpen).not.toHaveBeenCalled();
  await user.clear(field);
  await user.type(field, " rust lifetimes {Enter}");
  expect(onOpen).toHaveBeenCalledWith("rust lifetimes");
});
