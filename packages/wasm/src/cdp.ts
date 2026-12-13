import type { CdpCoreAdapter, CdpOutboundMessage } from "./protocol.js";
import { BrowserDisposedError, resourceDispose } from "./types.js";
import type { EngineProtocol, RawCdpSession } from "./types.js";

const MAX_TAB_ID = 0xffff_ffff_ffff_ffffn;
const TAB_TARGET = /^\+?[0-9]+$/;

export interface CdpAdapterHost {
  readonly engine: EngineProtocol;
  onWake(listener: () => void): () => void;
}

// https://chromedevtools.github.io/devtools-protocol/#how-do-i-access-the-browser-target
function tabId(target: string): bigint | undefined {
  if (!TAB_TARGET.test(target)) return undefined;
  const digits = target.startsWith("+") ? target.slice(1) : target;
  if (digits.length > 20) return undefined;
  const id = BigInt(target);
  return id <= MAX_TAB_ID ? id : undefined;
}

export class CdpSession {
  readonly raw: RawCdpSession;
  #disposed = false;

  constructor(raw: RawCdpSession) {
    this.raw = raw;
  }

  handleMessage(text: string): void {
    this.#assertLive();
    this.raw.handleMessage(text);
  }

  takeOutbound(): string[] {
    this.#assertLive();
    return this.raw.takeOutbound();
  }

  nextDeadline(): bigint | null {
    this.#assertLive();
    return this.raw.nextDeadline() ?? null;
  }

  step(): bigint | null {
    this.#assertLive();
    return this.raw.step() ?? null;
  }

  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    this.raw[resourceDispose]?.();
  }

  isDisposed(): boolean {
    return this.#disposed;
  }

  [Symbol.dispose](): void {
    this.dispose();
  }

  #assertLive(): void {
    if (this.#disposed) throw new BrowserDisposedError("CdpSession");
  }
}

export class CdpAdapter implements CdpCoreAdapter {
  readonly #engine: EngineProtocol;
  readonly #host: CdpAdapterHost;
  readonly #sessions = new Map<string, CdpSession>();
  #nextSession = 1;
  #disposed = false;

  constructor(host: CdpAdapterHost) {
    this.#engine = host.engine;
    this.#host = host;
  }

  openSession(target?: string): string | null {
    this.#assertLive();
    let targetTab: bigint | undefined;
    if (target !== undefined) {
      targetTab = tabId(target);
      if (targetTab === undefined) return null;
    }
    let raw: RawCdpSession;
    try {
      raw = this.#engine.createCdpSession(targetTab);
    } catch {
      return null;
    }
    const sessionId = `cdp-${this.#nextSession}`;
    this.#nextSession += 1;
    this.#sessions.set(sessionId, new CdpSession(raw));
    return sessionId;
  }

  closeSession(sessionId: string): void {
    const session = this.#sessions.get(sessionId);
    if (session === undefined) return;
    this.#sessions.delete(sessionId);
    session.dispose();
  }

  handleMessage(sessionId: string, text: string): void {
    const session = this.#sessions.get(sessionId);
    if (session === undefined) return;
    try {
      session.handleMessage(text);
    } catch {
      this.closeSession(sessionId);
    }
  }

  takeOutbound(): readonly CdpOutboundMessage[] {
    const messages: CdpOutboundMessage[] = [];
    for (const [sessionId, session] of this.#sessions) {
      for (const text of session.takeOutbound()) {
        messages.push({ sessionId, text });
      }
    }
    return messages;
  }

  nextDeadline(): number | null {
    let deadline: number | null = null;
    for (const session of this.#sessions.values()) {
      const value = session.nextDeadline();
      if (value === null) continue;
      const milliseconds = Number(value);
      if (!Number.isFinite(milliseconds)) continue;
      deadline =
        deadline === null ? milliseconds : Math.min(deadline, milliseconds);
    }
    return deadline;
  }

  step(): void {
    if (this.#disposed) return;
    this.#engine.step();
  }

  httpVersion(webSocketHost: string): unknown {
    this.#assertLive();
    return JSON.parse(this.#engine.cdpJsonVersion(webSocketHost));
  }

  httpList(webSocketHost: string): readonly unknown[] {
    this.#assertLive();
    return JSON.parse(this.#engine.cdpJsonList(webSocketHost)) as readonly unknown[];
  }

  httpProtocol(): unknown {
    this.#assertLive();
    return JSON.parse(this.#engine.cdpJsonProtocol());
  }

  onWake(listener: () => void): () => void {
    return this.#host.onWake(listener);
  }

  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    for (const sessionId of [...this.#sessions.keys()]) {
      this.closeSession(sessionId);
    }
  }

  #assertLive(): void {
    if (this.#disposed) throw new BrowserDisposedError("CdpAdapter");
  }
}
