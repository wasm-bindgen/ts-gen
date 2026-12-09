#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::literal_discriminants::{
    count, direction, flag, level, ratio, repeat, size, wide, AutoOrF64, BoolOrArrayBuffer,
    BoolOrXOrY, Feedback, KeepAlive, Neg1OrV0OrV1, Neg1OrV1, Options, Scaled,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that literal discriminants lower to Rust wasm-bindgen accepts.
#[allow(dead_code)]
fn literal_discriminants_compile(feedback: &Feedback) {
    let _: Options = Options::new(KeepAlive::N0);
    let _: Options = Options::builder(KeepAlive::N2).label("label").build();
    let _: Scaled = Scaled::new(-1.0);
    let _: Scaled = Scaled::new(0.5);

    match level() {
        KeepAlive::N0 | KeepAlive::N1 | KeepAlive::N2 => {}
    }
    match direction() {
        Neg1OrV0OrV1::Neg1 | Neg1OrV0OrV1::N0 | Neg1OrV0OrV1::N1 => {}
    }
    match feedback.value() {
        Some(Neg1OrV1::Neg1 | Neg1OrV1::N1) | None => {}
    }

    let _: f64 = ratio();
    let _: f64 = count();
    let _: f64 = wide();
    match size() {
        AutoOrF64::Auto | AutoOrF64::F64(_) => {}
    }
    match repeat() {
        BoolOrXOrY::Bool(_) | BoolOrXOrY::X | BoolOrXOrY::Y => {}
    }
    match flag() {
        BoolOrArrayBuffer::Bool(_) | BoolOrArrayBuffer::ArrayBuffer(_) => {}
    }
}
