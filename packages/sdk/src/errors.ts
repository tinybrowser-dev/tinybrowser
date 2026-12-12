import * as Schema from "effect/Schema"

export class CdpError extends Schema.TaggedError<CdpError>()("CdpError", {
  code: Schema.Int,
  message: Schema.String,
  method: Schema.String,
}) {}

export class BidiTransportError extends Schema.TaggedError<BidiTransportError>()(
  "BidiTransportError",
  {
    message: Schema.String,
    method: Schema.String,
  },
) {}
