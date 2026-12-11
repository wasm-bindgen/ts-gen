#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::mixed_literal_factory::{
    BoolOrStrings, BoolOrStringsModeKind, Level, LevelKind, Mixed, MixedModeKind, NumberOrStrings,
    NumberOrStringsModeKind, Open, OpenModeKind, Optional, OptionalModeKind,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that each setter takes what the IR's does: the one enum of its
// literals, a literal that is no string as its primitive's variant.
#[allow(dead_code)]
fn mixed_literal_factory_compile() {
    let bool_or_strings = BoolOrStrings::new(&BoolOrStringsModeKind::Y);
    bool_or_strings.set_mode(&BoolOrStringsModeKind::Bool(true));
    bool_or_strings.set_mode(&true.into());
    let read: BoolOrStringsModeKind = bool_or_strings.mode();
    bool_or_strings.set_mode(&read);

    let number_or_strings = NumberOrStrings::new(&NumberOrStringsModeKind::X);
    number_or_strings.set_mode(&NumberOrStringsModeKind::F64(0.0));
    number_or_strings.set_mode(&NumberOrStringsModeKind::Y);
    let _: NumberOrStringsModeKind = number_or_strings.mode();

    let mixed = Mixed::new(&2.0.into());
    mixed.set_mode(&MixedModeKind::X);
    mixed.set_mode(&MixedModeKind::F64(1.0));
    mixed.set_mode(&MixedModeKind::Bool(false));
    let _: MixedModeKind = mixed.mode();

    let level = Level::new(LevelKind::Zero);
    level.set_level(LevelKind::Two);

    let _: Open = Open::new(&OpenModeKind::X);
    let _: Open = Open::new(&"z".into());

    let optional = Optional::builder().mode(OptionalModeKind::X).build();
    if let Some(mode) = optional.mode() {
        optional.set_mode(mode);
    }
}
