import { join } from "node:path";
import { fileURLToPath } from "node:url";
import fc from "fast-check";
import { expect, it } from "vite-plus/test";
import { importBoundaryViolation } from "../../tools/oxlint/import-boundaries.ts";

const sourceRoot = fileURLToPath(new URL("../../src/", import.meta.url));

it("keeps domain imports in the domain at any directory depth", () => {
  fc.assert(
    fc.property(fc.array(fc.constantFrom("items", "runs", "stages"), { maxLength: 8 }), (parts) => {
      const importer = join(sourceRoot, "domain", ...parts, "run.ts");
      const fromSourceRoot = "../".repeat(parts.length + 1);

      expect(importBoundaryViolation(importer, `${fromSourceRoot}domain/stage`)).toBeUndefined();
      expect(importBoundaryViolation(importer, `${fromSourceRoot}services/api`)).toBe(
        "impureDomain",
      );
    }),
  );
});

it("keeps framework and browser dependencies out of the domain", () => {
  const importer = join(sourceRoot, "domain", "run.ts");

  expect(importBoundaryViolation(importer, "solid-js")).toBe("impureDomain");
  expect(importBoundaryViolation(importer, "effect")).toBe("impureDomain");
});

it("lets features use state and their own modules", () => {
  const importer = join(sourceRoot, "features", "overview", "page.tsx");

  expect(importBoundaryViolation(importer, "./chart")).toBeUndefined();
  expect(importBoundaryViolation(importer, "../../state/runs")).toBeUndefined();
  expect(importBoundaryViolation(importer, "/src/features/../services/api")).toBe("featureService");
  expect(importBoundaryViolation(importer, "../lineage/page")).toBe("crossFeature");
});
