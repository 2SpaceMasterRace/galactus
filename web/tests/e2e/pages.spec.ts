import { expect, test } from "@playwright/test";
import { expectNoAxeViolations, expectNoBrokenValues, openReplay } from "./support.ts";

const pages = [
  { name: "overview", path: "/overview", heading: "r-003" },
  { name: "overview of a finished run", path: "/overview?runs=r-001", heading: "r-001" },
  { name: "stage notebook", path: "/stages/dedup", heading: "Stages › dedup" },
  { name: "compare", path: "/compare?runs=r-001,r-002", heading: "Compare" },
  {
    name: "compare without a selection",
    path: "/compare",
    heading: "Select two or more runs to compare",
  },
  { name: "lineage", path: "/lineage/0/0", heading: "Lineage shard 0" },
  {
    name: "lineage decisions",
    path: "/lineage/0/1?segment=1&view=decisions",
    heading: "Lineage shard 0",
  },
  { name: "compare history only", path: "/compare?version=r-002", heading: "Recipe history" },
  { name: "benchmarks", path: "/benchmarks", heading: "No benchmark results yet" },
] as const;

for (const colorScheme of ["light", "dark"] as const) {
  test.describe(`${colorScheme} theme`, () => {
    test.use({ colorScheme });
    for (const { name, path, heading } of pages) {
      test(`${name} is accessible and shows no broken values`, async ({ page }) => {
        const errors = await openReplay(page, path);
        await expect(page.getByRole("heading", { name: heading }).first()).toBeVisible();
        await expectNoAxeViolations(page);
        await expectNoBrokenValues(page);
        expect(errors).toEqual([]);
      });
    }
  });
}

test("the replay says it is synthetic while it plays", async ({ page }) => {
  await page.goto("/overview?pace=200");
  await expect(page.getByRole("status").first()).toContainText("synthetic data");
});

test("the URL keeps the selection across back and forward", async ({ page }) => {
  await openReplay(page, "/overview");
  await page.getByRole("checkbox", { name: /r-001/ }).check();
  await expect(page).toHaveURL(/\/overview\?runs=r-001$/);
  await expect(page.getByRole("heading", { level: 1 })).toContainText("r-001");
  await page.getByRole("link", { name: "Compare" }).click();
  await expect(page).toHaveURL(/\/compare\?runs=r-001$/);
  await page.goBack();
  await expect(page).toHaveURL(/\/overview\?runs=r-001$/);
  await page.goBack();
  await expect(page).toHaveURL(/\/overview$/);
  await expect(page.getByRole("heading", { level: 1 })).toContainText("r-003");
});

test("funnel stages link to their notebooks", async ({ page }) => {
  await openReplay(page, "/overview?runs=r-001");
  await page.getByRole("link", { name: "filters", exact: true }).click();
  await expect(page).toHaveURL(/\/stages\/filters\?runs=r-001$/);
  await expect(page.getByText(/On r-001, filters removed/)).toBeVisible();
});
