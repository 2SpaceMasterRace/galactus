import { expect, test } from "@playwright/test";
import { openReplay } from "./support.ts";

test("every page and run is reachable with the keyboard alone, with visible focus", async ({
  page,
}) => {
  await openReplay(page, "/overview");
  const reached: Array<string> = [];
  for (let i = 0; i < 12; i++) {
    await page.keyboard.press("Tab");
    const focused = page.locator(":focus");
    const outline = await focused.evaluate((el) => getComputedStyle(el).outlineStyle);
    expect(outline, `focus ring on tab stop ${i + 1}`).not.toBe("none");
    reached.push(
      (await focused.getAttribute("aria-label")) ?? (await focused.innerText()).trim() ?? "",
    );
    reached.push((await focused.getAttribute("id")) ?? "");
  }
  for (const name of ["Overview", "Stages", "Compare", "Lineage", "Benchmarks"]) {
    expect(reached).toContain(name);
  }
  expect(reached).toEqual(expect.arrayContaining(["run-r-003", "run-r-002", "run-r-001"]));
});

test("Enter follows a page link and Space selects a run", async ({ page }) => {
  await openReplay(page, "/overview");
  await page.getByRole("link", { name: "Compare" }).focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/compare$/);
  await page.getByRole("checkbox", { name: /r-001/ }).focus();
  await page.keyboard.press("Space");
  await page.getByRole("checkbox", { name: /r-002/ }).focus();
  await page.keyboard.press("Space");
  await expect(page).toHaveURL(/\/compare\?runs=r-001,r-002$/);
  await expect(page.getByRole("heading", { name: "Compare" })).toBeVisible();
});
