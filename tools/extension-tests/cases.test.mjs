import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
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
    { suite: "ExampleTest", name: "Simple", dir: "alarms/count", options: {}, unsupported: null },
    {
      suite: "ExampleTest",
      name: "Options",
      dir: "webrequest",
      options: { extension_url: "test.html", custom_arg: "value" },
      unsupported: null,
    },
    {
      suite: "ExampleTest",
      name: "Components",
      dir: "components",
      options: { load_as_component: true },
      unsupported: null,
    },
  ]);
});

test("a body with C++ setup is marked unsupported instead of guessed", () => {
  const cases = parseCaseSource(`
    IN_PROC_BROWSER_TEST_F(ExampleTest, Setup) {
      ASSERT_TRUE(StartEmbeddedTestServer());
      ASSERT_TRUE(RunExtensionTest("alarms"));
    }
  `);
  assert.equal(cases.length, 1);
  assert.equal(cases[0].dir, null);
  assert.match(cases[0].unsupported, /C\+\+ body/);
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

test("the vendored corpus yields cases", () => {
  const cases = discoverCases(APITEST);
  assert.ok(cases.length > 500);
  assert.ok(cases.every((test) => test.id.includes("::")));
});
