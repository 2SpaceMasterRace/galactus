import { expect, test } from "@playwright/test";
import { openReplay } from "./support.ts";

test("the config diff lists only the keys that differ, per run", async ({ page }) => {
  const errors = await openReplay(page, "/compare?runs=r-001,r-003");
  const diff = page.getByRole("table", { name: /Recipe settings that differ/ });
  await expect(
    page.getByRole("heading", { name: /Config diff \(3 of \d+ keys differ\)/ }),
  ).toBeVisible();
  const keys = await diff.locator("tbody th").allInnerTexts();
  expect(keys.toSorted()).toEqual(["dedup.threshold", "seed", "tokenizer.vocab_size"]);
  await expect(diff.locator("tbody tr", { hasText: "dedup.threshold" })).toContainText("0.7");
  expect(errors).toEqual([]);
});

test("the recipe history scrubs through versions and shows what changed", async ({ page }) => {
  await openReplay(page, "/compare");
  const history = page.locator("section", {
    has: page.getByRole("heading", { name: "Recipe history" }),
  });
  const slider = history.getByRole("slider");
  await expect(slider).toHaveAttribute("aria-valuetext", /r-003/);
  await expect(history.getByRole("list", { name: "Changes since r-002" })).toContainText(
    "dedup.threshold",
  );

  await slider.focus();
  await page.keyboard.press("ArrowLeft");
  await expect(slider).toHaveAttribute("aria-valuetext", /r-002/);
  await expect(page).toHaveURL(/version=r-002/);
  await expect(history.getByRole("list", { name: "Changes since r-001" })).toContainText(
    "filters.min_words",
  );

  await page.keyboard.press("Home");
  await expect(history.getByText(/The first version/)).toBeVisible();

  await page.keyboard.press("End");
  await history.getByRole("button", { name: /Compare r-002 and r-003/ }).click();
  await expect(page).toHaveURL(/runs=r-002,r-003/);
  await expect(page.getByRole("table", { name: /Recipe settings that differ/ })).toBeVisible();

  // Scrubbing replaced history; choosing runs pushed one entry.
  await page.goBack();
  await expect(page).not.toHaveURL(/runs=r-002,r-003/);
});

test("adding and removing runs rebuilds every chart without errors", async ({ page }) => {
  const errors = await openReplay(page, "/compare?runs=r-001,r-002");
  await expect(page.locator("main canvas").first()).toBeVisible();
  await page.getByRole("checkbox", { name: /r-003/ }).check();
  await expect(page).toHaveURL(/runs=r-001,r-002,r-003|runs=r-003,r-001,r-002/);
  await page.getByRole("checkbox", { name: /r-001/ }).uncheck();
  await page.getByRole("checkbox", { name: /r-001/ }).check();
  // Charts rebuild one per frame; give the queue time to drain before checking.
  await page.waitForTimeout(500);
  await expect(page.getByRole("heading", { name: "Compare", exact: true })).toBeVisible();
  expect(errors).toEqual([]);
});

test("run IDs in the docs-kept table never wrap", async ({ page }) => {
  await openReplay(page, "/compare?runs=r-001,r-003");
  const table = page.getByRole("table", { name: /Documents kept after each stage/ });
  const cells = table.locator("td", { hasText: /^r-00\d$/ });
  expect(await cells.count()).toBeGreaterThan(0);
  // A wrapped ID renders as more than one line box of text.
  const lines = await cells.evaluateAll((tds) =>
    tds.map((td) => {
      const range = document.createRange();
      range.selectNodeContents(td);
      return new Set([...range.getClientRects()].map((rect) => Math.round(rect.top))).size;
    }),
  );
  expect(lines.every((n) => n === 1)).toBe(true);
});
