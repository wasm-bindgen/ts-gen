#![cfg(target_arch = "wasm32")]

// Literals of more than one kind are one enum, each arm a variant of its
// own literal: a written variant reaches JS as the literal, and JS's
// literal reads back as the variant.
use wasm_bindgen_test::*;

use ts_gen_integration_tests::literal_variants::*;

#[wasm_bindgen_test]
fn a_variant_is_written_as_its_literal() {
    assert_eq!(describe_repeat(Repeat::True), "boolean:true");
    assert_eq!(describe_repeat(Repeat::X), "string:x");
    assert_eq!(describe_digits(Digits::Auto), "string:auto");
    assert_eq!(describe_digits(Digits::Zero), "number:0");
    assert_eq!(describe_digits(Digits::One), "number:1");
    assert_eq!(describe_digits(Digits::NegOne), "number:-1");
    assert_eq!(describe_digits(Digits::N0Dot5), "number:0.5");
}

#[wasm_bindgen_test]
fn a_literal_is_read_as_its_variant() {
    assert_eq!(repeat_of("true"), Repeat::True);
    assert_eq!(repeat_of("y"), Repeat::Y);
    assert_eq!(digits_of("auto"), Digits::Auto);
    assert_eq!(digits_of("0"), Digits::Zero);
    assert_eq!(digits_of("1"), Digits::One);
    assert_eq!(digits_of("-1"), Digits::NegOne);
    assert_eq!(digits_of("0.5"), Digits::N0Dot5);
    assert_eq!(
        every_digit(),
        [
            Digits::Auto,
            Digits::Zero,
            Digits::One,
            Digits::NegOne,
            Digits::N0Dot5
        ]
    );
}

#[wasm_bindgen_test]
fn an_absent_value_is_no_variant() {
    assert_eq!(maybe_digits("0"), Some(Digits::Zero));
    assert_eq!(maybe_digits("absent"), None);
}

#[wasm_bindgen_test]
fn a_property_holds_the_literal() {
    let options = Options::builder(Repeat::True).digits(Digits::Zero).build();
    assert_eq!(describe_options(&options), "boolean:true,number:0");
    assert_eq!(options.repeat(), Repeat::True);
    assert_eq!(options.digits(), Some(Digits::Zero));
    options.set_repeat(Repeat::Y);
    assert_eq!(options.repeat(), Repeat::Y);
    assert_eq!(Options::new(Repeat::X).digits(), None);
}

#[wasm_bindgen_test]
fn a_list_holds_the_enum() {
    let digits = [Digits::Auto, Digits::Zero, Digits::N0Dot5];
    assert_eq!(describe_all(&digits), "string:auto,number:0,number:0.5");
}

#[wasm_bindgen_test]
async fn a_promise_resolves_to_the_variant() {
    assert_eq!(later_repeat("true").await.unwrap(), Repeat::True);
    assert_eq!(later_repeat("x").await.unwrap(), Repeat::X);
}

#[wasm_bindgen_test]
fn an_open_set_of_numbers_reads_its_literals_apart() {
    assert!(matches!(status_of("200"), Status::N200));
    assert!(matches!(status_of("404"), Status::N404));
    assert!(matches!(status_of("500"), Status::F64(n) if n == 500.0));
    assert_eq!(describe_status(&Status::N404), "number:404");
    assert_eq!(describe_status(&500.0.into()), "number:500");
}
