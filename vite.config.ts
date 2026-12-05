import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

// `vite build --mode mobile` builds the phone app (mobile.html) into dist-mobile, for the
// Android build. Everything else is the desktop's.
export default defineConfig(({ mode }) => ({
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**"] } },
  build: mode === "mobile" ? { outDir: "dist-mobile", rolldownOptions: { input: "mobile.html" } } : undefined,
  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: "./src/test-setup.ts",
    // Extensions are their own repository, with their own tests.
    exclude: ["extensions/**", "node_modules/**", "dist/**", "dist-mobile/**", "src-tauri/**"],
  },
}));
