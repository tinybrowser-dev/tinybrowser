//! <https://tc39.es/ecma262/#sec-local-time-zone-adjustment>

use rquickjs_core::{Context, Runtime};

#[test]
fn time_zone_offset_handler_drives_date_local_time() {
    let rt = Runtime::new().unwrap();
    rt.set_time_zone_offset_handler(Some(Box::new(|_time_ms| 7 * 3600)));
    let ctx = Context::full(&rt).unwrap();
    ctx.with(|ctx| {
        assert_eq!(
            ctx.eval::<i32, _>("new Date(0).getTimezoneOffset()")
                .unwrap(),
            -420
        );
        assert_eq!(
            ctx.eval::<String, _>("new Date(0).toString()").unwrap(),
            "Thu Jan 01 1970 07:00:00 GMT+0700"
        );
    });
}

#[test]
fn time_zone_offset_handler_is_per_instant() {
    let rt = Runtime::new().unwrap();
    rt.set_time_zone_offset_handler(Some(Box::new(
        |time_ms| {
            if time_ms < 1_000 {
                0
            } else {
                3_600
            }
        },
    )));
    let ctx = Context::full(&rt).unwrap();
    ctx.with(|ctx| {
        assert_eq!(
            ctx.eval::<i32, _>("new Date(0).getTimezoneOffset()")
                .unwrap(),
            0
        );
        assert_eq!(
            ctx.eval::<i32, _>("new Date(2000).getTimezoneOffset()")
                .unwrap(),
            -60
        );
    });
}
