import { join } from "node:path";
import { fileURLToPath } from "node:url";
import fc from "fast-check";
import { expect, it } from "vite-plus/test";
import { importBoundaryViolation } from "../../tools/oxlint/import-boundaries.ts";

const sourceRoot = fileURLToPath(new URL("../../src/", import.meta.url));

it("keeps tracking imports in tracking at any directory depth", () => {
  fc.assert(
    fc.property(fc.array(fc.constantFrom("items", "runs", "stages"), { maxLength: 8 }), (parts) => {
      const importer = join(sourceRoot, "tracking", ...parts, "run.ts");
      const fromSourceRoot = "../".repeat(parts.length + 1);

      expect(importBoundaryViolation(importer, `${fromSourceRoot}tracking/stage`)).toBeUndefined();
      expect(importBoundaryViolation(importer, `${fromSourceRoot}services/api`)).toBe(
        "trackingImport",
      );
    }),
  );
});

it("keeps framework and browser dependencies out of tracking", () => {
  const importer = join(sourceRoot, "tracking", "run.ts");

  expect(importBoundaryViolation(importer, "solid-js")).toBe("trackingImport");
  expect(importBoundaryViolation(importer, "effect")).toBe("trackingImport");
});

it("lets pages use state and their own modules", () => {
  const importer = join(sourceRoot, "pages", "overview", "page.tsx");

  expect(importBoundaryViolation(importer, "./chart")).toBeUndefined();
  expect(importBoundaryViolation(importer, "../../state/runs")).toBeUndefined();
  expect(importBoundaryViolation(importer, "/src/pages/../services/api")).toBe("pageService");
  expect(importBoundaryViolation(importer, "../lineage/page")).toBe("crossPage");
});
