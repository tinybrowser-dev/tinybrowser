import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";

interface StepSource {
  step(): unknown;
  nextDeadline(): bigint | number | null;
}

export interface StepLoopOptions {
  readonly source: StepSource;
  readonly wake: Queue.Queue<void>;
  readonly active: Effect.Effect<boolean>;
  readonly ready: () => void;
  readonly stop?: () => boolean;
}

export function deadlineDuration(
  deadline: bigint | number | null,
): Duration.Duration | null {
  if (deadline === null) return null;
  const milliseconds = Number(deadline);
  if (!Number.isFinite(milliseconds)) return null;
  return Duration.millis(Math.max(0, Math.trunc(milliseconds)));
}

export const stepLoop = (
  options: StepLoopOptions,
): Effect.Effect<void> =>
  Effect.gen(function* () {
    for (;;) {
      const active = yield* options.active;
      if (!active) {
        yield* Queue.take(options.wake);
        continue;
      }
      options.source.step();
      options.ready();
      if (options.stop?.() === true) return;
      const delay = deadlineDuration(options.source.nextDeadline());
      if (delay === null) {
        yield* Queue.take(options.wake);
      } else {
        yield* Queue.take(options.wake).pipe(
          Effect.timeoutOrElse({
            duration: delay,
            orElse: () => Effect.void,
          }),
        );
      }
    }
  });
