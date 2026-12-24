//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

use js_sys::{Date, JsString};
use wasm_bindgen_test::*;

use ts_gen_integration_tests::type_param_defaults::*;

#[wasm_bindgen_test]
fn a_primitive_default_is_the_native_type() {
    let named: Named<String> = named("a").unwrap();
    let value: String = named.value();
    assert_eq!(value, "a");
    named.set_value("b".to_string());
    assert_eq!(named.value(), "b");

    let counted: Counted<f64> = counted(1.5).unwrap();
    counted.set_value(counted.value() + 1.0);
    assert_eq!(counted.value(), 2.5);

    let flagged: Flagged<bool> = flagged(false).unwrap();
    flagged.set_value(!flagged.value());
    assert!(flagged.value());
}

#[wasm_bindgen_test]
fn a_written_default_is_the_bare_name() {
    let bare: Named = named("a").unwrap();
    let written: Named<String> = same(&bare).unwrap();
    assert_eq!(written.value(), "a");

    let other: Named<f64> = double(&numbered(2.0).unwrap()).unwrap();
    assert_eq!(other.value(), 4.0);
}

#[wasm_bindgen_test]
fn extends_names_the_default() {
    let label = label("abc").unwrap();
    let named: &Named = &label;
    assert_eq!(named.value(), "abc");
    assert_eq!(label.size(), 3.0);
    assert_eq!(same(&label).unwrap().value(), "abc");
}

#[wasm_bindgen_test]
fn a_default_reads_the_earlier_parameter_it_names() {
    let both: Pair = pair("a", "b").unwrap();
    let (first, second): (String, String) = (both.first(), both.second());
    assert_eq!((first.as_str(), second.as_str()), ("a", "b"));
    let handles: Pair<JsString> = pair_js_string("a", "b").unwrap();
    assert_eq!(handles.second(), "b");

    let numbers: Pair<f64> = numbers(1.0, 2.0).unwrap();
    assert_eq!(numbers.first() + numbers.second(), 3.0);

    let mixed: Pair<String, f64> = mixed("a", 2.0).unwrap();
    assert_eq!((mixed.first().as_str(), mixed.second()), ("a", 2.0));
}

#[wasm_bindgen_test]
fn a_handle_default_is_the_handle() {
    let stamped: Stamped<Date> = stamped(5.0).unwrap();
    let next: Stamped = restamp(&stamped).unwrap();
    assert_eq!(next.value().get_time(), 6.0);
}

#[wasm_bindgen_test]
fn a_dictionary_is_built_at_its_default() {
    let options: Options = Options::builder().label("x".to_string()).build();
    assert_eq!(describe(&options).unwrap(), "string:x");
    assert_eq!(describe(&Options::new()).unwrap(), "undefined:undefined");
}
