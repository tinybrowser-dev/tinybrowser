import { pathToFileURL } from "node:url";

import { ProtocolConnection } from "../cdp-tests/protocol.mjs";
import { startDaemon } from "./daemon.mjs";
import { startTestServer } from "./server.mjs";

function input() {
  const raw = process.env.TINYBROWSER_EXTENSION_TEST_INPUT;
  if (!raw) throw new Error("TINYBROWSER_EXTENSION_TEST_INPUT is not set");
  const parsed = JSON.parse(raw);
  if (typeof parsed.id !== "string" || typeof parsed.binary !== "string") {
    throw new Error("invalid extension test worker input");
  }
  return parsed;
}

async function browserWebSocket(origin) {
  const response = await fetch(`${origin}/json/version`);
  if (!response.ok) throw new Error(`CDP discovery returned ${response.status}`);
  const body = await response.json();
  if (typeof body.webSocketDebuggerUrl !== "string") {
    throw new Error("CDP discovery omitted webSocketDebuggerUrl");
  }
  return body.webSocketDebuggerUrl;
}

function command(message, method) {
  if (message.error) {
    throw new Error(`${method}: ${JSON.stringify(message.error)}`);
  }
  return message.result;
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
  try {
    server = await startTestServer(worker.testRoot);
    daemon = await startDaemon(worker.binary);
    connection = await ProtocolConnection.connect(
      await browserWebSocket(daemon.origin),
      worker.protocolTimeout,
    );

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
      if (message.method?.startsWith("Tinybrowser.test") !== true) return;
      events.push({ method: message.method, params: message.params });
      if (message.method === "Tinybrowser.testResult") {
        finish({
          id: worker.id,
          message: message.params.message ?? undefined,
          status: message.params.passed ? "PASS" : "FAIL",
        });
      } else if (message.method === "Tinybrowser.testMessage") {
        connection
          .send("Tinybrowser.replyExtensionTestMessage", {
            id: message.params.id,
            response: worker.responses[message.params.message] ?? "",
          })
          .catch(() => {});
      } else if (message.method === "Tinybrowser.testLog") {
        logs.push(message.params.message);
      }
    });
    connection.closed.then(() => {
      finish({ id: worker.id, message: "the browser connection closed", status: "CRASH" });
    });

    command(
      await connection.send("Tinybrowser.configureExtensionTest", {
        ...(worker.customArg === null ? {} : { customArg: worker.customArg }),
        testServerPort: server.port,
        testDataDirectory: pathToFileURL(worker.testDataRoot).href,
      }),
      "Tinybrowser.configureExtensionTest",
    );

    const installed = command(
      await connection.send("Tinybrowser.installExtension", {
        source: { type: "path", path: worker.extensionRoot },
        grant: { type: "declared" },
        lifetime: "session",
      }),
      "Tinybrowser.installExtension",
    );

    if (worker.extensionUrl !== null) {
      command(
        await connection.send("Target.createTarget", {
          url: extensionPageUrl(installed.id, worker.extensionUrl),
        }),
        "Target.createTarget",
      );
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
    return { ...outcome, events: events.slice(-40), log: logs.slice(-20) };
  } catch (error) {
    const text = error instanceof Error ? error.message : String(error);
    return { id: worker.id, message: text, status: "FAIL", events, log: logs.slice(-20) };
  } finally {
    if (connection) {
      try {
        await connection.drain();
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
