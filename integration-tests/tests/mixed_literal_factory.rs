#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::mixed_literal_factory::{
    BoolOrStrings, BoolOrStringsMode, Level, LevelLevel, Mixed, MixedMode, NumberOrStrings,
    NumberOrStringsMode, Open, OpenMode, Optional, OptionalMode,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that each setter takes what the IR's does: the one enum of its
// literals, a literal that is no string as its primitive's variant.
#[allow(dead_code)]
fn mixed_literal_factory_compile() {
    let bool_or_strings = BoolOrStrings::new(&BoolOrStringsMode::Y);
    bool_or_strings.set_mode(&BoolOrStringsMode::Bool(true));
    bool_or_strings.set_mode(&true.into());
    let read: BoolOrStringsMode = bool_or_strings.mode();
    bool_or_strings.set_mode(&read);

    let number_or_strings = NumberOrStrings::new(&NumberOrStringsMode::X);
    number_or_strings.set_mode(&NumberOrStringsMode::F64(0.0));
    number_or_strings.set_mode(&NumberOrStringsMode::Y);
    let _: NumberOrStringsMode = number_or_strings.mode();

    let mixed = Mixed::new(&2.0.into());
    mixed.set_mode(&MixedMode::X);
    mixed.set_mode(&MixedMode::F64(1.0));
    mixed.set_mode(&MixedMode::Bool(false));
    let _: MixedMode = mixed.mode();

    let level = Level::new(LevelLevel::Zero);
    level.set_level(LevelLevel::Two);

    let _: Open = Open::new(&OpenMode::X);
    let _: Open = Open::new(&"z".into());

    let optional = Optional::builder().mode(OptionalMode::X).build();
    if let Some(mode) = optional.mode() {
        optional.set_mode(mode);
    }
}
