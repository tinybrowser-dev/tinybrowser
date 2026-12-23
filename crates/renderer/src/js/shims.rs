#![expect(
    unsafe_code,
    reason = "QuickJS cannot verify bytecode, so embedding it is an unsafe promise about build.rs"
)]

use rquickjs::CompiledScript;

macro_rules! shims {
    ($($name:ident = $file:literal;)*) => {
        $(
            // SAFETY: `build.rs` wrote this file with `Ctx::compile_script` from the same rquickjs.
            pub(super) static $name: CompiledScript = unsafe {
                CompiledScript::from_static(include_bytes!(concat!(
                    env!("OUT_DIR"),
                    "/js_shims/",
                    $file
                )))
            };
        )*
    };
}

shims! {
    WEB_APIS_SHIM = "web_bundle.qbc";
    WORKER_APIS_SHIM = "worker_bundle.qbc";
    ISOLATED_CORE_SHIM = "isolated_core_bundle.qbc";
    ISOLATED_EXTRA_SHIM = "isolated_extra_bundle.qbc";
    EXTENSION_API_SHIM = "chrome_api.qbc";
    // https://402.ecma-international.org/#sec-intl-object
    // https://searchfox.org/firefox-main/source/js/src/builtin/intl/NumberFormat.cpp#1128-1307
    // https://searchfox.org/firefox-main/source/js/src/builtin/intl/NumberFormat.cpp#1652-1689
    // https://searchfox.org/firefox-main/source/js/src/builtin/intl/DateTimeFormat.cpp#497-855
    INTL_SHIM = "intl.qbc";
    BRANDS_SHIM = "brands.qbc";
    COLLECTIONS_SHIM = "collections.qbc";
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-domparser-parsefromstring
    DOMPARSER_CTOR_SHIM = "dom_parser_ctor.qbc";
    // https://webidl.spec.whatwg.org/#interface-object
    EVENT_TARGET_CTOR_SHIM = "event_target_ctor.qbc";
    // https://dom.spec.whatwg.org/#interface-abortcontroller
    // https://dom.spec.whatwg.org/#abortsignal
    ABORT_SHIM = "abort.qbc";
    // https://webidl.spec.whatwg.org/#interface-object
    EVENT_CTOR_SHIM = "event_ctor.qbc";
    CUSTOM_EVENT_SHIM = "custom_event.qbc";
    SECURITY_POLICY_VIOLATION_EVENT_SHIM = "security_policy_violation_event.qbc";
    BRIDGE_SHIM = "bridge.qbc";
}
