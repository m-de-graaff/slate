import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import ToolsSettings from "./ToolsSettings";

test("says which tools were found and where they are looked for", () => {
  render(<ToolsSettings tools={{ ffmpeg: true, ytdlp: false, folder: "D:/Slate/tools" }} />);
  expect(screen.getByRole("heading", { name: "Saving videos" })).toBeInTheDocument();
  expect(screen.getByText("ffmpeg: found")).toBeInTheDocument();
  expect(screen.getByText("yt-dlp: not found (optional)")).toBeInTheDocument();
  expect(screen.getByText("D:/Slate/tools")).toBeInTheDocument();
});
