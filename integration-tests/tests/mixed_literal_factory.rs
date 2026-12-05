#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::mixed_literal_factory::{
    BoolOrStrings, BoolOrXOrY, F64OrXOrY, Level, Mixed, NumberOrStrings, Open, Optional,
    V0OrV1OrV2, XOrY, XOrYOrF64OrBool,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that setters taking the getter's enum lower to Rust wasm-bindgen
// accepts, and round-trip the getter's value.
#[allow(dead_code)]
fn mixed_literal_factory_compile() {
    let bool_or_strings = BoolOrStrings::builder().mode(BoolOrXOrY::Y).build();
    bool_or_strings.set_mode_with_bool(true);
    bool_or_strings.set_mode(BoolOrXOrY::X);
    bool_or_strings.set_mode(bool_or_strings.mode());

    let number_or_strings = NumberOrStrings::builder().mode(F64OrXOrY::X).build();
    number_or_strings.set_mode_with_f64(0.0);
    number_or_strings.set_mode(F64OrXOrY::Y);

    let mixed = Mixed::builder().mode_with_f64(2.0).build();
    mixed.set_mode(XOrYOrF64OrBool::X);
    mixed.set_mode_with_f64(1.0);
    mixed.set_mode_with_bool(false);
    mixed.set_mode(mixed.mode());

    let level = Level::new(V0OrV1OrV2::N0);
    level.set_level(V0OrV1OrV2::N2);

    let _: Open = Open::new("x");
    let _: Open = Open::new("z");

    let optional = Optional::builder().mode(XOrY::X).build();
    if let Some(mode) = optional.mode() {
        optional.set_mode(mode);
    }
}
