import { defineConfig } from "vite-plus";

export default defineConfig({
  fmt: {
    ignorePatterns: ["pnpm-lock.yaml"],
  },
  lint: {
    jsPlugins: ["./tools/oxlint/plugin.ts"],
    ignorePatterns: ["tools/oxlint/anti-slop/**"],
    options: {
      typeAware: false,
      typeCheck: false,
      reportUnusedDisableDirectives: "error",
    },
    rules: {
      "typescript/ban-ts-comment": [
        "error",
        { "ts-ignore": true, "ts-nocheck": true, "ts-expect-error": "allow-with-description" },
      ],
      "typescript/consistent-type-assertions": ["error", { assertionStyle: "never" }],
      "typescript/no-explicit-any": "error",
      "typescript/no-non-null-assertion": "error",
      "typescript/no-restricted-types": [
        "error",
        { types: { "Record<string, unknown>": "Decode unknown input into a named type." } },
      ],
      "galactus/import-boundaries": "error",
      "galactus/no-module-mocking": "error",
    },
    overrides: [
      {
        files: ["src/**/*.{ts,tsx}"],
        rules: {
          "import/no-default-export": "error",
          "galactus/no-manual-effect-error-tag": "error",
          "galactus/no-manual-tag-comparison": "error",
        },
      },
      {
        files: ["**/*.{spec,test}.{ts,tsx}"],
        rules: { "galactus/import-boundaries": "off" },
      },
    ],
  },
  test: {
    include: ["tests/unit/**/*.test.ts", "src/**/*.test.{ts,tsx}"],
  },
});
