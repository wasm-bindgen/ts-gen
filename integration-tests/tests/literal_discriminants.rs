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

    match level().unwrap() {
        LevelResult::_0 | LevelResult::_1 | LevelResult::_2 => {}
    }
    match direction().unwrap() {
        DirectionResult::_Neg1 | DirectionResult::_0 | DirectionResult::_1 => {}
    }
    match feedback.value() {
        Some(FeedbackValue::_Neg1 | FeedbackValue::_1) | None => {}
    }

    let _: f64 = ratio().unwrap();
    let _: [CountResult; 3] = [count().unwrap(), CountResult::_0, 2.0.into()];
    let _: f64 = wide().unwrap();
    let _: [SizeResult; 3] = [size().unwrap(), SizeResult::Auto, SizeResult::_0];
    let _: [RepeatResult; 4] = [
        repeat().unwrap(),
        RepeatResult::True,
        RepeatResult::X,
        RepeatResult::Y,
    ];
    match flag().unwrap() {
        FlagResult::Bool(_) | FlagResult::ArrayBuffer(_) => {}
    }
}
