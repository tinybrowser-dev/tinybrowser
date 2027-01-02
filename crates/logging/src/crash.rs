#![cfg_attr(
    not(test),
    deny(
        clippy::panic,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::arithmetic_side_effects
    )
)]

#[expect(
    clippy::disallowed_methods,
    reason = "this is the one hook AGENTS.md allows: it writes the panic line synchronously"
)]
pub(crate) fn install(logger: &'static crate::Logger) {
    std::panic::set_hook(Box::new(move |info| record(logger, info)));
}

fn record(logger: &crate::Logger, info: &std::panic::PanicHookInfo<'_>) {
    let message = info
        .payload()
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
        .unwrap_or("non-string panic payload");
    let location = info.location().map_or_else(
        || "unknown location".to_owned(),
        |location| {
            format!(
                "{}:{}:{}",
                location.file(),
                location.line(),
                location.column()
            )
        },
    );
    let line = crate::format::record(
        (logger.clock)(),
        crate::Level::Error,
        "panic",
        format_args!("{location} {message}"),
    );
    logger.sink.emit_crash(crate::Level::Error, &line);
    if !rt::panics_are_contained() {
        std::process::abort();
    }
}
