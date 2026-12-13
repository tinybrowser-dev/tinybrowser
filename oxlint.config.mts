import cloudflare from "@cloudflare/oxlint-config";
import { defineConfig } from "oxlint";

const testFiles = [
  "**/*.{test,spec}.{ts,tsx,mts,cts,mjs,cjs}",
  "**/__tests__/**/*.{ts,tsx,mts,cts,mjs,cjs}",
];

const testSources = ["**/test/**/*.{ts,tsx,mts,cts,mjs,cjs}"];

const replacedInSteps3And4 = [
  "packages/wasm/src/playwright.ts",
  "packages/wasm/src/driver.ts",
];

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
        // tests drive dynamic engine, page and wasm surfaces; Bun also types
        // expect().rejects as void, so the await is required but not thenable
        "typescript/await-thenable": "off",
        "typescript/no-unsafe-assignment": "off",
        "typescript/no-unsafe-call": "off",
        "typescript/no-unsafe-return": "off",
      },
    },
    {
      files: ["packages/wasm/src/instantiate.ts"],
      rules: {
        // the imports are jco's generated ImportObject, which exists only after the wasm build
        "typescript/no-explicit-any": "off",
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
        // plain JavaScript cannot annotate a catch callback as unknown
        "typescript/use-unknown-in-catch-callback-variable": "off",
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
      // removed in steps 3 and 4 of #583: playwright moves onto the SDK and
      // the driver is replaced, so fixing these hits would rewrite code that
      // is about to go away
      files: replacedInSteps3And4,
      rules: {
        "effecttsgo/extends-native-error": "off",
        "effecttsgo/global-date": "off",
        "effecttsgo/global-timers": "off",
        "effecttsgo/new-promise": "off",
        "eslint/no-empty": "off",
        "eslint/no-promise-executor-return": "off",
        "eslint/no-unused-vars": "off",
        "eslint/no-useless-assignment": "off",
        "eslint/prefer-const": "off",
        "typescript/no-unnecessary-type-assertion": "off",
        "typescript/no-unsafe-assignment": "off",
        "typescript/switch-exhaustiveness-check": "off",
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
        // the CDDL and CDP generators mirror the protocol's empty objects and
        // repeated union members
        "typescript/no-empty-object-type": "off",
        "typescript/no-duplicate-type-constituents": "off",
      },
    },
  ],
  rules: {
    // the codebase writes single-statement blocks without braces
    "eslint/curly": "off",
    // instanceof narrows error classes and protocol values
    "@nkzw/no-instanceof": "off",
    // the CLI, the build scripts and the tests log to their terminals
    "eslint/no-console": "off",
    // playwright-ax matches control characters and bytes in a page
    "eslint/no-control-regex": "off",
    // playwright-ax spells byte escapes with \x
    "unicorn/no-hex-escape": "off",
    // byte lengths, ports and protocol constants read better without separators
    "unicorn/numeric-separators-style": "off",
    // the collections are copied before the loop mutates them
    "unicorn/no-useless-spread": "off",
    // the storage tests round-trip through JSON on purpose
    "unicorn/prefer-structured-clone": "off",
    // the codebase writes Array<T> and ReadonlyArray<T>
    "typescript/array-type": "off",
    // Effect modules are imported as namespaces
    "import/no-namespace": "off",
    // import type stays a separate statement, matching the existing files
    "import/consistent-type-specifier-style": "off",
    // protocol payloads are Record<string, unknown> and read back with Reflect
    "quality/no-unsafe-dictionary-type": "off",
    "quality/no-reflect-get": "off",
    // the mock engine dispatches the WebDriver and CDP surfaces dynamically
    "quality/no-reflect-apply": "off",
    // protocol adapters hand `unknown` payloads to the caller by design
    "quality/no-unknown-returns": "off",
    // tests narrow values that cross the engine and page boundary
    "quality/no-chained-type-assertions": "off",
    // conditional spreads are how option objects are built here
    "quality/no-conditional-empty-object-spread": "off",
    // Effect type arguments use {} for an empty payload
    "typescript/no-empty-object-type": "off",
    // tests narrow values that cross the engine and page boundary
    "typescript/no-unsafe-type-assertion": "off",
    // the Effect rules and severities mirror tsconfig.effect.json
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
    // effect/http and effect/socket are marked unstable by Effect
    "effecttsgo/unstable-api-usage": "off",
  },
});
