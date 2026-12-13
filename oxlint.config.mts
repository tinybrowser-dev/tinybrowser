import cloudflare from "@cloudflare/oxlint-config";
import { defineConfig } from "oxlint";

const testFiles = [
  "**/*.{test,spec}.{ts,tsx,mts,cts,mjs,cjs}",
  "**/__tests__/**/*.{ts,tsx,mts,cts,mjs,cjs}",
];

const testSources = ["**/test/**/*.{ts,tsx,mts,cts,mjs,cjs}"];

export default defineConfig({
  extends: [cloudflare],
  env: cloudflare.env,
  ignorePatterns: [
    ...cloudflare.ignorePatterns,
    "**/dist/**",
    "**/target/**",
    "**/.astro/**",
    "third_party/**",
  ],
  options: {
    typeAware: true,
    typeCheck: false,
  },
  plugins: [...(cloudflare.plugins ?? []), "jest", "effecttsgo"],
  overrides: [
    {
      files: testFiles,
      env: { jest: true },
      rules: {
        "jest/expect-expect": [
          "error",
          { assertFunctionNames: ["expect", "expectConnectionRefused"] },
        ],
        "jest/no-disabled-tests": "error",
        "jest/no-standalone-expect": "error",
        "jest/valid-title": "error",
        "jest/no-identical-title": "error",
      },
    },
    {
      files: ["**/live-*.test.{ts,mjs}"],
      rules: {
        // live tests assert through shared helper classes that are not test blocks
        "jest/no-standalone-expect": "off",
      },
    },
    {
      files: testSources,
      rules: {
        // bun tests are Promise-based and log through the test runner
        "effecttsgo/global-console": "off",
        "effecttsgo/global-date": "off",
        "effecttsgo/global-fetch": "off",
        "effecttsgo/global-timers": "off",
        "effecttsgo/new-promise": "off",
      },
    },
    {
      files: ["**/scripts/**/*.{ts,tsx,mts,cts,mjs,cjs}"],
      rules: {
        // build and codegen scripts report progress to the terminal
        "effecttsgo/global-console": "off",
      },
    },
    {
      files: ["packages/cli/**/*.{ts,mts,cts,mjs,cjs}"],
      rules: {
        // the CLI is a dependency-free Node script
        "effecttsgo/global-fetch": "off",
        "effecttsgo/new-promise": "off",
      },
    },
    {
      files: ["apps/executor/**/*.{ts,tsx,mts,cts,mjs,cjs}"],
      rules: {
        // the executor is Promise-based and reads wall-clock time directly
        "effecttsgo/global-console": "off",
        "effecttsgo/global-date": "off",
        "effecttsgo/global-fetch": "off",
        "effecttsgo/global-timers": "off",
        "effecttsgo/new-promise": "off",
      },
    },
    {
      files: ["packages/wasm/src/playwright.ts", "packages/wasm/src/driver.ts"],
      rules: {
        // removed in steps 3 and 4 of #583: playwright moves onto the SDK and the driver is replaced
        "effecttsgo/extends-native-error": "off",
        "effecttsgo/global-date": "off",
        "effecttsgo/global-timers": "off",
        "effecttsgo/new-promise": "off",
        "eslint/no-empty": "off",
        "eslint/no-promise-executor-return": "off",
        "eslint/prefer-const": "off",
        "eslint/no-unused-vars": "off",
        "eslint/no-useless-assignment": "off",
        "typescript/no-unnecessary-type-assertion": "off",
        "typescript/no-unsafe-assignment": "off",
        "typescript/switch-exhaustiveness-check": "off",
        "unicorn/no-useless-spread": "off",
        "unicorn/prefer-string-replace-all": "off",
        "unicorn/prefer-string-raw": "off",
      },
    },
    {
      files: ["packages/wasm/src/driver.ts"],
      rules: {
        "effecttsgo/schema-class-missing-brand": "off",
      },
    },
    {
      files: ["packages/wasm/src/wasi.ts"],
      rules: {
        // WASI stream bindings throw tagged records into the guest
        "typescript/only-throw-error": "off",
      },
    },
    {
      files: ["packages/sdk/src/generated/**/*.ts"],
      rules: {
        // the CDDL and CDP generators mirror the protocol's empty objects
        "typescript/no-empty-object-type": "off",
      },
    },
  ],
  rules: {
    "eslint/curly": "off",
    "@nkzw/no-instanceof": "off",
    "eslint/no-console": "off",
    "eslint/no-control-regex": "off",
    "eslint/no-empty": "off",
    "eslint/no-promise-executor-return": "off",
    "eslint/no-unused-private-class-members": "off",
    "eslint/no-unused-vars": "off",
    "eslint/no-useless-assignment": "off",
    "eslint/require-yield": "off",
    "eslint/array-callback-return": "off",
    "typescript/await-thenable": "off",
    "typescript/consistent-type-imports": "off",
    "typescript/no-duplicate-type-constituents": "off",
    "typescript/no-explicit-any": "off",
    "typescript/no-floating-promises": "off",
    "@typescript-eslint/no-floating-promises": "off",
    "typescript/no-unnecessary-type-assertion": "off",
    "typescript/no-unsafe-assignment": "off",
    "typescript/no-unsafe-call": "off",
    "typescript/no-unsafe-return": "off",
    "typescript/switch-exhaustiveness-check": "off",
    "typescript/unbound-method": "off",
    "typescript/use-unknown-in-catch-callback-variable": "off",
    "import/no-namespace": "off",
    "import/consistent-type-specifier-style": "off",
    "quality/no-unsafe-dictionary-type": "off",
    "quality/no-reflect-get": "off",
    "quality/no-reflect-apply": "off",
    "quality/no-unknown-returns": "off",
    "quality/no-chained-type-assertions": "off",
    "quality/no-array-filter-map": "off",
    "quality/no-conditional-empty-object-spread": "off",
    "typescript/array-type": "off",
    "typescript/no-empty-object-type": "off",
    "typescript/no-unsafe-type-assertion": "off",
    "unicorn/consistent-function-scoping": "off",
    "unicorn/no-hex-escape": "off",
    "unicorn/no-useless-spread": "off",
    "unicorn/numeric-separators-style": "off",
    "unicorn/prefer-single-call": "off",
    "unicorn/prefer-structured-clone": "off",
    "effecttsgo/async-function": "off",
    "effecttsgo/catch-to-ignore": "warn",
    "effecttsgo/class-self-mismatch": "error",
    "effecttsgo/duplicate-package": "error",
    "effecttsgo/effect-fn-implicit-any": "error",
    "effecttsgo/error-payload-shadows-name": "error",
    "effecttsgo/experimental-api-usage": "error",
    "effecttsgo/extends-native-error": "error",
    "effecttsgo/flat-map-to-map": "warn",
    "effecttsgo/floating-effect": "error",
    "effecttsgo/floating-effect-in-vitest": "error",
    "effecttsgo/generic-effect-services": "error",
    "effecttsgo/global-console": "warn",
    "effecttsgo/global-date": "error",
    "effecttsgo/global-date-in-effect": "error",
    "effecttsgo/global-error-in-effect-catch": "error",
    "effecttsgo/global-error-in-effect-failure": "error",
    "effecttsgo/global-fetch": "error",
    "effecttsgo/global-fetch-in-effect": "error",
    "effecttsgo/global-random": "error",
    "effecttsgo/global-random-in-effect": "error",
    "effecttsgo/global-timers": "error",
    "effecttsgo/global-timers-in-effect": "error",
    "effecttsgo/missing-effect-context": "error",
    "effecttsgo/missing-effect-error": "error",
    "effecttsgo/missing-layer-context": "error",
    "effecttsgo/missing-return-yield-star": "error",
    "effecttsgo/missing-star-in-yield-effect-gen": "error",
    "effecttsgo/multiple-effect-provide": "warn",
    "effecttsgo/new-promise": "error",
    "effecttsgo/non-object-effect-service-type": "error",
    "effecttsgo/obsolete-match-import": "error",
    "effecttsgo/obsolete-schema-import": "error",
    "effecttsgo/outdated-api": "error",
    "effecttsgo/overridden-schema-constructor": "error",
    "effecttsgo/promise-in-effect-success": "error",
    "effecttsgo/race-first-with-sleep-to-timeout": "warn",
    "effecttsgo/run-effect-inside-effect": "error",
    "effecttsgo/schema-class-missing-brand": "error",
    "effecttsgo/schema-class-object-literal": "error",
    "effecttsgo/schema-literal-non-finite": "error",
    "effecttsgo/schema-opaque-instance-member": "error",
    "effecttsgo/try-catch-in-effect-gen": "error",
    "effecttsgo/unnecessary-fail-yieldable-error": "warn",
    "effecttsgo/unknown-in-effect-catch": "error",
    "effecttsgo/unsafe-effect-type-assertion": "error",
    "effecttsgo/unstable-api-usage": "off",
  },
});
