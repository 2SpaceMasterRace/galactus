import { expect, test } from "@playwright/test";
import { openReplay } from "./support.ts";

// Budgets from section 8 of the frontend doc.

test("live replay does not drop frames", async ({ page }) => {
  await page.goto("/overview?pace=20");
  // Record the gap between animation frames while events stream in.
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
  test.info().annotations.push({
    type: "frame gaps (ms)",
    description: `p95 ${p95.toFixed(1)}, max ${Math.max(...gaps).toFixed(1)}, n ${gaps.length}`,
  });
  // One frame at 60 Hz is 16.7 ms; allow scheduler jitter of 2 ms on the p95.
  expect(p95).toBeLessThanOrEqual(18.7);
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
