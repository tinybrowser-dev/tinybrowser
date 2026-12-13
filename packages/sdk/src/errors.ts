import * as Schema from "effect/Schema"

export class CdpError extends Schema.TaggedError<CdpError, { readonly brand: unique symbol }>()("CdpError", {
  code: Schema.Int,
  message: Schema.String,
  method: Schema.String,
}) {}

export class BidiTransportError extends Schema.TaggedError<BidiTransportError, { readonly brand: unique symbol }>()(
  "BidiTransportError",
  {
    message: Schema.String,
    method: Schema.String,
  },
) {}
