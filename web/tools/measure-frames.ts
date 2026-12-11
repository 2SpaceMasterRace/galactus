// Measure frame gaps and run drill-down latency on the replay build, the
// numbers reported in the project report (Results, dashboard performance).
// Usage: `pnpm exec vp build --mode replay`, start `pnpm exec vp preview`,
// then `pnpm perf:measure [base-url]` (default http://127.0.0.1:4173).

import { chromium } from "@playwright/test";

const base = process.argv[2] ?? "http://127.0.0.1:4173";
// 10 runs of 3 s at 20x replay speed: long enough to cover chart start-up and
// steady streaming, short enough to finish in under a minute.
const runs = 10;
const windowMs = 3000;
const drillTrials = 20;
const runIds = ["r-001", "r-002", "r-003"];

const quantile = (values: ReadonlyArray<number>, q: number): number => {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))] ?? 0;
};

// Same override as playwright.config.ts, for a Chromium outside Playwright's cache.
const executablePath = process.env["PLAYWRIGHT_CHROMIUM_EXECUTABLE"];
const browser = await chromium.launch(executablePath === undefined ? {} : { executablePath });
const gaps: Array<number> = [];
const worst: Array<number> = [];
for (let run = 0; run < runs; run++) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.goto(`${base}/overview?pace=20&fixture=synthetic`);
  await page.locator("main canvas").nth(2).waitFor();
  const sample = await page.evaluate(
    (duration) =>
      new Promise<Array<number>>((resolve) => {
        const out: Array<number> = [];
        let last = performance.now();
        const end = last + duration;
        const tick = (now: number) => {
          out.push(now - last);
          last = now;
          if (now < end) requestAnimationFrame(tick);
          else resolve(out);
        };
        requestAnimationFrame(tick);
      }),
    windowMs,
  );
  gaps.push(...sample);
  worst.push(Math.max(...sample));
  await page.close();
}

const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
await page.goto(`${base}/overview?pace=0&fixture=synthetic`);
await page
  .getByRole("status")
  .first()
  .filter({ hasText: "replay ended" })
  .waitFor({ timeout: 15000 });
const drill: Array<number> = [];
for (let trial = 0; trial < drillTrials; trial++) {
  const id = runIds[trial % runIds.length] ?? "r-001";
  const box = page.getByRole("checkbox", { name: new RegExp(id) });
  const start = Date.now();
  await box.click();
  await page.getByRole("heading", { level: 1 }).filter({ hasText: id }).first().waitFor();
  drill.push(Date.now() - start);
  await box.click();
}
await browser.close();

console.log(
  JSON.stringify(
    {
      frames: gaps.length,
      median_gap_ms: quantile(gaps, 0.5),
      p95_gap_ms: quantile(gaps, 0.95),
      p99_gap_ms: quantile(gaps, 0.99),
      worst_per_run_ms: worst,
      drill_median_ms: quantile(drill, 0.5),
      drill_p95_ms: quantile(drill, 0.95),
    },
    null,
    2,
  ),
);
