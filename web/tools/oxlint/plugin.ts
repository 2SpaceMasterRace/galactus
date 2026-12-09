import { definePlugin } from "vite-plus/lint/plugins";
import { noManualEffectErrorTagRule } from "./anti-slop/effect/rules/no-manual-effect-error-tag.ts";
import { noManualTagComparisonRule } from "./anti-slop/effect/rules/no-manual-tag-comparison.ts";
import { noModuleMockingRule } from "./anti-slop/rules/no-module-mocking.ts";
import { importBoundariesRule } from "./import-boundaries.ts";

// Selected anti-slop rules from dmmulroy/anti-slop at 63dbb09f73438e550a6991dc6d778f979ffbf183.
export default definePlugin({
  meta: { name: "galactus" },
  rules: {
    "import-boundaries": importBoundariesRule,
    "no-manual-effect-error-tag": noManualEffectErrorTagRule,
    "no-manual-tag-comparison": noManualTagComparisonRule,
    "no-module-mocking": noModuleMockingRule,
  },
});
