import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { EventEmitter } from "node:events";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { superviseWorker } from "../lib/test-runner.mjs";
import { ProtocolConnection } from "./protocol.mjs";

const RUNNER = join(import.meta.dirname, "runner.mjs");
const WORKER = join(import.meta.dirname, "test/fixture-worker.mjs");

function runRunner(args, env) {
  const child = spawn(process.execPath, [RUNNER, ...args], {
    env: { ...process.env, ...env },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let output = "";
  child.stdout.on("data", (chunk) => { output += chunk; });
  child.stderr.on("data", (chunk) => { output += chunk; });
  return {
    child,
    output: () => output,
    closed: new Promise((resolveClosed) => {
      child.once("close", (code, signal) => resolveClosed({ code, signal }));
    }),
  };
}

test("runner contains hangs and crashes", async () => {
  const directory = mkdtempSync(join(tmpdir(), "tinybrowser-cdp-runner-test-"));
  try {
    const resultsFile = join(directory, "results.json");
    const started = Date.now();
    const run = runRunner([
      "--all",
      "--jobs=4",
      "--timeout=100",
      "http/access-inspected-object.js",
      "plain/injected-script-discard.js",
      "plain/runtime/runtime-evaluate-side-effect-free-onerror.js",
      "plain/sessions/runtime-evaluate.js",
    ], {
      TINYBROWSER_BINARY: "/unused",
      TINYBROWSER_CDP_RESULTS: resultsFile,
      TINYBROWSER_CDP_WORKER: WORKER,
    });
    const { code } = await run.closed;
    assert.equal(code, 1, run.output());
    assert.ok(Date.now() - started < 2_000, run.output());
    const results = JSON.parse(readFileSync(resultsFile, "utf8"));
    assert.equal(results.length, 4);
    assert.deepEqual(
      Object.fromEntries(results.map((result) => [result.id, result.status])),
      {
        "http/access-inspected-object.js": "MISSING_FIXTURE",
        "plain/injected-script-discard.js": "TIMEOUT",
        "plain/runtime/runtime-evaluate-side-effect-free-onerror.js": "PASS",
        "plain/sessions/runtime-evaluate.js": "CRASH",
      },
    );
    const missing = results.find((result) => result.id === "http/access-inspected-object.js");
    assert.match(missing.message, /fixed-port test servers/);
  } finally {
    rmSync(directory, { force: true, recursive: true });
  }
});

test("runner honours --binary and --out flags", async () => {
  const directory = mkdtempSync(join(tmpdir(), "tinybrowser-cdp-runner-flags-"));
  try {
    const resultsFile = join(directory, "nested", "flag-results.json");
    const run = runRunner([
      "--all",
      "--jobs=1",
      "--timeout=100",
      "--binary",
      "/flag-binary",
      "--out",
      resultsFile,
      "plain/runtime/runtime-evaluate-side-effect-free-onerror.js",
    ], {
      TINYBROWSER_BINARY: "/env-binary-that-must-not-win",
      TINYBROWSER_CDP_RESULTS: join(directory, "env-results.json"),
      TINYBROWSER_CDP_WORKER: WORKER,
    });
    const { code } = await run.closed;
    assert.equal(code, 0, run.output());
    const results = JSON.parse(readFileSync(resultsFile, "utf8"));
    assert.deepEqual(
      results.map((result) => [result.id, result.status]),
      [["plain/runtime/runtime-evaluate-side-effect-free-onerror.js", "PASS"]],
    );
    const missing = runRunner(["--all", "--out"], {
      TINYBROWSER_BINARY: "/unused",
      TINYBROWSER_CDP_WORKER: WORKER,
    });
    const missingClosed = await missing.closed;
    assert.notEqual(missingClosed.code, 0, missing.output());
    assert.match(missing.output(), /--out needs a value/);
  } finally {
    rmSync(directory, { force: true, recursive: true });
  }
});

test("runner kills workers on termination", async () => {
  const directory = mkdtempSync(join(tmpdir(), "tinybrowser-cdp-signal-test-"));
  try {
    const pidFile = join(directory, "worker.pid");
    const run = runRunner([
      "--all",
      "--jobs=1",
      "--timeout=10000",
      "plain/injected-script-discard.js",
    ], {
      TINYBROWSER_BINARY: "/unused",
      TINYBROWSER_CDP_FAKE_PID: pidFile,
      TINYBROWSER_CDP_RESULTS: join(directory, "results.json"),
      TINYBROWSER_CDP_WORKER: WORKER,
    });
    const deadline = Date.now() + 2_000;
    while (Date.now() < deadline) {
      try {
        readFileSync(pidFile, "utf8");
        break;
      } catch (error) {
        if (error.code !== "ENOENT") throw error;
        await new Promise((resolveWait) => setTimeout(resolveWait, 10));
      }
    }
    const workerPid = Number(readFileSync(pidFile, "utf8"));
    run.child.kill("SIGTERM");
    const { code } = await run.closed;
    assert.equal(code, 143, run.output());
    await new Promise((resolveWait) => setTimeout(resolveWait, 50));
    assert.throws(() => process.kill(workerPid, 0), { code: "ESRCH" });
  } finally {
    rmSync(directory, { force: true, recursive: true });
  }
});

function exitedWorker() {
  const stream = () => Object.assign(new EventEmitter(), { resume() {} });
  return Object.assign(new EventEmitter(), { connected: true, stderr: stream(), stdout: stream() });
}

// https://nodejs.org/api/child_process.html#event-exit
test("a result that arrives after the exit event still counts", async () => {
  const worker = exitedWorker();
  const supervised = superviseWorker(worker, { expectedId: "a", timeoutMs: 1_000 });
  worker.emit("exit", 0, null);
  worker.emit("message", { result: { id: "a", status: "PASS" }, type: "result" });
  worker.emit("disconnect");
  assert.deepEqual(await supervised, { id: "a", status: "PASS" });
});

test("a worker that exits without a result is a crash", async () => {
  const worker = exitedWorker();
  const supervised = superviseWorker(worker, { expectedId: "a", timeoutMs: 1_000 });
  worker.emit("exit", 1, null);
  worker.emit("disconnect");
  assert.equal((await supervised).status, "CRASH");
});

// https://websockets.spec.whatwg.org/#feedback-from-the-protocol
test("a test that waits for a reply sees the event right after it", async () => {
  const socket = Object.assign(new EventTarget(), { send() {}, close() {} });
  const connection = new ProtocolConnection(socket, Date.now() + 1_000);
  const receive = (message) => {
    socket.dispatchEvent(new MessageEvent("message", { data: JSON.stringify(message) }));
  };
  const reply = connection.send("Runtime.evaluate");
  setImmediate(() => {
    receive({ id: 1, result: {} });
    receive({ method: "Network.responseReceived", params: {} });
    socket.dispatchEvent(new Event("close"));
  });
  await reply;
  const seen = [];
  connection.listen((message) => seen.push(message.method));
  await connection.closed;
  assert.deepEqual(seen, ["Network.responseReceived"]);
});

test("a wait that starts late ends at the deadline of the test", async () => {
  const socket = Object.assign(new EventTarget(), { send() {}, close() {} });
  const started = Date.now();
  const connection = new ProtocolConnection(socket, started + 200);
  const early = assert.rejects(connection.send("Page.enable"), /timed out/);
  await new Promise((resolveWait) => setTimeout(resolveWait, 150));
  await assert.rejects(connection.send("Network.enable"), /timed out/);
  await early;
  assert.ok(Date.now() - started < 300);
});
