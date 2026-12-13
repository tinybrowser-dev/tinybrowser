import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";

import { MAX_TIMER_DELAY_MS } from "./fetch-mapping.js";

export interface StepSource {
  step(): bigint | null;
  nextDeadline(): bigint | null;
}

export interface StepLoopOptions {
  readonly source: StepSource;
  readonly wake: Queue.Queue<void>;
  readonly active: Effect.Effect<boolean>;
  readonly ready: () => void;
}

export function deadlineDuration(
  deadline: bigint | null,
): Duration.Duration | null {
  if (deadline === null) return null;
  const milliseconds = Number(deadline);
  if (!Number.isFinite(milliseconds)) return null;
  return Duration.millis(
    Math.max(0, Math.min(Math.trunc(milliseconds), MAX_TIMER_DELAY_MS)),
  );
}

export const stepLoop = (
  options: StepLoopOptions,
): Effect.Effect<never> =>
  Effect.gen(function* () {
    for (;;) {
      const active = yield* options.active;
      if (!active) {
        yield* Queue.take(options.wake);
        continue;
      }
      options.source.step();
      options.ready();
      const delay = deadlineDuration(options.source.nextDeadline());
      if (delay === null) {
        yield* Queue.take(options.wake);
      } else {
        yield* Effect.raceFirst(
          Queue.take(options.wake),
          Effect.sleep(delay),
        );
      }
    }
  });
