import { expect, test } from "@playwright/test";
import { openReplay } from "./support.ts";

// One worker, one test at a time: timings must not compete with each other.
test.describe.configure({ mode: "default" });

// Budgets from section 8 of the frontend doc. This file runs in its own
// Playwright project after every other check, alone, so other browsers
// competing for the CPU do not show up as dropped frames.

test("no frame takes longer than one 60 Hz frame while events stream in", async ({ page }) => {
  // pace=20 streams the 236-event log for about 5 s, so the 3 s window below
  // is entirely live updates.
  await page.goto("/overview?pace=20");
  // Measure from the moment the first screen is complete (shell, funnel and all
  // three charts built). Boot work before the first paint is not a dropped frame:
  // there was no earlier frame on screen to hold.
  await expect(page.locator("main canvas")).toHaveCount(3);
  const gaps = await page.evaluate(
    () =>
      new Promise<Array<number>>((resolve) => {
        const out: Array<number> = [];
        let last = performance.now();
        const end = last + 3000;
        const tick = (now: number) => {
          out.push(now - last);
          last = now;
          if (now < end) requestAnimationFrame(tick);
          else resolve(out);
        };
        requestAnimationFrame(tick);
      }),
  );
  const sorted = [...gaps].sort((a, b) => a - b);
  const p95 = sorted[Math.floor(sorted.length * 0.95)] ?? 0;
  const worst = sorted.at(-1) ?? 0;
  test.info().annotations.push({
    type: "frame gaps (ms)",
    description: `p95 ${p95.toFixed(1)}, max ${worst.toFixed(1)}, n ${gaps.length}`,
  });
  // One frame at 60 Hz is 16.7 ms. rAF timestamps snap to vsync, so a frame
  // that ran long shows up as a gap of two frames (33 ms); 20 ms leaves room
  // for timer jitter while still failing every dropped frame.
  expect(worst).toBeLessThanOrEqual(20);
});

test("selecting a run shows it within 100 ms (p95)", async ({ page }) => {
  await openReplay(page, "/overview");
  const timings: Array<number> = [];
  for (let i = 0; i < 20; i++) {
    const id = ["r-001", "r-002", "r-003"][i % 3] ?? "r-001";
    timings.push(
      await page.evaluate(async (run) => {
        const start = performance.now();
        history.pushState(null, "", `/overview?runs=${run}`);
        dispatchEvent(new PopStateEvent("popstate"));
        await new Promise<void>((resolve) => {
          const check = () => {
            const heading = document.querySelector("main h1")?.textContent ?? "";
            if (heading.includes(run)) resolve();
            else requestAnimationFrame(check);
          };
          check();
        });
        return performance.now() - start;
      }, id),
    );
  }
  const sorted = [...timings].sort((a, b) => a - b);
  const p95 = sorted[Math.floor(sorted.length * 0.95)] ?? 0;
  test.info().annotations.push({ type: "drill-down (ms)", description: `p95 ${p95.toFixed(1)}` });
  expect(p95).toBeLessThanOrEqual(100);
});
