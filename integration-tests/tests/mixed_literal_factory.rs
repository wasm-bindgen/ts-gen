#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::mixed_literal_factory::{
    bool_or_strings, level, mixed, number_or_strings, open, optional, BoolOrStrings, Level, Mixed,
    NumberOrStrings, Open, Optional,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that each setter takes what the IR's does: the one enum of its
// literals, a literal that is no string as its primitive's variant.
#[allow(dead_code)]
fn mixed_literal_factory_compile() {
    let bool_or_strings = BoolOrStrings::new(&bool_or_strings::Mode::Y);
    bool_or_strings.set_mode(&bool_or_strings::Mode::Bool(true));
    bool_or_strings.set_mode(&true.into());
    let read: bool_or_strings::Mode = bool_or_strings.mode();
    bool_or_strings.set_mode(&read);

    let number_or_strings = NumberOrStrings::new(&number_or_strings::Mode::X);
    number_or_strings.set_mode(&number_or_strings::Mode::F64(0.0));
    number_or_strings.set_mode(&number_or_strings::Mode::Y);
    let _: number_or_strings::Mode = number_or_strings.mode();

    let mixed = Mixed::new(&2.0.into());
    mixed.set_mode(&mixed::Mode::X);
    mixed.set_mode(&mixed::Mode::F64(1.0));
    mixed.set_mode(&mixed::Mode::Bool(false));
    let _: mixed::Mode = mixed.mode();

    let level = Level::new(level::Level::Zero);
    level.set_level(level::Level::Two);

    let _: Open = Open::new(&open::Mode::X);
    let _: Open = Open::new(&"z".into());

    let optional = Optional::builder().mode(optional::Mode::X).build();
    if let Some(mode) = optional.mode() {
        optional.set_mode(mode);
    }
}
