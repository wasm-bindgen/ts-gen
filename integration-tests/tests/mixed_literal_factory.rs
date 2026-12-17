#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::mixed_literal_factory::{
    BoolOrStrings, BoolOrStringsMode, Level, LevelLevel, Mixed, MixedMode, NumberOrStrings,
    NumberOrStringsMode, Open, OpenMode, Optional, OptionalMode,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that each setter takes what the IR's does: the one enum of its
// literals, each a variant of its own literal.
#[allow(dead_code)]
fn mixed_literal_factory_compile() {
    let bool_or_strings = BoolOrStrings::new(BoolOrStringsMode::Y);
    bool_or_strings.set_mode(BoolOrStringsMode::True);
    let read: BoolOrStringsMode = bool_or_strings.mode();
    bool_or_strings.set_mode(read);

    let number_or_strings = NumberOrStrings::new(NumberOrStringsMode::X);
    number_or_strings.set_mode(NumberOrStringsMode::_0);
    number_or_strings.set_mode(NumberOrStringsMode::Y);
    let _: NumberOrStringsMode = number_or_strings.mode();

    let mixed = Mixed::new(MixedMode::_2);
    mixed.set_mode(MixedMode::X);
    mixed.set_mode(MixedMode::_1);
    mixed.set_mode(MixedMode::False);
    let _: MixedMode = mixed.mode();

    let level = Level::new(LevelLevel::_0);
    level.set_level(LevelLevel::_2);

    let _: Open = Open::new(&OpenMode::X);
    let _: Open = Open::new(&"z".into());

    let optional = Optional::builder().mode(OptionalMode::X).build();
    if let Some(mode) = optional.mode() {
        optional.set_mode(mode);
    }
}
