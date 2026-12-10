import solid from "@solidjs/vite-plugin";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite-plus";

export default defineConfig({
  plugins: [solid(), tailwindcss()],
  fmt: {
    // Generated from ../schemas by tools/gen-schemas.ts; checked by gen:schemas:check instead.
    // Agent skills are upstream copies pinned by hash (tools/skills.ts); formatting would break the pin.
    ignorePatterns: [
      "pnpm-lock.yaml",
      "src/schema/generated/**",
      "tests/fixtures/**",
      ".agents/skills/**",
    ],
  },
  lint: {
    jsPlugins: ["./tools/oxlint/plugin.ts"],
    ignorePatterns: ["tools/oxlint/anti-slop/**", "src/schema/generated/**", ".agents/skills/**"],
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
