#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::literal_discriminants::{
    count, direction, flag, level, ratio, repeat, size, wide, DirectionKind, Feedback, FlagKind,
    KeepAlive, Options, RepeatKind, Scaled, SizeKind, ValueKind,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that literal discriminants lower to Rust wasm-bindgen accepts.
#[allow(dead_code)]
fn literal_discriminants_compile(feedback: &Feedback) {
    let _: Options = Options::new(KeepAlive::Zero);
    let _: Options = Options::builder(KeepAlive::Two).label("label").build();
    let _: Scaled = Scaled::new(-1.0);
    let _: Scaled = Scaled::new(0.5);

    match level() {
        KeepAlive::Zero | KeepAlive::One | KeepAlive::Two => {}
    }
    match direction() {
        DirectionKind::NegOne | DirectionKind::Zero | DirectionKind::One => {}
    }
    match feedback.value() {
        Some(ValueKind::NegOne | ValueKind::One) | None => {}
    }

    let _: f64 = ratio();
    let _: f64 = count();
    let _: f64 = wide();
    match size() {
        SizeKind::Auto | SizeKind::F64(_) => {}
    }
    match repeat() {
        RepeatKind::Bool(_) | RepeatKind::X | RepeatKind::Y => {}
    }
    match flag() {
        FlagKind::Bool(_) | FlagKind::ArrayBuffer(_) => {}
    }
}
