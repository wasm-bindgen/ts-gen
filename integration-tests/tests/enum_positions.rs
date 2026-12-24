#![cfg(target_arch = "wasm32")]

use js_sys::{Array, ArrayTuple, Function, JsString, Map, Number, Object};

use ts_gen_integration_tests::enum_positions::{
    codes::Region, Level, Mode, ModeAlias, Probe, ProbeLevelOrStringResult,
    ProbeModeOrNumberResult, ProbeModeOrRegionResult, ProbeModeOrStringResult,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that enums are named by value at the top level and as
// dynamic-union payloads, and lower to their JS primitive inside slices,
// generics and callbacks.
#[allow(dead_code)]
async fn enum_positions_compile(
    probe: &Probe,
    modes: &Array<JsString>,
    callback: &Function<fn(JsString) -> Number>,
) -> Result<(), wasm_bindgen::JsValue> {
    probe.set_level(Level::High);
    let _: Level = probe.level();
    probe.region(Region::Eu)?;
    let _: Region = probe.region_of()?;
    let alias: ModeAlias = Mode::Fast;
    probe.alias(alias)?;

    let _: Vec<f64> = probe.levels(&[Level::Low as u32 as f64])?;
    let _: Vec<String> = probe.modes(&["fast".to_string()])?;
    let _: Array<JsString> = probe.mode_array(modes)?;
    probe.on_mode(callback)?;

    let _: Mode = probe.next_mode().await?;
    let _: Option<Mode> = probe.maybe_mode().await?;
    let _: Map<JsString, JsString> = probe.mode_map()?;
    let _: Object<JsString> = probe.mode_record()?;
    let _: ArrayTuple<(JsString, Number)> = probe.pair()?;

    match probe.mode_or_number()? {
        ProbeModeOrNumberResult::Mode(mode) => probe.alias(mode)?,
        ProbeModeOrNumberResult::F64(_) => {}
    }
    match probe.mode_or_string()? {
        ProbeModeOrStringResult::Mode(mode) => probe.alias(mode)?,
        ProbeModeOrStringResult::String(_) => {}
    }
    match probe.mode_or_region()? {
        ProbeModeOrRegionResult::Fast | ProbeModeOrRegionResult::Slow => {}
        ProbeModeOrRegionResult::Eu | ProbeModeOrRegionResult::Us => {}
        _ => {}
    }
    match probe.level_or_string()? {
        ProbeLevelOrStringResult::Level(level) => probe.set_level(level),
        ProbeLevelOrStringResult::String(_) => {}
    }
    Ok(())
}
