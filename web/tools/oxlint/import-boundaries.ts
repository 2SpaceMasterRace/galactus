import { dirname, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { defineRule } from "vite-plus/lint/plugins";
import type { ESTree } from "vite-plus/lint/plugins";

const sourceRoot = fileURLToPath(new URL("../../src/", import.meta.url));

function sourceParts(filename: string): string[] {
  return relative(sourceRoot, filename).split(sep);
}

function importedParts(filename: string, specifier: string): string[] {
  if (specifier.startsWith(".")) return sourceParts(resolve(dirname(filename), specifier));
  if (specifier.startsWith("/")) return sourceParts(resolve(sourceRoot, "..", `.${specifier}`));
  return [];
}

export function importBoundaryViolation(filename: string, specifier: string) {
  const [layer, feature] = sourceParts(filename);
  const [targetLayer, targetFeature] = importedParts(filename, specifier);

  if (layer === "domain" && targetLayer !== "domain") return "impureDomain";
  if (layer === "features" && targetLayer === "services") return "featureService";
  if (layer === "features" && targetLayer === "features" && feature !== targetFeature) {
    return "crossFeature";
  }
  return undefined;
}

export const importBoundariesRule = defineRule({
  meta: {
    messages: {
      impureDomain: "Domain modules can only import other domain modules.",
      featureService: "Use state to access services from a feature.",
      crossFeature: "Features cannot import each other. Move shared code to its owning module.",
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
