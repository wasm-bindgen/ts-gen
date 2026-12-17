#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::literal_discriminants::{
    count, direction, flag, level, ratio, repeat, size, wide, CountResult, DirectionResult,
    Feedback, FeedbackValue, FlagResult, KeepAlive, LevelResult, Options, RepeatResult, Scaled,
    SizeResult,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that literal discriminants lower to Rust wasm-bindgen accepts.
#[allow(dead_code)]
fn literal_discriminants_compile(feedback: &Feedback) {
    let _: Options = Options::new(KeepAlive::_0);
    let _: Options = Options::builder(KeepAlive::_2).label("label").build();
    let _: Scaled = Scaled::new(-1.0);
    let _: Scaled = Scaled::new(0.5);

    match level() {
        LevelResult::_0 | LevelResult::_1 | LevelResult::_2 => {}
    }
    match direction() {
        DirectionResult::_Neg1 | DirectionResult::_0 | DirectionResult::_1 => {}
    }
    match feedback.value() {
        Some(FeedbackValue::_Neg1 | FeedbackValue::_1) | None => {}
    }

    let _: f64 = ratio();
    let _: [CountResult; 3] = [count(), CountResult::_0, 2.0.into()];
    let _: f64 = wide();
    let _: [SizeResult; 3] = [size(), SizeResult::Auto, SizeResult::_0];
    let _: [RepeatResult; 4] = [
        repeat(),
        RepeatResult::True,
        RepeatResult::X,
        RepeatResult::Y,
    ];
    match flag() {
        FlagResult::Bool(_) | FlagResult::ArrayBuffer(_) => {}
    }
}
