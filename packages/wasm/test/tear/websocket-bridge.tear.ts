import { assert, choice, expect, host, test, type Choice } from "@anomaly/tear/mbt";

import type {
  FetchOutcome,
  RawBrowser,
  RawCdpSession,
  RawExtensionAction,
  RawExtensionGrant,
  RawExtensionSource,
  RawInstalledExtension,
  RawTab,
  RawUserContext,
  RawUserContextOptions,
  RawWebDriverCore,
  WebsocketMessage,
  WebsocketOutcome,
} from "../../src/types.js";

const OWNERS = [0, 1] as const;

type SocketEvent =
  | { kind: "open"; id: number; tag: "ok" | "err"; accepted: boolean }
  | { kind: "message"; id: number; accepted: boolean }
  | { kind: "close"; id: number; accepted: boolean };

class RecordingEngine implements RawBrowser {
  readonly events: SocketEvent[] = [];
  readonly open = new Set<number>();

  completeWebsocket(id: bigint, outcome: WebsocketOutcome): boolean {
    const key = Number(id);
    const accepted = !this.open.has(key);
    this.events.push({ kind: "open", id: key, tag: outcome.tag, accepted });
    if (accepted && outcome.tag === "ok") this.open.add(key);
    return accepted;
  }

  receiveWebsocket(id: bigint, _message: WebsocketMessage): boolean {
    const accepted = this.open.has(Number(id));
    this.events.push({ kind: "message", id: Number(id), accepted });
    return accepted;
  }

  closedWebsocket(
    id: bigint,
    _clean: boolean,
    _code: number,
    _reason: string,
  ): boolean {
    const accepted = this.open.delete(Number(id));
    this.events.push({ kind: "close", id: Number(id), accepted });
    return accepted;
  }

  createUserContext(_options: RawUserContextOptions): RawUserContext {
    throw new Error("the tear socket model does not create user contexts");
  }

  createCdpSession(_targetTab?: bigint): RawCdpSession {
    throw new Error("the tear socket model does not create CDP sessions");
  }

  createWebdriverCore(_wsBaseUrl?: string): RawWebDriverCore {
    throw new Error("the tear socket model does not create WebDriver cores");
  }

  installExtension(
    _source: RawExtensionSource,
    _grant: RawExtensionGrant,
  ): string {
    throw new Error("the tear socket model does not install extensions");
  }

  uninstallExtension(_id: string): void {
    throw new Error("the tear socket model does not uninstall extensions");
  }

  extensions(): RawInstalledExtension[] {
    return [];
  }

  triggerExtensionAction(_id: string, _tab: bigint): RawTab | undefined {
    throw new Error("the tear socket model does not trigger extension actions");
  }

  extensionActionView(_id: string, _tab?: bigint): RawExtensionAction {
    throw new Error("the tear socket model does not read extension actions");
  }

  registerFont(_data: Uint8Array): number {
    throw new Error("the tear socket model does not register fonts");
  }

  completeFileRead(_id: bigint, _outcome: unknown): boolean {
    throw new Error("the tear socket model does not read files");
  }

  completeExtensionRead(_id: bigint, _outcome: unknown): boolean {
    throw new Error("the tear socket model does not read an extension");
  }

  completeFetch(_id: bigint, _outcome: FetchOutcome): boolean {
    throw new Error("the tear socket model does not fetch");
  }

  step(): bigint | undefined {
    throw new Error("the tear socket model drives no engine step");
  }

  cdpJsonVersion(_wsHost: string): string {
    throw new Error("the tear socket model exposes no CDP");
  }

  cdpJsonList(_wsHost: string): string {
    throw new Error("the tear socket model exposes no CDP");
  }

  cdpJsonProtocol(): string {
    throw new Error("the tear socket model exposes no CDP");
  }
}

type Listener = (event: unknown) => void;

class FakeSocket {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;

  readyState: number = FakeSocket.CONNECTING;
  protocol = "";
  extensions = "";
  binaryType = "blob";
  readonly sent: Array<string | ArrayBuffer> = [];
  readonly #listeners = new Map<string, Listener[]>();

  constructor(url: string) {
    const id = socketIdFromUrl(url);
    if (id === undefined) throw new Error(`the tear socket model got ${url}`);
    sockets?.set(id, this);
  }

  addEventListener(type: string, listener: Listener): void {
    const listeners = this.#listeners.get(type) ?? [];
    listeners.push(listener);
    this.#listeners.set(type, listeners);
  }

  send(data: string | ArrayBuffer): void {
    if (this.readyState !== FakeSocket.OPEN) {
      throw new Error("the tear socket model sent on a socket that is not open");
    }
    this.sent.push(data);
  }

  close(_code?: number, _reason?: string): void {
    if (this.readyState === FakeSocket.CLOSED) return;
    this.readyState = FakeSocket.CLOSING;
  }

  fire(type: string, event: unknown): void {
    for (const listener of this.#listeners.get(type) ?? []) listener(event);
  }
}

let sockets: Map<number, FakeSocket> | undefined;

function socketIdFromUrl(url: string): number | undefined {
  const match = /\/socket\/(\d+)$/.exec(url);
  return match === null ? undefined : Number(match[1]);
}

Object.defineProperty(globalThis, "WebSocket", {
  value: FakeSocket,
  configurable: true,
  writable: true,
});

const { HostBridge } = await import("../../src/host-bridge.js");

interface SocketApp {
  nextId: number;
  readonly bridge: InstanceType<typeof HostBridge>;
  readonly engine: RecordingEngine;
  readonly sockets: Map<number, FakeSocket>;
  readonly wakes: number[];
  readonly errors: unknown[];
}

function openBridge(): SocketApp {
  const engine = new RecordingEngine();
  const registry = new Map<number, FakeSocket>();
  const wakes: number[] = [];
  const errors: unknown[] = [];
  sockets = registry;
  const bridge = new HostBridge({
    exchange: () => {
      throw new Error("the tear socket model starts no fetches");
    },
    webSocket: (url) => new FakeSocket(url) as unknown as WebSocket,
    cancelExchange: () => undefined,
    readFiles: () => Promise.reject(new Error("the tear socket model reads no files")),
    readExtension: () =>
      Promise.reject(new Error("the tear socket model reads no extensions")),
    onLoopWake: () => {},
    onWake: (owner) => {
      wakes.push(Number(owner));
    },
    onError: (error) => {
      errors.push(error);
    },
  });
  bridge.bind(engine);
  return { nextId: 1, bridge, engine, sockets: registry, wakes, errors };
}

type ChoiceAct =
  | { op: "start"; owner: number; bad: boolean }
  | { op: "open"; id: number }
  | { op: "message"; id: number; tag: "text" | "binary" }
  | { op: "error"; id: number }
  | { op: "send"; id: number; tag: "text" | "binary" }
  | { op: "close"; id: number }
  | { op: "closeEvent"; id: number; clean: boolean }
  | { op: "cancelOwner"; owner: number };

type Act =
  | { op: "start"; id: number; owner: number; bad: boolean }
  | Exclude<ChoiceAct, { op: "start" }>;

type Reply = { accepted: boolean };

function asReply(value: unknown): Reply {
  if (typeof value !== "object" || value === null) {
    throw new Error("the socket host returned no reply");
  }
  const accepted: unknown = Reflect.get(value, "accepted");
  if (typeof accepted !== "boolean") {
    throw new Error("the socket host replied without accepted");
  }
  return { accepted };
}

const bridge = host<SocketApp, Act, Reply, { events: SocketEvent[]; wakes: number[]; errors: number }>({
  open: () => openBridge(),
  act: (app, action) => {
    switch (action.op) {
      case "start": {
        const prefix = action.bad ? "wss://example.test/bad" : "wss://example.test/socket";
        const accepted = app.bridge.startWebsocket({
          id: BigInt(action.id),
          owner: BigInt(action.owner),
          url: `${prefix}/${action.id}`,
          origin: "https://example.test",
          protocols: [],
        });
        return { accepted };
      }
      case "open": {
        const socket = app.sockets.get(action.id);
        if (socket !== undefined && socket.readyState === FakeSocket.CONNECTING) {
          socket.readyState = FakeSocket.OPEN;
          socket.fire("open", {});
        }
        return { accepted: socket !== undefined };
      }
      case "message": {
        const socket = app.sockets.get(action.id);
        if (socket !== undefined && socket.readyState === FakeSocket.OPEN) {
          socket.fire("message", {
            data: action.tag === "text" ? "hello" : new Uint8Array([1, 2]).buffer,
          });
        }
        return { accepted: socket !== undefined };
      }
      case "error": {
        const socket = app.sockets.get(action.id);
        if (socket !== undefined && socket.readyState === FakeSocket.CONNECTING) {
          socket.fire("error", {});
          socket.readyState = FakeSocket.CLOSING;
        }
        return { accepted: socket !== undefined };
      }
      case "send": {
        if (action.tag === "text") {
          return {
            accepted: app.bridge.sendWebsocket(BigInt(action.id), {
              tag: "text",
              val: "out",
            }),
          };
        }
        return {
          accepted: app.bridge.sendWebsocket(BigInt(action.id), {
            tag: "binary",
            val: new Uint8Array([3]),
          }),
        };
      }
      case "close":
        app.bridge.closeWebsocket(BigInt(action.id), 1000, "done");
        return { accepted: true };
      case "closeEvent": {
        const socket = app.sockets.get(action.id);
        if (socket !== undefined && socket.readyState !== FakeSocket.CLOSED) {
          socket.readyState = FakeSocket.CLOSED;
          socket.fire("close", {
            wasClean: action.clean,
            code: action.clean ? 1000 : 1006,
            reason: action.clean ? "done" : "",
          });
        }
        return { accepted: socket !== undefined };
      }
      case "cancelOwner":
        app.bridge.cancelOwner(BigInt(action.owner));
        return { accepted: true };
    }
  },
  observe: (app) => ({
    events: app.engine.events.map((entry) => ({ ...entry })),
    wakes: [...app.wakes],
    errors: app.errors.length,
  }),
});

interface SocketRecord {
  owner: number;
  handshake: "none" | "ok" | "error";
  phase: "connecting" | "open" | "closing" | "closed" | "failed";
  sent: number;
}

interface State {
  nextId: number;
  sockets: Record<string, SocketRecord>;
}

export default test<ChoiceAct, State, { bridge: typeof bridge }>({
  id: "wasm-socket-bridge",
  description:
    "HostBridge settles each websocket handshake once, keeps every event on the engine's live socket, and wakes the owner for every event it delivers",
  maxSteps: 12,
  concurrency: 2,
  hosts: { bridge },
  state: () => ({ nextId: 1, sockets: {} }),
  choices(w): Choice<ChoiceAct>[] {
    const out: Choice<ChoiceAct>[] = [
      choice<ChoiceAct>({ op: "start", owner: OWNERS[0], bad: false }, 3),
      choice<ChoiceAct>({ op: "start", owner: OWNERS[1], bad: false }, 3),
      choice<ChoiceAct>({ op: "start", owner: OWNERS[0], bad: true }, 1),
      choice<ChoiceAct>({ op: "cancelOwner", owner: OWNERS[0] }, 1),
      choice<ChoiceAct>({ op: "cancelOwner", owner: OWNERS[1] }, 1),
    ];
    for (const [key, record] of Object.entries(w.state.sockets)) {
      const id = Number(key);
      if (record.phase === "connecting") {
        out.push(
          choice<ChoiceAct>({ op: "open", id }, 3),
          choice<ChoiceAct>({ op: "error", id }, 1),
          choice<ChoiceAct>({ op: "close", id }, 1),
          choice<ChoiceAct>({ op: "closeEvent", id, clean: false }, 1),
        );
      } else if (record.phase === "open") {
        out.push(
          choice<ChoiceAct>({ op: "message", id, tag: "text" }, 3),
          choice<ChoiceAct>({ op: "message", id, tag: "binary" }, 1),
          choice<ChoiceAct>({ op: "send", id, tag: "text" }, 2),
          choice<ChoiceAct>({ op: "send", id, tag: "binary" }, 1),
          choice<ChoiceAct>({ op: "close", id }, 1),
          choice<ChoiceAct>({ op: "closeEvent", id, clean: true }, 1),
        );
      } else if (record.phase === "closing") {
        out.push(choice<ChoiceAct>({ op: "closeEvent", id, clean: true }, 2));
      } else if (record.phase === "failed") {
        out.push(choice<ChoiceAct>({ op: "closeEvent", id, clean: false }, 1));
      }
    }
    return out;
  },
  act(w, action) {
    if (action.op === "start") {
      const id = w.state.nextId;
      w.state.nextId = id + 1;
      w.state.sockets[String(id)] = {
        owner: action.owner,
        handshake: action.bad ? "error" : "none",
        phase: action.bad ? "failed" : "connecting",
        sent: 0,
      };
      w.hosts.bridge.send({ op: "start", id, owner: action.owner, bad: action.bad });
      return;
    }
    if (action.op === "cancelOwner") {
      for (const socket of Object.values(w.state.sockets)) {
        if (
          socket.owner === action.owner &&
          (socket.phase === "connecting" || socket.phase === "open")
        ) {
          socket.phase = "closing";
        }
      }
      w.hosts.bridge.send(action);
      return;
    }
    const record = w.state.sockets[String(action.id)];
    assert(record !== undefined, "known-socket", `no socket ${action.id}`);
    switch (action.op) {
      case "open":
        if (record.phase === "connecting") {
          record.handshake = "ok";
          record.phase = "open";
        }
        break;
      case "error":
        if (record.phase === "connecting") {
          record.handshake = "error";
          record.phase = "failed";
        }
        break;
      case "close":
        if (record.phase === "connecting" || record.phase === "open") {
          record.phase = "closing";
        }
        break;
      case "closeEvent":
        if (record.phase !== "closed") record.phase = "closed";
        break;
      case "message":
        break;
      case "send":
        if (record.phase === "open") record.sent += 1;
        break;
    }
    w.hosts.bridge.send(action);
  },
  reply(w, sent, value) {
    const reply = asReply(value);
    if (sent.action.op === "start") {
      assert(reply.accepted, "start-accepted", "the bridge refused a fresh socket");
    }
  },
  check(w) {
    const app = w.apps.bridge;
    const records = w.state.sockets;
    for (const [key, record] of Object.entries(records)) {
      const id = Number(key);
      const handshakes = app.engine.events.filter(
        (event) => event.kind === "open" && event.id === id && event.accepted,
      );
      const closes = app.engine.events.filter(
        (event) => event.kind === "close" && event.id === id && event.accepted,
      );
      if (record.handshake === "none") {
        expect(handshakes.length, `no-handshake-${id}`).toEqual(0);
      } else {
        expect(handshakes.length, `one-handshake-${id}`).toEqual(1);
      }
      if (record.handshake === "ok" && record.phase === "closed") {
        expect(closes.length, `one-close-${id}`).toEqual(1);
      } else {
        expect(closes.length, `no-close-${id}`).toEqual(0);
      }
      expect(
        app.sockets.get(id)?.sent.length ?? 0,
        `sent-only-open-${id}`,
      ).toEqual(record.sent);
    }
    for (const owner of OWNERS) {
      const delivered = app.engine.events.filter(
        (event) => event.accepted && records[String(event.id)]?.owner === owner,
      ).length;
      const ownerWakes = app.wakes.filter((value) => value === owner).length;
      expect(ownerWakes, `wake-per-event-${owner}`).toEqual(delivered);
    }
    expect(app.errors.length, "no-error").toEqual(0);
  },
});

