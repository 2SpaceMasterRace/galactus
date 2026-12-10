import { expect, test } from "@playwright/test";
import { expectNoAxeViolations, expectNoBrokenValues, openReplay } from "./support.ts";

// Worst-case data from tests/fixtures/stress (synthetic).

test("worst-case runs never break the layout or leak raw values", async ({ page }) => {
  let dialogs = 0;
  page.on("dialog", async (dialog) => {
    dialogs += 1;
    await dialog.dismiss();
  });
  const errors = await openReplay(page, "/overview", "stress");
  for (const path of [
    "/overview?runs=r-long",
    "/overview?runs=r-huge",
    "/overview?runs=r-zero",
    "/overview?runs=r-empty",
    "/overview?runs=r-text",
    "/overview?runs=r-short",
    "/compare?runs=r-huge,r-zero,r-long",
    "/stages/filters?runs=r-zero",
  ]) {
    await page.evaluate((url) => {
      history.pushState(null, "", url);
      dispatchEvent(new PopStateEvent("popstate"));
    }, path);
    await page.waitForTimeout(50);
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
    expect(overflow, `horizontal overflow on ${path}`).toBeLessThanOrEqual(0);
    await expectNoBrokenValues(page);
    await expectNoAxeViolations(page);
  }
  expect(dialogs, "markup in names must render as text").toBe(0);
  expect(errors).toEqual([]);
});

test("ten-billion-document counts stay short", async ({ page }) => {
  await openReplay(page, "/overview?runs=r-huge", "stress");
  await expect(page.getByText("docs in 10.0B")).toBeVisible();
  await expect(page.getByRole("row", { name: /^extract/ })).toContainText("8.30B");
});

test("markup in a run name is shown as text", async ({ page }) => {
  await openReplay(page, "/overview?runs=r-text", "stress");
  await expect(page.getByRole("heading", { level: 1 }).locator("..")).toContainText(
    "<script>alert(1)</script>",
  );
});

test("a run that never reported explains itself", async ({ page }) => {
  await openReplay(page, "/overview?runs=r-empty", "stress");
  await expect(page.getByText("none has finished yet")).toBeVisible();
});
