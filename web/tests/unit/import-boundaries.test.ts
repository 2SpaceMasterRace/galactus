import { join } from "node:path";
import { fileURLToPath } from "node:url";
import fc from "fast-check";
import { expect, it } from "vite-plus/test";
import { importBoundaryViolation } from "../../tools/oxlint/import-boundaries.ts";
import type { Layer } from "../../tools/oxlint/import-boundaries.ts";

const sourceRoot = fileURLToPath(new URL("../../src/", import.meta.url));
const file = (...parts: ReadonlyArray<string>) => join(sourceRoot, ...parts);

const allLayers: ReadonlyArray<Layer> = [
  "app",
  "domain",
  "schema",
  "services",
  "state",
  "features",
  "ui",
  "data-tools",
  "workers",
  "styles",
];

it("keeps domain free of every other layer and of Solid, at any depth", () => {
  fc.assert(
    fc.property(
      fc.array(fc.constantFrom("run", "stage", "lineage"), { maxLength: 6 }),
      fc.constantFrom(...allLayers.filter((layer) => layer !== "domain")),
      (parts, other) => {
        const importer = file("domain", ...parts, "funnel.ts");
        const up = "../".repeat(parts.length + 1);
        expect(importBoundaryViolation(importer, `${up}domain/ids`)).toBeUndefined();
        expect(importBoundaryViolation(importer, `${up}${other}/x`)).toBe("layer");
        expect(importBoundaryViolation(importer, "effect")).toBeUndefined();
        expect(importBoundaryViolation(importer, "@effect/atom-solid")).toBe("package");
        expect(importBoundaryViolation(importer, "solid-js")).toBe("package");
      },
    ),
  );
});

it("lets features read state but never services or another feature", () => {
  const importer = file("features", "overview", "page.tsx");
  expect(importBoundaryViolation(importer, "./funnel-panel")).toBeUndefined();
  expect(importBoundaryViolation(importer, "../../state/runs")).toBeUndefined();
  expect(importBoundaryViolation(importer, "../../ui/button")).toBeUndefined();
  expect(importBoundaryViolation(importer, "../../services/api-client")).toBe("layer");
  expect(importBoundaryViolation(importer, "/src/features/../services/api")).toBe("layer");
  expect(importBoundaryViolation(importer, "../lineage/page")).toBe("crossFeature");
});

it("keeps chart and grid libraries inside data-tools", () => {
  fc.assert(
    fc.property(
      fc.constantFrom("uplot", "@observablehq/plot", "@uwdata/vgplot", "@finos/perspective-viewer"),
      fc.constantFrom(...allLayers.filter((layer) => layer !== "data-tools")),
      (library, layer) => {
        expect(importBoundaryViolation(file("data-tools", "plot.tsx"), library)).toBeUndefined();
        expect(importBoundaryViolation(file(layer, "x.ts"), library)).toBe("package");
      },
    ),
  );
});

it("keeps ui ignorant of runs and stages", () => {
  const importer = file("ui", "button.tsx");
  expect(importBoundaryViolation(importer, "@kobalte/core/button")).toBeUndefined();
  expect(importBoundaryViolation(importer, "../domain/run")).toBe("layer");
});

it("rejects path aliases, which would hide the target layer", () => {
  const importer = file("features", "overview", "page.tsx");
  expect(importBoundaryViolation(importer, "@/services/api")).toBe("alias");
  expect(importBoundaryViolation(importer, "~/services/api")).toBe("alias");
});

it("does not layer the entry point or files outside src", () => {
  expect(importBoundaryViolation(file("main.tsx"), "./services/event-stream")).toBeUndefined();
  expect(
    importBoundaryViolation(join(sourceRoot, "..", "tests", "unit", "x.test.ts"), "node:fs"),
  ).toBeUndefined();
});
