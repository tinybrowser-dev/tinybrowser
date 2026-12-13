import { describe, expect, test } from "bun:test";

import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Fiber from "effect/Fiber";
import * as Queue from "effect/Queue";
import * as TestClock from "effect/testing/TestClock";

import { deadlineDuration, stepLoop } from "../src/step-loop.js";

describe("deadlineDuration", () => {
  test("ignores a missing deadline", () => {
    expect(deadlineDuration(null)).toBeNull();
  });

  test("clamps a past deadline to zero", () => {
    expect(deadlineDuration(-1n)).toEqual(deadlineDuration(0n));
  });

  test("keeps a deadline past the 2^31 ms timer range", () => {
    expect(deadlineDuration(3_000_000_000n)).toEqual(
      Duration.millis(3_000_000_000),
    );
    expect(deadlineDuration(250n)).toEqual(Duration.millis(250));
  });
});

describe("step loop", () => {
  test("steps at start and again when the clock reaches nextDeadline", async () => {
    const program = Effect.gen(function* () {
      const wake = yield* Queue.unbounded<void>();
      const ready = yield* Queue.unbounded<void>();
      let steps = 0;
      const fiber = yield* Effect.forkScoped(
        stepLoop({
          source: {
            step: () => {
              steps += 1;
              return 100n;
            },
            nextDeadline: () => 100n,
          },
          wake,
          active: Effect.succeed(true),
          ready: () => {
            Queue.offerUnsafe(ready, undefined);
          },
        }),
      );

      yield* Queue.take(ready);
      expect(steps).toBe(1);

      yield* TestClock.adjust("100 millis");
      yield* Queue.take(ready);
      expect(steps).toBe(2);

      yield* TestClock.adjust("100 millis");
      yield* Queue.take(ready);
      expect(steps).toBe(3);

      yield* Fiber.interrupt(fiber);
    });
    await Effect.runPromise(
      Effect.provide(Effect.scoped(program), TestClock.layer()),
    );
  });

  test("steps on a wake and then waits without a deadline", async () => {
    const program = Effect.gen(function* () {
      const wake = yield* Queue.unbounded<void>();
      const ready = yield* Queue.unbounded<void>();
      let steps = 0;
      const fiber = yield* Effect.forkScoped(
        stepLoop({
          source: {
            step: () => {
              steps += 1;
              return null;
            },
            nextDeadline: () => null,
          },
          wake,
          active: Effect.succeed(true),
          ready: () => {
            Queue.offerUnsafe(ready, undefined);
          },
        }),
      );

      yield* Queue.take(ready);
      expect(steps).toBe(1);

      yield* Queue.offer(wake, undefined);
      yield* Queue.take(ready);
      expect(steps).toBe(2);

      yield* TestClock.adjust("1 hour");
      yield* Queue.offer(wake, undefined);
      yield* Queue.take(ready);
      expect(steps).toBe(3);

      yield* Fiber.interrupt(fiber);
    });
    await Effect.runPromise(
      Effect.provide(Effect.scoped(program), TestClock.layer()),
    );
  });

  test("does not step while inactive and resumes on a wake", async () => {
    const program = Effect.gen(function* () {
      const wake = yield* Queue.unbounded<void>();
      const ready = yield* Queue.unbounded<void>();
      const checks = yield* Queue.unbounded<void>();
      const state = { active: false, steps: 0 };
      const fiber = yield* Effect.forkScoped(
        stepLoop({
          source: {
            step: () => {
              state.steps += 1;
              return 10n;
            },
            nextDeadline: () => 10n,
          },
          wake,
          active: Effect.sync(() => {
            Queue.offerUnsafe(checks, undefined);
            return state.active;
          }),
          ready: () => {
            Queue.offerUnsafe(ready, undefined);
          },
        }),
      );

      yield* Queue.take(checks);
      expect(state.steps).toBe(0);

      yield* Queue.offer(wake, undefined);
      yield* Queue.take(checks);
      yield* TestClock.adjust("10 millis");
      expect(state.steps).toBe(0);

      state.active = true;
      yield* Queue.offer(wake, undefined);
      yield* Queue.take(ready);
      expect(state.steps).toBe(1);

      yield* Fiber.interrupt(fiber);
    });
    await Effect.runPromise(
      Effect.provide(Effect.scoped(program), TestClock.layer()),
    );
  });
});
