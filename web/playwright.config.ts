import { defineConfig, devices } from "@playwright/test";

// Browser checks against the replay build: `pnpm run build --mode replay`,
// then `pnpm test:e2e`. Set PLAYWRIGHT_CHROMIUM_EXECUTABLE to use a Chromium
// that is already installed instead of `playwright install chromium`.
const executablePath = process.env["PLAYWRIGHT_CHROMIUM_EXECUTABLE"];

export default defineConfig({
  testDir: "tests/e2e",
  fullyParallel: true,
  forbidOnly: process.env["CI"] !== undefined,
  retries: 0,
  reporter: process.env["CI"] === undefined ? "list" : [["list"], ["html", { open: "never" }]],
  use: {
    baseURL: "http://127.0.0.1:4174",
    trace: "off",
    ...devices["Desktop Chrome"],
    viewport: { width: 1280, height: 900 },
    ...(executablePath === undefined ? {} : { launchOptions: { executablePath } }),
  },
  projects: [
    { name: "checks", testIgnore: /performance\.spec\.ts$/ },
    // Frame timing needs the machine to itself: run it after the other checks.
    { name: "performance", testMatch: /performance\.spec\.ts$/, dependencies: ["checks"] },
  ],
  webServer: {
    command: "pnpm exec vp preview --host 127.0.0.1 --port 4174 --strictPort",
    url: "http://127.0.0.1:4174/",
    reuseExistingServer: process.env["CI"] === undefined,
    timeout: 30_000,
  },
});
