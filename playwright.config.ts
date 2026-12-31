import { defineConfig } from "@playwright/test";
import { existsSync, readdirSync } from "node:fs";

/** An installed Chromium: the one named in PLAYWRIGHT_CHROMIUM, else Edge's on Windows, else Playwright's own. */
function installedChromium(): string | undefined {
  if (process.env.PLAYWRIGHT_CHROMIUM) return process.env.PLAYWRIGHT_CHROMIUM;
  const edge = "C:/Program Files (x86)/Microsoft/EdgeCore";
  if (!existsSync(edge)) return undefined;
  return readdirSync(edge)
    .sort((a, b) => b.localeCompare(a, "en", { numeric: true }))
    .map((version) => `${edge}/${version}/msedge.exe`)
    .find((path) => existsSync(path));
}

export default defineConfig({
  testDir: "tests/ui",
  fullyParallel: true,
  use: { baseURL: "http://localhost:1430", launchOptions: { executablePath: installedChromium() } },
  // A pretend backend is added only in this mode; see vite.config.ts.
  webServer: { command: "npx vite --mode ui-test --port 1430 --strictPort", url: "http://localhost:1430", reuseExistingServer: false },
});
