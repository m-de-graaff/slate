import { render, screen } from "@testing-library/react";
import App from "./App";

test("renders the neutral app name", () => {
  render(<App />);
  expect(screen.getByRole("heading", { name: "Slate" })).toBeInTheDocument();
});
