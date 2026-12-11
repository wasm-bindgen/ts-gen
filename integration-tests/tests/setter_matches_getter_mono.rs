//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

use wasm_bindgen_test::*;

use ts_gen_integration_tests::setter_matches_getter_mono::{
    DigitsOptions, DigitsOptionsFractionalSecondDigits, DigitsOptionsRoundingMode, RequiredDigits,
    RequiredDigitsDigits, Toggle, ToggleMode,
};

fn is_f64(kind: Option<DigitsOptionsFractionalSecondDigits>, expected: f64) -> bool {
    matches!(kind, Some(DigitsOptionsFractionalSecondDigits::F64(n)) if n == expected)
}

// Dictionaries need no backing module, so this writes each value of the
// mixed string/number field through wasm-bindgen and reads its enum back.
#[wasm_bindgen_test]
fn mixed_literal_enum_round_trips() {
    let options = DigitsOptions::builder()
        .fractional_second_digits(&3.0.into())
        .build();
    assert!(is_f64(options.fractional_second_digits(), 3.0));

    options.set_fractional_second_digits(&DigitsOptionsFractionalSecondDigits::Auto);
    assert!(matches!(
        options.fractional_second_digits(),
        Some(DigitsOptionsFractionalSecondDigits::Auto)
    ));

    options.set_fractional_second_digits(&9.0.into());
    assert!(is_f64(options.fractional_second_digits(), 9.0));

    assert!(matches!(
        RequiredDigits::new(&RequiredDigitsDigits::Auto).digits(),
        RequiredDigitsDigits::Auto
    ));
    assert!(matches!(
        RequiredDigits::new(&2.0.into()).digits(),
        RequiredDigitsDigits::F64(n) if n == 2.0
    ));
}

// A literal that is no string is written as its primitive's variant, and
// what a getter reads is what its setter takes.
#[wasm_bindgen_test]
fn an_enum_of_literals_of_more_than_one_kind_is_written_whole() {
    let toggle = Toggle::new(&ToggleMode::X);
    assert!(matches!(toggle.mode(), ToggleMode::X));
    toggle.set_mode(&ToggleMode::Bool(true));
    assert!(matches!(toggle.mode(), ToggleMode::Bool(true)));
    toggle.set_mode(&true.into());
    assert!(matches!(toggle.mode(), ToggleMode::Bool(true)));
    toggle.set_mode(&ToggleMode::Y);
    assert!(matches!(toggle.mode(), ToggleMode::Y));

    let other = Toggle::new(&true.into());
    other.set_mode(&toggle.mode());
    assert!(matches!(other.mode(), ToggleMode::Y));
    toggle.set_mode(&Toggle::new(&true.into()).mode());
    assert!(matches!(toggle.mode(), ToggleMode::Bool(true)));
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

    let toggle = Toggle::new(&ToggleMode::X);
    let mode = toggle.mode();
    assert_eq!(format!("{mode:?}"), "X");
    assert_eq!(format!("{:?}", mode.clone()), "X");
}
