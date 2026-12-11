import assert from "node:assert/strict";
import { dirname, join, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { discoverCases, parseCaseSource, unquoteString } from "./cases.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const APITEST = join(ROOT, "third_party/chromium-extension-tests/apitest");

test("a simple RunExtensionTest body records its directory and options", () => {
  const cases = parseCaseSource(`
    IN_PROC_BROWSER_TEST_F(ExampleTest, Simple) {
      ASSERT_TRUE(RunExtensionTest("alarms/count")) << message_;
    }
    IN_PROC_BROWSER_TEST_F(ExampleTest, Options) {
      ASSERT_TRUE(
          RunExtensionTest("webrequest", {.extension_url = "test.html",
                                           .custom_arg = "value"}))
          << message_;
    }
    IN_PROC_BROWSER_TEST_F(ExampleTest, Components) {
      ASSERT_TRUE(RunExtensionTest("components", {.load_as_component = true}));
    }
  `);
  assert.deepEqual(cases, [
    {
      suite: "ExampleTest",
      name: "Simple",
      dir: "alarms/count",
      options: {},
      unsupported: null,
      offending: null,
    },
    {
      suite: "ExampleTest",
      name: "Options",
      dir: "webrequest",
      options: { extension_url: "test.html", custom_arg: "value" },
      unsupported: null,
      offending: null,
    },
    {
      suite: "ExampleTest",
      name: "Components",
      dir: "components",
      options: { load_as_component: true },
      unsupported: null,
      offending: null,
    },
  ]);
});

test("the harness honours the setup statements it documents", () => {
  const cases = parseCaseSource(`
    IN_PROC_BROWSER_TEST_F(ExampleTest, Setup) {
      ASSERT_TRUE(StartEmbeddedTestServer());
      host_resolver()->AddRule("*", "127.0.0.1");
      ResultCatcher catcher;
      SetCustomArg("value");
      ASSERT_TRUE(RunExtensionTest("alarms"));
    }
  `);
  assert.equal(cases.length, 1);
  assert.equal(cases[0].dir, "alarms");
  assert.deepEqual(cases[0].options, {
    custom_arg: "value",
    resolve: ["*=127.0.0.1"],
  });
  assert.equal(cases[0].unsupported, null);
});

test("an unknown C++ statement is reported instead of guessed", () => {
  const cases = parseCaseSource(`
    IN_PROC_BROWSER_TEST_F(ExampleTest, Setup) {
      ASSERT_TRUE(StartEmbeddedTestServer());
      LoadExtensions();
      ASSERT_TRUE(RunExtensionTest("alarms"));
    }
  `);
  assert.equal(cases.length, 1);
  assert.equal(cases[0].dir, null);
  assert.match(cases[0].unsupported, /cannot honour/);
  assert.equal(cases[0].offending, "LoadExtensions()");
});

test("a RunExtensionTest call with a non-literal directory is unsupported", () => {
  const cases = parseCaseSource(`
    IN_PROC_BROWSER_TEST_F(ExampleTest, Name) {
      ASSERT_TRUE(RunExtensionTest(name, {}, {.allow_in_incognito = true}));
    }
  `);
  assert.equal(cases[0].dir, null);
  assert.match(cases[0].unsupported, /not a plain test directory/);
  assert.equal(
    cases[0].offending,
    'ASSERT_TRUE(RunExtensionTest(name, {}, {.allow_in_incognito = true}))',
  );
});

test("disabled tests are skipped and MAYBE aliases resolve", () => {
  const cases = parseCaseSource(`
    #define MAYBE_Count Count
    IN_PROC_BROWSER_TEST_F(ExampleTest, MAYBE_Count) {
      EXPECT_TRUE(RunExtensionTest("alarms/count"));
    }
    IN_PROC_BROWSER_TEST_F(ExampleTest, DISABLED_Count) {
      EXPECT_TRUE(RunExtensionTest("alarms/count"));
    }
  `);
  assert.deepEqual(cases.map((test) => test.name), ["Count"]);
});

test("string literals reject extra tokens", () => {
  assert.equal(unquoteString('"one" "two"'), "onetwo");
  assert.equal(unquoteString('"one" + suffix'), null);
});

test("raw strings keep their comment markers and semicolons", () => {
  const cases = parseCaseSource(`
    IN_PROC_BROWSER_TEST_F(ExampleTest, Raw) {
      constexpr char kScript[] = R"((function() {
        const url = "https://example.test/";
        run();
      })())";
      ASSERT_TRUE(RunExtensionTest("alarms"));
    }
  `);
  assert.equal(cases.length, 1);
  assert.match(cases[0].offending, /^constexpr char kScript/);
  assert.match(cases[0].unsupported, /cannot honour/);
});

test("the vendored corpus yields cases", () => {
  const cases = discoverCases(APITEST);
  assert.ok(cases.length > 500);
  assert.ok(cases.every((test) => test.id.includes("::")));
});
