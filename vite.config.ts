/// <reference types="vitest/config" />
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

/** For the Playwright tests only: puts a pretend backend in front of the app. */
const mockBackend: Plugin = {
  name: "mock-backend",
  transformIndexHtml: () => [{ tag: "script", attrs: { type: "module", src: "/tests/ui/mock.ts" }, injectTo: "head-prepend" }],
};

export default defineConfig(({ mode }) => ({
  plugins: [react(), tailwindcss(), mode === "ui-test" && mockBackend],
  clearScreen: false,
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**", "**/vendor/**"] } },
  build: { rollupOptions: { input: ["index.html", "bar.html"] } },
  test: { include: ["src/**/*.test.ts"] },
}));
