import { pathToFileURL } from "node:url";

import { BidiConnection } from "./bidi.mjs";
import { startDaemon } from "./daemon.mjs";
import { startTestServer } from "./server.mjs";

const RESULT = "tinybrowser:extensionTest.result";
const MESSAGE = "tinybrowser:extensionTest.message";
const LOG = "tinybrowser:extensionTest.log";
const FINISHED = "tinybrowser:extensionTest.finished";

function input() {
  const raw = process.env.TINYBROWSER_EXTENSION_TEST_INPUT;
  if (!raw) throw new Error("TINYBROWSER_EXTENSION_TEST_INPUT is not set");
  const parsed = JSON.parse(raw);
  if (typeof parsed.id !== "string" || typeof parsed.binary !== "string") {
    throw new Error("invalid extension test worker input");
  }
  return parsed;
}

function extensionPageUrl(id, path) {
  return new URL(path, `chrome-extension://${id}/`).href;
}

async function execute(worker) {
  let daemon;
  let server;
  let connection;
  const logs = [];
  const events = [];
  let failedTest = null;
  try {
    server = await startTestServer(worker.testRoot);
    daemon = await startDaemon(worker.binary, worker.resolve);
    connection = await BidiConnection.connect(daemon.origin, worker.protocolTimeout);

    let finished = false;
    let resolveResult;
    const result = new Promise((resolve) => {
      resolveResult = resolve;
    });
    const finish = (value) => {
      if (finished) return;
      finished = true;
      resolveResult(value);
    };

    connection.listen((message) => {
      if (typeof message.method !== "string" || !message.method.startsWith("tinybrowser:extensionTest.")) {
        return;
      }
      events.push({ method: message.method, params: message.params });
      if (message.method === RESULT) {
        finish({
          id: worker.id,
          message: message.params.message ?? undefined,
          status: message.params.passed ? "PASS" : "FAIL",
        });
      } else if (message.method === MESSAGE) {
        connection
          .send("tinybrowser:extensionTest.replyMessage", {
            id: message.params.id,
            response: worker.responses[message.params.message] ?? "",
          })
          .catch(() => {});
      } else if (message.method === LOG) {
        logs.push(message.params.message);
      } else if (message.method === FINISHED && message.params.passed === false) {
        failedTest ??= message.params.message ?? message.params.assertionDescription ?? null;
      }
    });
    connection.closed.then(() => {
      finish({ id: worker.id, message: "the browser connection closed", status: "CRASH" });
    });

    await connection.send("session.new", { capabilities: {} });
    await connection.send("session.subscribe", { events: ["tinybrowser:extensionTest"] });
    await connection.send("tinybrowser:extensionTest.configure", {
      ...(worker.customArg === null ? {} : { customArg: worker.customArg }),
      testServerPort: server.port,
      testDataDirectory: pathToFileURL(worker.testDataRoot).href,
    });

    const installed = await connection.send("webExtension.install", {
      extensionData: { type: "path", path: worker.extensionRoot },
    });

    if (worker.extensionUrl !== null) {
      const created = await connection.send("browsingContext.create", { type: "tab" });
      await connection.send("browsingContext.navigate", {
        context: created.context,
        url: extensionPageUrl(installed.extension, worker.extensionUrl),
        wait: "none",
      });
    }

    const timer = setTimeout(() => {
      finish({
        id: worker.id,
        message: `no chrome.test result within ${worker.timeoutMs} ms`,
        status: "TIMEOUT",
      });
    }, worker.timeoutMs);
    const outcome = await result;
    clearTimeout(timer);
    return {
      ...outcome,
      detail: failedTest,
      events: events.slice(-40),
      log: logs.slice(-20),
    };
  } catch (error) {
    const text = error instanceof Error ? error.message : String(error);
    return { id: worker.id, message: text, status: "FAIL", events, log: logs.slice(-20) };
  } finally {
    if (connection) {
      try {
        await connection.send("session.end", {});
      } catch {}
      connection.close();
    }
    if (daemon) await daemon.stop();
    if (server) await server.close();
  }
}

async function main() {
  let worker;
  try {
    worker = input();
    return await execute(worker);
  } catch (error) {
    return {
      id: worker?.id ?? "unknown",
      message: error.stack ?? String(error),
      status: "HARNESS_FAILURE",
    };
  }
}

const result = await main();
if (process.send) {
  process.send({ result, type: "result" }, () => process.exit(0));
} else {
  process.exit(1);
}
