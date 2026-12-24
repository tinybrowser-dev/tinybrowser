import { inOwnTask } from "../lib/test-runner.mjs";

export class BidiConnection {
  #socket;
  #nextId = 1;
  #pending = new Map();
  #listeners = new Set();
  #timeoutMs;
  closed;

  constructor(socket, timeoutMs) {
    this.#socket = socket;
    this.#timeoutMs = timeoutMs;
    this.closed = new Promise((resolve) => {
      socket.addEventListener("close", inOwnTask(() => {
        for (const { reject, timer } of this.#pending.values()) {
          clearTimeout(timer);
          reject(new Error("the BiDi connection closed"));
        }
        this.#pending.clear();
        resolve();
      }));
    });
    socket.addEventListener("message", inOwnTask((message) => {
      let parsed;
      try {
        parsed = JSON.parse(message.data);
      } catch {
        return;
      }
      if (typeof parsed.id === "number") {
        const entry = this.#pending.get(parsed.id);
        if (entry === undefined) return;
        this.#pending.delete(parsed.id);
        clearTimeout(entry.timer);
        if (parsed.error) {
          entry.reject(new Error(`${entry.method}: ${parsed.error.message ?? JSON.stringify(parsed.error)}`));
        } else {
          entry.resolve(parsed.result ?? {});
        }
        return;
      }
      for (const listener of this.#listeners) listener(parsed);
    }));
  }

  static async connect(origin, timeoutMs) {
    const url = `${origin.replace(/^http/, "ws")}/session`;
    const socket = new WebSocket(url);
    await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`no BiDi connection within ${timeoutMs} ms`)), timeoutMs);
      socket.addEventListener("open", () => {
        clearTimeout(timer);
        resolve();
      }, { once: true });
      socket.addEventListener("error", () => {
        clearTimeout(timer);
        reject(new Error(`cannot connect to ${url}`));
      }, { once: true });
    });
    return new BidiConnection(socket, timeoutMs);
  }

  listen(listener) {
    this.#listeners.add(listener);
  }

  send(method, params) {
    const id = this.#nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.#pending.delete(id);
        reject(new Error(`${method} timed out after ${this.#timeoutMs} ms`));
      }, this.#timeoutMs);
      this.#pending.set(id, { method, resolve, reject, timer });
      this.#socket.send(JSON.stringify({ id, method, params }));
    });
  }

  close() {
    this.#socket.close();
  }
}
