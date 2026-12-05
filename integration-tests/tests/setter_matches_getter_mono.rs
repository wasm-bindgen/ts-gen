//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

use wasm_bindgen_test::*;

use ts_gen_integration_tests::setter_matches_getter_mono::{
    AutoOrF64, BoolOrXOrY, CeilOrFloor, DigitsOptions, RequiredDigits, Toggle,
};

fn is_f64(kind: Option<AutoOrF64>, expected: f64) -> bool {
    matches!(kind, Some(AutoOrF64::F64(n)) if n == expected)
}

// Dictionaries need no backing module, so this writes the mixed
// string/number enum through wasm-bindgen and reads it back.
#[wasm_bindgen_test]
fn mixed_literal_enum_round_trips() {
    let options = DigitsOptions::builder()
        .fractional_second_digits(AutoOrF64::F64(3.0))
        .build();
    assert!(is_f64(options.fractional_second_digits(), 3.0));

    options.set_fractional_second_digits(AutoOrF64::Auto);
    assert!(matches!(
        options.fractional_second_digits(),
        Some(AutoOrF64::Auto)
    ));

    options.set_fractional_second_digits_with_f64(9.0);
    let read = options.fractional_second_digits().unwrap();
    let copy = DigitsOptions::new();
    copy.set_fractional_second_digits(read);
    assert!(is_f64(copy.fractional_second_digits(), 9.0));

    assert!(matches!(
        RequiredDigits::new(AutoOrF64::Auto).digits(),
        AutoOrF64::Auto
    ));
    assert!(is_f64(
        Some(RequiredDigits::new_with_f64(2.0).digits()),
        2.0
    ));

    let toggle = Toggle::builder().mode_with_bool(true).build();
    assert!(matches!(toggle.mode(), BoolOrXOrY::Bool(true)));
    toggle.set_mode(BoolOrXOrY::Y);
    toggle.set_mode(toggle.mode());
    assert!(matches!(toggle.mode(), BoolOrXOrY::Y));
}

// A synthesised enum is a value like any declared one: a literal-only read
// compares, prints and copies, and one with a payload clones and prints.
#[wasm_bindgen_test]
fn synthesised_enum_derives() {
    let options = DigitsOptions::builder()
        .rounding_mode(CeilOrFloor::Floor)
        .build();
    let read = options.rounding_mode();
    assert_eq!(read, Some(CeilOrFloor::Floor));
    assert_ne!(read, Some(CeilOrFloor::Ceil));
    assert_eq!(format!("{read:?}"), "Some(Floor)");
    let mode = read.unwrap();
    options.set_rounding_mode(mode);
    assert_eq!(options.rounding_mode(), Some(mode));

    let toggle = Toggle::builder().mode(BoolOrXOrY::X).build();
    let mode = toggle.mode();
    toggle.set_mode(mode.clone());
    assert_eq!(format!("{mode:?}"), "X");
    assert!(matches!(toggle.mode(), BoolOrXOrY::X));
}
