import { assert, choice, expect, host, test, type Choice } from "@anomaly/tear/mbt";

import { HostBridge } from "../../src/host-bridge.js";
import type {
  FetchOutcome,
  FetchRequest,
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

const OK: FetchOutcome = {
  tag: "ok",
  val: { status: 200, http2: false, headers: [], body: new Uint8Array(0) },
};
const FAIL: FetchOutcome = { tag: "err", val: "connect" };

class RecordingEngine implements RawBrowser {
  readonly deliveries: Array<{ id: number; tag: string }> = [];

  completeFetch(id: bigint, outcome: FetchOutcome): boolean {
    this.deliveries.push({ id: Number(id), tag: outcome.tag });
    return true;
  }

  createUserContext(_options: RawUserContextOptions): RawUserContext {
    throw new Error("the tear fetch model does not create user contexts");
  }

  createCdpSession(_targetTab?: bigint): RawCdpSession {
    throw new Error("the tear fetch model does not create CDP sessions");
  }

  createWebdriverCore(_wsBaseUrl?: string): RawWebDriverCore {
    throw new Error("the tear fetch model does not create WebDriver cores");
  }

  installExtension(
    _source: RawExtensionSource,
    _grant: RawExtensionGrant,
  ): string {
    throw new Error("the tear fetch model does not install extensions");
  }

  uninstallExtension(_id: string): void {
    throw new Error("the tear fetch model does not uninstall extensions");
  }

  extensions(): RawInstalledExtension[] {
    return [];
  }

  triggerExtensionAction(_id: string, _tab: bigint): RawTab | undefined {
    throw new Error("the tear fetch model does not trigger extension actions");
  }

  extensionActionView(_id: string, _tab?: bigint): RawExtensionAction {
    throw new Error("the tear fetch model does not read extension actions");
  }

  registerFont(_data: Uint8Array): number {
    throw new Error("the tear fetch model does not register fonts");
  }

  completeFileRead(_id: bigint, _outcome: unknown): boolean {
    throw new Error("the tear fetch model does not read files");
  }

  completeExtensionRead(_id: bigint, _outcome: unknown): boolean {
    throw new Error("the tear fetch model does not read an extension");
  }

  completeWebsocket(_id: bigint, _outcome: WebsocketOutcome): boolean {
    throw new Error("the tear fetch model does not open websockets");
  }

  receiveWebsocket(_id: bigint, _message: WebsocketMessage): boolean {
    throw new Error("the tear fetch model does not open websockets");
  }

  closedWebsocket(
    _id: bigint,
    _clean: boolean,
    _code: number,
    _reason: string,
  ): boolean {
    throw new Error("the tear fetch model does not open websockets");
  }

  step(): bigint | undefined {
    throw new Error("the tear fetch model drives no engine step");
  }

  cdpJsonVersion(_wsHost: string): string {
    throw new Error("the tear fetch model exposes no CDP");
  }

  cdpJsonList(_wsHost: string): string {
    throw new Error("the tear fetch model exposes no CDP");
  }

  cdpJsonProtocol(): string {
    throw new Error("the tear fetch model exposes no CDP");
  }
}

interface Exchange {
  resolved: boolean;
  resolve(outcome: FetchOutcome): void;
  reject(error: Error): void;
}

interface BridgeApp {
  readonly bridge: HostBridge;
  readonly engine: RecordingEngine;
  readonly exchanges: Map<number, Exchange>;
  readonly wakes: number[];
  readonly errors: unknown[];
}

function openBridge(): BridgeApp {
  const engine = new RecordingEngine();
  const exchanges = new Map<number, Exchange>();
  const wakes: number[] = [];
  const errors: unknown[] = [];
  const bridge = new HostBridge({
    webSocket: () => {
      throw new Error("the tear fetch model starts no websockets");
    },
    exchange: (request: FetchRequest): Promise<FetchOutcome> =>
      new Promise<FetchOutcome>((resolve, reject) => {
        const id = Number(request.id);
        exchanges.set(id, {
          resolved: false,
          resolve: (outcome) => {
            const entry = exchanges.get(id);
            if (entry === undefined || entry.resolved) return;
            entry.resolved = true;
            resolve(outcome);
          },
          reject: (error) => {
            const entry = exchanges.get(id);
            if (entry === undefined || entry.resolved) return;
            entry.resolved = true;
            reject(error);
          },
        });
      }),
    cancelExchange: (requestId) => {
      exchanges
        .get(Number(requestId))
        ?.reject(new Error("the model interrupted the exchange"));
    },
    readFiles: () => Promise.reject(new Error("the tear fetch model reads no files")),
    readExtension: () =>
      Promise.reject(new Error("the tear fetch model reads no extensions")),
    onLoopWake: () => {},
    onWake: (owner) => {
      wakes.push(Number(owner));
    },
    onError: (error) => {
      errors.push(error);
    },
  });
  bridge.bind(engine);
  return { bridge, engine, exchanges, wakes, errors };
}

type ChoiceAct =
  | { op: "start"; owner: number }
  | { op: "settle"; id: number; tag: "ok" | "err" }
  | { op: "cancel"; id: number }
  | { op: "cancelOwner"; owner: number };

type Act =
  | { op: "start"; id: number; owner: number }
  | { op: "settle"; id: number; tag: "ok" | "err" }
  | { op: "cancel"; id: number }
  | { op: "cancelOwner"; owner: number };

type Reply = { accepted: boolean };

function asReply(value: unknown): Reply {
  if (typeof value !== "object" || value === null) {
    throw new Error("the bridge host returned no reply");
  }
  const accepted: unknown = Reflect.get(value, "accepted");
  if (typeof accepted !== "boolean") {
    throw new Error("the bridge host replied without accepted");
  }
  return { accepted };
}

interface FetchRecord {
  owner: number;
  phase: "pending" | "resolved" | "cancelled";
  resolvedAt: number;
}

interface State {
  nextId: number;
  fetches: Record<string, FetchRecord>;
}

interface Snap {
  deliveries: Array<{ id: number; tag: string }>;
  wakes: number[];
  errors: number;
  inFlightCount: number;
  inFlight: number[];
}

function cancelRecord(record: FetchRecord, step: number): void {
  if (record.phase === "pending") {
    record.phase = "cancelled";
  } else if (record.phase === "resolved" && record.resolvedAt === step) {
    record.phase = "cancelled";
  }
}

const bridge = host<BridgeApp, Act, Reply, Snap>({
  open: () => openBridge(),
  act: (app, action) => {
    switch (action.op) {
      case "start": {
        const accepted = app.bridge.startFetch({
          id: BigInt(action.id),
          owner: BigInt(action.owner),
          method: "GET",
          url: "https://example.com/",
          headers: [],
          maxBodyBytes: 1_000_000n,
        });
        return { accepted };
      }
      case "settle": {
        const exchange = app.exchanges.get(action.id);
        if (exchange === undefined || exchange.resolved) return { accepted: false };
        exchange.resolve(action.tag === "ok" ? OK : FAIL);
        return { accepted: true };
      }
      case "cancel":
        app.bridge.cancelFetch(BigInt(action.id));
        return { accepted: true };
      case "cancelOwner":
        app.bridge.cancelOwner(BigInt(action.owner));
        return { accepted: true };
    }
  },
  observe: (app) => ({
    deliveries: app.engine.deliveries.map((entry) => ({ ...entry })),
    wakes: [...app.wakes],
    errors: app.errors.length,
    inFlightCount: app.bridge.inFlightCount,
    inFlight: OWNERS.map((owner) => app.bridge.inFlightFor(BigInt(owner))),
  }),
});

export default test<ChoiceAct, State, { bridge: typeof bridge }>({
  id: "wasm-fetch-bridge",
  description:
    "HostBridge settles every started fetch exactly once, drops a completion that races a cancel, wakes the settled owner, returns its in-flight bookkeeping to empty, and never errors on a legal sequence",
  maxSteps: 12,
  concurrency: 2,
  hosts: { bridge },
  state: () => ({ nextId: 1, fetches: {} }),
  choices(w): Choice<ChoiceAct>[] {
    const out: Choice<ChoiceAct>[] = [
      choice<ChoiceAct>({ op: "start", owner: OWNERS[0] }, 3),
      choice<ChoiceAct>({ op: "start", owner: OWNERS[1] }, 3),
    ];
    for (const [key, record] of Object.entries(w.state.fetches)) {
      const id = Number(key);
      if (record.phase === "pending") {
        out.push(
          choice<ChoiceAct>({ op: "settle", id, tag: "ok" }, 3),
          choice<ChoiceAct>({ op: "settle", id, tag: "err" }, 2),
          choice<ChoiceAct>({ op: "cancel", id }, 1),
        );
      }
    }
    out.push(
      choice<ChoiceAct>({ op: "cancelOwner", owner: OWNERS[0] }, 1),
      choice<ChoiceAct>({ op: "cancelOwner", owner: OWNERS[1] }, 1),
    );
    return out;
  },
  act(w, action) {
    if (action.op === "start") {
      const id = w.state.nextId;
      w.state.nextId = id + 1;
      w.state.fetches[String(id)] = {
        owner: action.owner,
        phase: "pending",
        resolvedAt: -1,
      };
      w.hosts.bridge.send({ op: "start", id, owner: action.owner });
      return;
    }
    for (const [key, record] of Object.entries(w.state.fetches)) {
      const id = Number(key);
      if (action.op === "cancel" && action.id === id) {
        cancelRecord(record, w.step);
      } else if (action.op === "cancelOwner" && action.owner === record.owner) {
        cancelRecord(record, w.step);
      } else if (
        action.op === "settle" &&
        action.id === id &&
        record.phase === "pending"
      ) {
        record.phase = "resolved";
        record.resolvedAt = w.step;
      }
    }
    w.hosts.bridge.send(action);
  },
  reply(w, sent, value) {
    const reply = asReply(value);
    if (sent.action.op === "start") {
      assert(reply.accepted, "start-accepted", "the bridge refused a fresh fetch");
    }
  },
  check(w) {
    const app = w.apps.bridge;
    const fetches = w.state.fetches;
    const pending = Object.values(fetches).filter(
      (record) => record.phase === "pending",
    );
    expect(app.bridge.inFlightCount, "in-flight-count").toEqual(pending.length);
    for (const owner of OWNERS) {
      const expected = pending.filter((record) => record.owner === owner).length;
      expect(
        app.bridge.inFlightFor(BigInt(owner)),
        `in-flight-owner-${owner}`,
      ).toEqual(expected);
    }
    for (const [key, record] of Object.entries(fetches)) {
      const id = Number(key);
      const deliveries = app.engine.deliveries.filter((entry) => entry.id === id);
      if (record.phase === "resolved") {
        expect(deliveries.length, `settled-once-${id}`).toEqual(1);
      } else {
        expect(deliveries.length, `unsettled-silent-${id}`).toEqual(0);
      }
    }
    for (const owner of OWNERS) {
      const ownerWakes = app.wakes.filter((value) => value === owner).length;
      const delivered = app.engine.deliveries.filter(
        (entry) => fetches[String(entry.id)]?.owner === owner,
      ).length;
      expect(ownerWakes, `wake-per-settle-${owner}`).toEqual(delivered);
    }
    expect(app.errors.length, "no-error").toEqual(0);
  },
});
