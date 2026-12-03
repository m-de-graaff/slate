import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, test, vi } from "vitest";
import StartPage from "./StartPage";

const bookmarks = [
  { url: "https://www.example.com/a", title: "Example A" },
  { url: "https://other.example/", title: "Other" },
];

test("without bookmarks there is only the hint", () => {
  render(<StartPage bookmarks={[]} onOpen={() => {}} onRemove={() => {}} />);
  expect(screen.getByText("Type an address or a search above.")).toBeInTheDocument();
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
