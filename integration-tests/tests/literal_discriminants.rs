#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::literal_discriminants::{
    count, direction, feedback, flag, level, ratio, repeat, size, wide, Feedback, KeepAlive,
    Options, Scaled,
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
        level::Return::Zero | level::Return::One | level::Return::Two => {}
    }
    match direction() {
        direction::Return::NegOne | direction::Return::Zero | direction::Return::One => {}
    }
    match feedback.value() {
        Some(feedback::Value::NegOne | feedback::Value::One) | None => {}
    }

    let _: f64 = ratio();
    let _: f64 = count();
    let _: f64 = wide();
    match size() {
        size::Return::Auto | size::Return::F64(_) => {}
    }
    match repeat() {
        repeat::Return::Bool(_) | repeat::Return::X | repeat::Return::Y => {}
    }
    match flag() {
        flag::Return::Bool(_) | flag::Return::ArrayBuffer(_) => {}
    }
}
