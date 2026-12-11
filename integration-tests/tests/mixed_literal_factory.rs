#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::mixed_literal_factory::{
    BoolOrStrings, BoolOrStringsModeKind, Level, LevelKind, Mixed, MixedModeKind, NumberOrStrings,
    NumberOrStringsModeKind, Open, OpenModeKind, Optional, XOrY,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that each setter takes what the IR's does: an enum of literals by
// value, and a literal of another kind as a setter of no argument.
#[allow(dead_code)]
fn mixed_literal_factory_compile() {
    let bool_or_strings = BoolOrStrings::new(XOrY::Y);
    bool_or_strings.set_mode_true();
    bool_or_strings.set_mode(XOrY::X);
    let _: BoolOrStringsModeKind = bool_or_strings.mode();

    let number_or_strings = NumberOrStrings::new(XOrY::X);
    number_or_strings.set_mode_0();
    number_or_strings.set_mode(XOrY::Y);
    let _: NumberOrStringsModeKind = number_or_strings.mode();

    let mixed = Mixed::new(2.0);
    mixed.set_mode_with_x_or_y(XOrY::X);
    mixed.set_mode(1.0);
    mixed.set_mode_false();
    let _: MixedModeKind = mixed.mode();

    let level = Level::new(LevelKind::Zero);
    level.set_level(LevelKind::Two);

    let _: Open = Open::new(&OpenModeKind::X);
    let _: Open = Open::new(&"z".into());

    let optional = Optional::builder().mode(XOrY::X).build();
    if let Some(mode) = optional.mode() {
        optional.set_mode(mode);
    }
}
