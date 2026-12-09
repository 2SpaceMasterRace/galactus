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
  const [layer, page] = sourceParts(filename);
  const [targetLayer, targetPage] = importedParts(filename, specifier);

  if (layer === "tracking" && targetLayer !== "tracking") return "trackingImport";
  if (layer === "pages" && targetLayer === "services") return "pageService";
  if (layer === "pages" && targetLayer === "pages" && page !== targetPage) {
    return "crossPage";
  }
  return undefined;
}

export const importBoundariesRule = defineRule({
  meta: {
    messages: {
      trackingImport: "Modules in tracking/ can only import other modules in tracking/.",
      pageService: "Use state to access services from a page.",
      crossPage: "Pages cannot import each other. Move shared code to its owning module.",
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
