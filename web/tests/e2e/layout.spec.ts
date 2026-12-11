import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import { openReplay } from "./support.ts";

const panelOrder = (page: Page) => page.locator("main section > header > h2").allInnerTexts();

test("pin, move and hide panels; the layout survives a reload", async ({ page }) => {
  const errors = await openReplay(page, "/overview?runs=r-001");
  const before = await panelOrder(page);
  expect(before.slice(0, 2)).toEqual(["PIPELINE", "THROUGHPUT"]);

  await page.getByRole("button", { name: "Pin the memory panel to the top" }).click();
  await expect
    .poll(() => panelOrder(page))
    .toEqual(["MEMORY", "PIPELINE", "THROUGHPUT", "CPU", "ARTIFACTS"]);
  await page.getByRole("button", { name: "Move the CPU panel earlier" }).click();
  await expect
    .poll(() => panelOrder(page))
    .toEqual(["MEMORY", "PIPELINE", "CPU", "THROUGHPUT", "ARTIFACTS"]);
  await page.getByRole("button", { name: "Hide the artifacts panel" }).click();
  await expect.poll(() => panelOrder(page)).toEqual(["MEMORY", "PIPELINE", "CPU", "THROUGHPUT"]);

  await openReplay(page, "/overview?runs=r-001");
  await expect.poll(() => panelOrder(page)).toEqual(["MEMORY", "PIPELINE", "CPU", "THROUGHPUT"]);

  await page.getByRole("button", { name: "Show the artifacts panel again" }).click();
  await page.getByRole("button", { name: "reset" }).click();
  await expect.poll(() => panelOrder(page)).toEqual(before);
  expect(errors).toEqual([]);
});

test("save a view, change the layout, apply the view back; export and import the file", async ({
  page,
}) => {
  await openReplay(page, "/overview?runs=r-001");
  await page.getByText("Saved views", { exact: true }).click();
  const name = page.getByLabel("Save this layout as");
  await name.fill("../bad");
  await expect(page.getByRole("button", { name: "Save", exact: true })).toBeDisabled();
  await name.fill("debug-memory");
  await page.getByRole("button", { name: "Hide the CPU panel" }).click();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Saved.")).toBeVisible();

  const download = page.waitForEvent("download");
  await page.getByRole("link", { name: "Export debug-memory.json" }).click();
  const file = await (await download).path();

  await page.getByRole("button", { name: "reset" }).click();
  await expect.poll(() => panelOrder(page)).toContain("CPU");
  await page.getByRole("button", { name: "Apply the view debug-memory" }).click();
  await expect.poll(() => panelOrder(page)).not.toContain("CPU");

  await page.getByRole("button", { name: "reset" }).click();
  await page.getByLabel("Import a view file").setInputFiles(file);
  await expect(page.getByText("Applied.")).toBeVisible();
  await expect.poll(() => panelOrder(page)).not.toContain("CPU");

  await page.getByLabel("Import a view file").setInputFiles({
    name: "broken.json",
    mimeType: "application/json",
    buffer: Buffer.from('{"name":"x","page":"overview","panels":[{"id":"nope"}]}'),
  });
  await expect(page.getByText(/view file/i).last()).toBeVisible();
  await expect.poll(() => panelOrder(page)).not.toContain("CPU");
});
