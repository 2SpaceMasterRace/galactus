import { dirname, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { defineRule } from "vite-plus/lint/plugins";
import type { ESTree } from "vite-plus/lint/plugins";

// The dependency rules from section 4 of the frontend expectations doc.
// Each layer lists the layers it may import and the packages it may import.

const sourceRoot = fileURLToPath(new URL("../../src/", import.meta.url));

export type Layer =
  | "app"
  | "domain"
  | "schema"
  | "services"
  | "state"
  | "features"
  | "ui"
  | "data-tools"
  | "workers"
  | "styles";

const layers: ReadonlySet<string> = new Set<Layer>([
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
]);

const solid = ["solid-js", "@solidjs/web"] as const;
const atoms = ["@effect/atom-solid"] as const;
const effect = ["effect"] as const;
const dataTools = [
  "@finos/perspective",
  "@finos/perspective-viewer",
  "@finos/perspective-viewer-datagrid",
  "@finos/perspective-viewer-d3fc",
  "@uwdata/mosaic-core",
  "@uwdata/vgplot",
  "@observablehq/plot",
  "uplot",
] as const;

type Policy = { readonly layers: ReadonlyArray<Layer>; readonly packages: ReadonlyArray<string> };

const policies: { readonly [L in Layer]: Policy } = {
  // Composition root: wires live layers, shell and router.
  app: {
    layers: ["app", "domain", "schema", "services", "state", "features", "ui", "styles"],
    packages: [...solid, ...atoms, ...effect],
  },
  // Runs in tests without a browser. Effect's pure data modules (Match, Data)
  // are allowed; services, layers and Solid are not.
  domain: { layers: ["domain"], packages: effect },
  schema: { layers: ["schema", "domain"], packages: effect },
  services: { layers: ["services", "domain", "schema"], packages: effect },
  state: { layers: ["state", "services", "domain", "schema"], packages: effect },
  features: {
    layers: ["features", "domain", "state", "ui", "data-tools"],
    packages: [...solid, ...atoms, ...effect],
  },
  // Knows nothing about runs or stages.
  ui: { layers: ["ui", "styles"], packages: [...solid, "@kobalte/core"] },
  // The only layer that touches the chart and grid libraries.
  "data-tools": { layers: ["data-tools", "domain", "ui"], packages: [...solid, ...dataTools] },
  workers: { layers: ["workers", "domain", "schema"], packages: ["apache-arrow", ...effect] },
  styles: { layers: ["styles"], packages: [] },
};

function sourceParts(filename: string): ReadonlyArray<string> {
  return relative(sourceRoot, filename).split(sep);
}

type Target =
  | { readonly _tag: "Internal"; readonly parts: ReadonlyArray<string> }
  | { readonly _tag: "Package"; readonly name: string }
  | { readonly _tag: "Builtin" }
  | { readonly _tag: "Alias" };

/** Classify an import specifier relative to the importing file. */
export function classifyImport(filename: string, specifier: string): Target {
  if (specifier.startsWith(".")) {
    return { _tag: "Internal", parts: sourceParts(resolve(dirname(filename), specifier)) };
  }
  if (specifier.startsWith("/")) {
    return { _tag: "Internal", parts: sourceParts(resolve(sourceRoot, "..", `.${specifier}`)) };
  }
  if (specifier.startsWith("node:")) return { _tag: "Builtin" };
  // Path aliases would hide the layer of the target from this rule.
  if (/^(@\/|~\/|#|src\/)/.test(specifier)) return { _tag: "Alias" };
  const segments = specifier.split("/");
  const name = specifier.startsWith("@") ? segments.slice(0, 2).join("/") : (segments[0] ?? "");
  return { _tag: "Package", name };
}

function isLayer(value: string | undefined): value is Layer {
  return value !== undefined && layers.has(value);
}

export type Violation =
  | "alias"
  | "builtin"
  | "layer"
  | "package"
  | "crossFeature"
  | "outsideSource"
  | "unknownLayer";

/** Return the rule broken by importing `specifier` from `filename`, if any. */
export function importBoundaryViolation(
  filename: string,
  specifier: string,
): Violation | undefined {
  const [layer, feature] = sourceParts(filename);
  // Files outside src/ (tests, tools, config) are not layered; src/main.ts is the entry point.
  if (layer === undefined || layer === ".." || sourceParts(filename).length === 1) return undefined;
  if (!isLayer(layer)) return "unknownLayer";
  const policy = policies[layer];
  const target = classifyImport(filename, specifier);

  switch (target._tag) {
    case "Alias":
      return "alias";
    case "Builtin":
      return "builtin";
    case "Package":
      return policy.packages.includes(target.name) ? undefined : "package";
    case "Internal": {
      const [targetLayer, targetFeature] = target.parts;
      if (targetLayer === ".." || targetLayer === undefined) return "outsideSource";
      if (!isLayer(targetLayer)) return "unknownLayer";
      if (!policy.layers.includes(targetLayer)) return "layer";
      if (layer === "features" && targetLayer === "features" && feature !== targetFeature) {
        return "crossFeature";
      }
      return undefined;
    }
    default:
      return target satisfies never;
  }
}

export const importBoundariesRule = defineRule({
  meta: {
    messages: {
      alias: "Use a relative import so the layer of the target is visible.",
      builtin: "Application code runs in the browser; Node built-ins are not available.",
      layer: "This layer cannot import that layer. See section 4 of the frontend doc.",
      package: "This layer cannot import that package. See section 4 of the frontend doc.",
      crossFeature:
        "Features cannot import each other. Move shared code to domain/, state/ or ui/.",
      outsideSource: "Application code cannot import files outside src/.",
      unknownLayer: "Put this module in one of the layers listed in section 4 of the frontend doc.",
    },
  },
  create(context) {
    function checkSource(source: ESTree.Node | null) {
      if (source?.type !== "Literal" || typeof source.value !== "string") return;
      const messageId = importBoundaryViolation(context.filename, source.value);
      if (messageId) context.report({ node: source, messageId });
    }

    return {
      ImportDeclaration(node) {
        checkSource(node.source);
      },
      ExportNamedDeclaration(node) {
        checkSource(node.source);
      },
      ExportAllDeclaration(node) {
        checkSource(node.source);
      },
      ImportExpression(node) {
        checkSource(node.source);
      },
      TSImportType(node) {
        checkSource(node.source);
      },
    };
  },
});
