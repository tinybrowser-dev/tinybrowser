import { fork, spawn } from "node:child_process";
import {
  createReadStream,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { extname, join, resolve, sep } from "node:path";

export async function startDaemon(binary, prefix, args = []) {
  const root = mkdtempSync(join(tmpdir(), prefix));
  const runtime = join(root, "run");
  const data = join(root, "data");
  mkdirSync(runtime, { recursive: true });
  mkdirSync(data, { recursive: true });

  const child = spawn(binary, ["daemon", "serve", "--profile=default", ...args], {
    env: { ...globalThis.process.env, XDG_RUNTIME_DIR: runtime, XDG_DATA_HOME: data },
    stdio: "ignore",
  });
  if (child.pid === undefined) throw new Error("daemon did not spawn");
  let spawnError;
  child.once("error", (error) => {
    spawnError = error;
  });
  const closed = new Promise((resolveClose) => child.once("close", resolveClose));

  async function stop() {
    try {
      child.kill("SIGKILL");
    } catch (error) {
      if (error.code !== "ESRCH") throw error;
    }
    if (child.exitCode === null && child.signalCode === null) {
      await Promise.race([
        closed,
        new Promise((resolveTimeout) => setTimeout(resolveTimeout, 1_000)),
      ]);
    }
    rmSync(root, { recursive: true, force: true });
  }

  const registration = join(runtime, "tinybrowser", "default", "daemon.json");
  const deadline = Date.now() + 10_000;
  try {
    while (Date.now() < deadline) {
      if (spawnError) throw spawnError;
      if (child.exitCode !== null || child.signalCode !== null) {
        throw new Error("daemon exited before registration");
      }
      try {
        const port = JSON.parse(readFileSync(registration, "utf8")).port;
        if (!Number.isInteger(port) || port < 1 || port > 65_535) {
          throw new Error(`invalid daemon port: ${port}`);
        }
        return {
          origin: `http://127.0.0.1:${port}`,
          stop,
        };
      } catch (error) {
        if (error.code !== "ENOENT" && !(error instanceof SyntaxError)) {
          throw error;
        }
        await new Promise((resolveWait) => setTimeout(resolveWait, 20));
      }
    }
    throw new Error(`daemon registration missing at ${registration}`);
  } catch (error) {
    await stop();
    throw error;
  }
}

export function parsePositiveInteger(raw, name) {
  const value = Number(raw);
  if (!Number.isInteger(value) || value < 1) throw new Error(`${name} must be a positive integer`);
  return value;
}

export function globPattern(pattern) {
  const escaped = pattern.replace(/[.+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`^${escaped.replaceAll("*", ".*")}$`);
}

export function killWorker(worker) {
  if (worker.pid === undefined) return;
  for (const target of [-worker.pid, worker.pid]) {
    try {
      process.kill(target, "SIGKILL");
    } catch (error) {
      if (error.code !== "ESRCH" && error.code !== "EPERM") {
        console.error(`cannot signal ${target}: ${error.message}`);
      }
    }
  }
}

const activeWorkers = new Set();

export function installSignalHandlers(cleanup) {
  for (const [signal, exitCode] of [["SIGINT", 130], ["SIGTERM", 143]]) {
    process.once(signal, () => {
      for (const worker of activeWorkers) killWorker(worker);
      cleanup();
      process.exit(exitCode);
    });
  }
}

export function forkWorker(workerPath, { inputVariable, input, temporaryRoot, execArgv }) {
  return fork(workerPath, [], {
    detached: true,
    env: {
      ...process.env,
      [inputVariable]: JSON.stringify(input),
      TMPDIR: temporaryRoot,
    },
    ...(execArgv === undefined ? {} : { execArgv }),
    stdio: ["ignore", "pipe", "pipe", "ipc"],
  });
}

export function superviseWorker(
  worker,
  { expectedId, timeoutMs, timeoutResult, finalize = (result) => result },
) {
  activeWorkers.add(worker);
  let stderr = "";
  worker.stderr.on("data", (chunk) => {
    stderr = (stderr + chunk).slice(-4_000);
  });
  worker.stdout.resume();
  let finished = false;
  return new Promise((resolveResult) => {
    const timer = setTimeout(() => {
      finish(timeoutResult);
    }, timeoutMs);

    function describe(message) {
      const tail = stderr.trim().replaceAll(/\s+/g, " ").slice(-500);
      return tail ? `${message} (worker stderr: ${tail})` : message;
    }

    function finish(result) {
      if (finished) return;
      finished = true;
      clearTimeout(timer);
      activeWorkers.delete(worker);
      killWorker(worker);
      resolveResult(finalize(result));
    }

    worker.once("message", (message) => {
      if (message?.type === "result" && message.result?.id === expectedId) {
        finish(message.result);
      } else {
        finish({ id: expectedId, message: describe("worker returned an invalid result"), status: "CRASH" });
      }
    });
    worker.once("error", (error) => {
      finish({ id: expectedId, message: describe(error.stack ?? String(error)), status: "CRASH" });
    });
    // https://nodejs.org/api/child_process.html#event-exit — the exit can come before the last message, the disconnect cannot.
    worker.once("exit", (code, signal) => {
      const crash = () =>
        finish({
          id: expectedId,
          message: describe(`worker exited before reporting (code=${code}, signal=${signal})`),
          status: "CRASH",
        });
      if (worker.connected) worker.once("disconnect", crash);
      else crash();
    });
  });
}

export async function runWorkers(tests, jobs, runOne) {
  const results = new Array(tests.length);
  let next = 0;
  async function worker() {
    while (next < tests.length) {
      const index = next++;
      const result = await runOne(tests[index]);
      results[index] = result;
      const detail = result.status === "PASS" ? "" : ` ${result.message ?? ""}`;
      console.log(`${result.status.padEnd(20)} ${result.id}${detail}`.trimEnd());
    }
  }
  await Promise.all(Array.from({ length: Math.min(jobs, tests.length) }, worker));
  return results;
}

export function resolveWithinRoot(root, relative) {
  const file = resolve(root, relative);
  return file === root || file.startsWith(`${root}${sep}`) ? file : null;
}

export function regularFile(path) {
  try {
    return statSync(path).isFile() ? path : null;
  } catch {
    return null;
  }
}

export function contentTypeFor(file, types) {
  return types.get(extname(file).toLowerCase()) ?? "application/octet-stream";
}

export function sendText(response, status, text) {
  response.writeHead(status, { "content-type": "text/plain" });
  response.end(text);
}

export function streamFile(response, file, type, headers = {}) {
  response.writeHead(200, { ...headers, "content-type": type });
  createReadStream(file).pipe(response);
}

export async function listenOnRandomPort(server) {
  await new Promise((resolveListen, rejectListen) => {
    server.once("error", rejectListen);
    server.listen(0, "127.0.0.1", resolveListen);
  });
  const address = server.address();
  if (address === null || typeof address === "string") throw new Error("server has no port");
  return address.port;
}

// https://websockets.spec.whatwg.org/#feedback-from-the-protocol — every message is a task of its own, but Node runs the listeners for all frames of one read in one go, so code that waits for a reply would miss the event right after it.
export function inOwnTask(listener) {
  return (event) => { setImmediate(listener, event); };
}
