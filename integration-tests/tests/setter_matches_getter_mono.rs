//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

use wasm_bindgen_test::*;

use ts_gen_integration_tests::setter_matches_getter_mono::{
    DigitsOptions, DigitsOptionsFractionalSecondDigits, DigitsOptionsRoundingMode, RequiredDigits,
    RequiredDigitsDigits, Toggle, ToggleMode,
};

// Dictionaries need no backing module, so this writes each value of the
// mixed string/number field through wasm-bindgen and reads its enum back.
#[wasm_bindgen_test]
fn mixed_literal_enum_round_trips() {
    let options = DigitsOptions::builder()
        .fractional_second_digits(DigitsOptionsFractionalSecondDigits::Three)
        .build();
    assert_eq!(
        options.fractional_second_digits(),
        Some(DigitsOptionsFractionalSecondDigits::Three)
    );

    options.set_fractional_second_digits(DigitsOptionsFractionalSecondDigits::Auto);
    assert_eq!(
        options.fractional_second_digits(),
        Some(DigitsOptionsFractionalSecondDigits::Auto)
    );

    options.set_fractional_second_digits(DigitsOptionsFractionalSecondDigits::Nine);
    assert_eq!(
        options.fractional_second_digits(),
        Some(DigitsOptionsFractionalSecondDigits::Nine)
    );

    assert_eq!(
        RequiredDigits::new(RequiredDigitsDigits::Auto).digits(),
        RequiredDigitsDigits::Auto
    );
    assert_eq!(
        RequiredDigits::new(RequiredDigitsDigits::Two).digits(),
        RequiredDigitsDigits::Two
    );
}

// A literal that is no string is written as the variant of it, and what a
// getter reads is what its setter takes.
#[wasm_bindgen_test]
fn an_enum_of_literals_of_more_than_one_kind_is_written_whole() {
    let toggle = Toggle::new(ToggleMode::X);
    assert_eq!(toggle.mode(), ToggleMode::X);
    toggle.set_mode(ToggleMode::True);
    assert_eq!(toggle.mode(), ToggleMode::True);
    toggle.set_mode(ToggleMode::Y);
    assert_eq!(toggle.mode(), ToggleMode::Y);

    let other = Toggle::new(ToggleMode::True);
    other.set_mode(toggle.mode());
    assert_eq!(other.mode(), ToggleMode::Y);
    toggle.set_mode(Toggle::new(ToggleMode::True).mode());
    assert_eq!(toggle.mode(), ToggleMode::True);
}

// A synthesised enum is a value like any declared one: a literal-only read
// compares, prints and copies, and one with a payload clones and prints.
#[wasm_bindgen_test]
fn synthesised_enum_derives() {
    let options = DigitsOptions::builder()
        .rounding_mode(DigitsOptionsRoundingMode::Floor)
        .build();
    let read = options.rounding_mode();
    assert_eq!(read, Some(DigitsOptionsRoundingMode::Floor));
    assert_ne!(read, Some(DigitsOptionsRoundingMode::Ceil));
    assert_eq!(format!("{read:?}"), "Some(Floor)");
    let mode = read.unwrap();
    options.set_rounding_mode(mode);
    assert_eq!(options.rounding_mode(), Some(mode));

    let toggle = Toggle::new(ToggleMode::X);
    let mode = toggle.mode();
    assert_eq!(format!("{mode:?}"), "X");
    let copied = mode;
    assert_eq!(copied, mode);
}
