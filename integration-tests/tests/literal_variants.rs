#![cfg(target_arch = "wasm32")]

// Literals of more than one kind are one enum, each arm a variant of its
// own literal: a written variant reaches JS as the literal, and JS's
// literal reads back as the variant.
use wasm_bindgen_test::*;

use ts_gen_integration_tests::literal_variants::*;

#[wasm_bindgen_test]
fn a_variant_is_written_as_its_literal() {
    assert_eq!(describe_repeat(Repeat::True).unwrap(), "boolean:true");
    assert_eq!(describe_repeat(Repeat::X).unwrap(), "string:x");
    assert_eq!(describe_digits(Digits::Auto).unwrap(), "string:auto");
    assert_eq!(describe_digits(Digits::_0).unwrap(), "number:0");
    assert_eq!(describe_digits(Digits::_1).unwrap(), "number:1");
    assert_eq!(describe_digits(Digits::_Neg1).unwrap(), "number:-1");
    assert_eq!(describe_digits(Digits::_0_5).unwrap(), "number:0.5");
}

#[wasm_bindgen_test]
fn a_literal_is_read_as_its_variant() {
    assert_eq!(repeat_of("true").unwrap(), Repeat::True);
    assert_eq!(repeat_of("y").unwrap(), Repeat::Y);
    assert_eq!(digits_of("auto").unwrap(), Digits::Auto);
    assert_eq!(digits_of("0").unwrap(), Digits::_0);
    assert_eq!(digits_of("1").unwrap(), Digits::_1);
    assert_eq!(digits_of("-1").unwrap(), Digits::_Neg1);
    assert_eq!(digits_of("0.5").unwrap(), Digits::_0_5);
    assert_eq!(
        every_digit().unwrap(),
        [
            Digits::Auto,
            Digits::_0,
            Digits::_1,
            Digits::_Neg1,
            Digits::_0_5
        ]
    );
}

#[wasm_bindgen_test]
fn an_absent_value_is_no_variant() {
    assert_eq!(maybe_digits("0").unwrap(), Some(Digits::_0));
    assert_eq!(maybe_digits("absent").unwrap(), None);
}

#[wasm_bindgen_test]
fn a_property_holds_the_literal() {
    let options = Options::builder(Repeat::True).digits(Digits::_0).build();
    assert_eq!(describe_options(&options).unwrap(), "boolean:true,number:0");
    assert_eq!(options.repeat(), Repeat::True);
    assert_eq!(options.digits(), Some(Digits::_0));
    options.set_repeat(Repeat::Y);
    assert_eq!(options.repeat(), Repeat::Y);
    assert_eq!(Options::new(Repeat::X).digits(), None);
}

#[wasm_bindgen_test]
fn a_list_holds_the_enum() {
    let digits = [Digits::Auto, Digits::_0, Digits::_0_5];
    assert_eq!(
        describe_all(&digits).unwrap(),
        "string:auto,number:0,number:0.5"
    );
}

#[wasm_bindgen_test]
async fn a_promise_resolves_to_the_variant() {
    assert_eq!(later_repeat("true").await.unwrap(), Repeat::True);
    assert_eq!(later_repeat("x").await.unwrap(), Repeat::X);
}

#[wasm_bindgen_test]
fn an_open_set_of_numbers_reads_its_literals_apart() {
    assert!(matches!(status_of("200").unwrap(), Status::_200));
    assert!(matches!(status_of("404").unwrap(), Status::_404));
    assert!(matches!(status_of("500").unwrap(), Status::F64(n) if n == 500.0));
    assert_eq!(describe_status(&Status::_404).unwrap(), "number:404");
    assert_eq!(describe_status(&500.0.into()).unwrap(), "number:500");
}
