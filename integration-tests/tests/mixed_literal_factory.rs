#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::mixed_literal_factory::{
    BoolOrStrings, BoolOrStringsModeKind, Level, LevelLevel, Mixed, MixedModeKind, NumberOrStrings,
    NumberOrStringsModeKind, Open, Optional, OptionalMode,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that setters taking the getter's enum lower to Rust wasm-bindgen
// accepts, and round-trip the getter's value.
#[allow(dead_code)]
fn mixed_literal_factory_compile() {
    let bool_or_strings = BoolOrStrings::new_y();
    bool_or_strings.set_mode_with_bool(true);
    bool_or_strings.set_mode(BoolOrStringsModeKind::X);
    bool_or_strings.set_mode(bool_or_strings.mode());

    let number_or_strings = NumberOrStrings::new_x();
    number_or_strings.set_mode_with_f64(0.0);
    number_or_strings.set_mode(NumberOrStringsModeKind::Y);

    let mixed = Mixed::new(2.0);
    mixed.set_mode(MixedModeKind::X);
    mixed.set_mode_with_f64(1.0);
    mixed.set_mode_with_bool(false);
    mixed.set_mode(mixed.mode());

    let level = Level::new_0();
    level.set_level(LevelLevel::N2);

    let _: Open = Open::new_x();
    let _: Open = Open::new("z");

    let optional = Optional::builder().mode(OptionalMode::X).build();
    if let Some(mode) = optional.mode() {
        optional.set_mode(mode);
    }
}
