import AxeBuilder from "@axe-core/playwright";
import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";

/** Open a replayed log at full speed and wait until it has played to the end. */
export async function openReplay(page: Page, path: string, fixture = "synthetic") {
  const errors: Array<string> = [];
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("pageerror", (error) => errors.push(error.message));
  const separator = path.includes("?") ? "&" : "?";
  await page.goto(`${path}${separator}fixture=${fixture}&pace=0`);
  await expect(page.getByRole("status").first()).toContainText("replay ended", { timeout: 15_000 });
  return errors;
}

/** WCAG 2.2 A and AA rules that axe can check automatically. */
export async function expectNoAxeViolations(page: Page) {
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
    .analyze();
  const summary = results.violations.map(
    (v) => `${v.id}: ${v.help} (${v.nodes.map((n) => n.target.join(" ")).join(", ")})`,
  );
  expect(summary).toEqual([]);
}

/** Visible text never contains a raw JavaScript value. */
export async function expectNoBrokenValues(page: Page) {
  const text = await page.locator("body").innerText();
  expect(text).not.toMatch(/\b(NaN|undefined|Infinity|null)\b|\[object Object\]/);
}
