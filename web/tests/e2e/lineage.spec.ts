import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import { expectNoAxeViolations, expectNoBrokenValues, openReplay } from "./support.ts";

const bar = (page: Page) => page.getByRole("slider", { name: "Segment of the sequence" });

test("j and k step through segments, 1 to 3 switch views, and the URL keeps both", async ({
  page,
}) => {
  const errors = await openReplay(page, "/lineage/0/0");
  await expect(page.getByRole("heading", { level: 1 })).toContainText("shard 0");
  await expect(bar(page)).toHaveAttribute("aria-valuenow", "0");
  await page.keyboard.press("j");
  await expect(bar(page)).toHaveAttribute("aria-valuenow", "1");
  await expect(page).toHaveURL(/segment=1/);
  await page.keyboard.press("k");
  await expect(bar(page)).toHaveAttribute("aria-valuenow", "0");
  await page.keyboard.press("k");
  await expect(bar(page)).toHaveAttribute("aria-valuenow", "0");

  // The bar itself is one slider: arrows step, End jumps to the last segment.
  await bar(page).focus();
  await page.keyboard.press("ArrowRight");
  await expect(bar(page)).toHaveAttribute("aria-valuetext", /^segment B /);
  await page.keyboard.press("End");
  const last = Number(await bar(page).getAttribute("aria-valuemax"));
  await expect(bar(page)).toHaveAttribute("aria-valuenow", String(last));
  await page.keyboard.press("Home");

  await page.keyboard.press("2");
  await expect(page).toHaveURL(/view=decisions/);
  await expect(page.getByRole("table")).toContainText("lang_en");
  await page.keyboard.press("3");
  await expect(page).toHaveURL(/view=source/);
  await expect(page.getByText("segment-", { exact: false }).first()).toBeVisible();
  await page.keyboard.press("1");
  await expect(page.getByRole("group", { name: /Text of document/ })).toBeVisible();

  // Stepping segments and views replaces the history entry; the page before is one Back away.
  await page.goBack();
  await expect(page).not.toHaveURL(/\/lineage/);
  expect(errors).toEqual([]);
});

test("prev, next and random move between sequences and stay in range", async ({ page }) => {
  await openReplay(page, "/lineage/0/0");
  const prev = page.getByRole("button", { name: "prev sequence" });
  const next = page.getByRole("button", { name: "next sequence" });
  await expect(prev).toBeDisabled();
  await next.click();
  await expect(page).toHaveURL(/\/lineage\/0\/1/);
  await expect(page.getByRole("heading", { level: 1 })).toContainText("seq 1");
  await page.getByRole("button", { name: "random sequence" }).click();
  await expect(page).not.toHaveURL(/\/lineage\/0\/1(\?|$)/);
  await expect(page).toHaveURL(/\/lineage\/0\/[0-5](\?|$)/);
  await page.goto("/lineage/0/5?fixture=synthetic&pace=0");
  await expect(next).toBeDisabled();
});

test("clicking the bar selects the segment under the pointer", async ({ page }) => {
  await openReplay(page, "/lineage/0/0");
  const box = await bar(page).boundingBox();
  if (box === null) throw new Error("the segment bar is not visible");
  // The first segment starts at token 0, so the left edge always lands in it.
  await page.mouse.click(box.x + 2, box.y + box.height / 2);
  await expect(bar(page)).toHaveAttribute("aria-valuenow", "0");
  const max = Number(await bar(page).getAttribute("aria-valuemax"));
  for (let x = box.x + box.width - 2; x > box.x; x -= 4) {
    await page.mouse.click(x, box.y + box.height / 2);
    if ((await bar(page).getAttribute("aria-valuenow")) === String(max)) break;
  }
  await expect(bar(page)).toHaveAttribute("aria-valuenow", String(max));
  await expect(page).toHaveURL(new RegExp(`segment=${max}`));
});

test("a sequence that does not exist says so instead of breaking", async ({ page }) => {
  const errors = await openReplay(page, "/lineage/0/999");
  await expect(page.getByRole("heading", { name: "No such sequence" })).toBeVisible();
  expect(errors).toEqual([]);
});

for (const colorScheme of ["light", "dark"] as const) {
  test(`every stress sequence is accessible in the ${colorScheme} theme`, async ({ page }) => {
    await page.emulateMedia({ colorScheme });
    const errors = await openReplay(page, "/lineage/0/0", "stress");
    const count = Number(
      (await page.getByText(/of \d+ in shard/).innerText()).match(/of (\d+) in shard/)?.[1],
    );
    expect(count).toBeGreaterThan(0);
    for (let index = 0; index < count; index += 1) {
      await page.goto(`/lineage/0/${index}?fixture=stress&pace=0`);
      await expect(page.getByRole("heading", { level: 1 })).toContainText(`seq ${index}`);
      await expectNoAxeViolations(page);
      await expectNoBrokenValues(page);
      // Nothing may push the page wider than the window, however long the path or text.
      const overflow = await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
      );
      expect(overflow).toBeLessThanOrEqual(0);
    }
    expect(errors).toEqual([]);
  });
}
