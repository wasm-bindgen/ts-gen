//! @ts-gen --experimental-generic-mono --fallible

#![cfg(target_arch = "wasm32")]

// `ir/setter-throws.tw` under `--fallible`, where a bare `throws` is
// caught too, as the `--error-type` of its header: one that is only
// `From<JsValue>`.
use js_sys::{JsString, Object, RangeError, TypeError};
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::setter_throws_mono::{Kept, Meter, Reading, ReadingBuilder, Sample};
use ts_gen_integration_tests::CaughtError;

use super::setter_throws::{eval, thrown};

#[wasm_bindgen_test]
fn a_bare_throws_is_an_error_of_the_error_type() {
    let meter: Meter = eval("new Meter()").unchecked_into();
    let CaughtError(error) = meter.set_label("").unwrap_err();
    assert!(error.is_instance_of::<TypeError>());
    assert_eq!(meter.label(), "meter");
    assert!(meter.set_label("b").is_ok());
    assert_eq!(meter.label(), "b");
    let error: RangeError = meter.set_level(-1.0).unwrap_err();
    assert_eq!(error.message(), "a level below zero");

    let CaughtError(error) = Meter::set_unit("").unwrap_err();
    assert!(error.is_instance_of::<TypeError>());
    assert!(Meter::set_unit("psi").is_ok());
    assert_eq!(Meter::unit(), "psi");
}

#[wasm_bindgen_test]
fn a_dictionary_s_setter_is_an_error_of_the_error_type() {
    let reading: Reading = eval("new GuardedReading()").unchecked_into();
    let CaughtError(error) = reading.set_note("").unwrap_err();
    assert!(error.is_instance_of::<TypeError>());
    assert_eq!(reading.note(), None);
    assert!(reading.set_note("n").is_ok());
    assert!(reading.set_note_with_null().is_ok());
    assert!(reading.set_scale(-1.0).is_err());
}

#[wasm_bindgen_test]
fn a_dictionary_s_helpers_write_what_its_setters_take() {
    let reading = Reading::builder(3.0).scale(2.0).note("n").build();
    assert_eq!(reading.level(), 3.0);
    assert_eq!(reading.scale(), Some(2.0));
    assert_eq!(reading.note().as_deref(), Some("n"));
    assert_eq!(Object::keys(&reading).length(), 3);
    let reading = ReadingBuilder::from(reading).note_with_null().build();
    assert_eq!(reading.note(), None);

    // The constant of a factory is written as its arguments are.
    let sample = Sample::builder(1.0).note("n").count(3.0).build();
    assert_eq!(sample.kind(), "sample");
    assert_eq!(sample.level(), 1.0);
    assert_eq!(sample.note().as_deref(), Some("n"));
    assert_eq!(sample.count(), Some(3.0));

    let kept = Kept::builder(JsString::from("a"))
        .rest(&[JsString::from("b")])
        .build();
    assert_eq!(kept.item(), "a");
    assert_eq!(kept.rest().unwrap(), ["b"]);
}

// No error is made of what a helper's write throws, so the error type
// has nothing to give back.
#[wasm_bindgen_test]
fn a_write_a_dictionary_s_helper_makes_is_not_caught() {
    let reading: Reading = eval("new GuardedReading()").unchecked_into();
    let builder = reading.clone();
    let error = thrown(move || drop(ReadingBuilder::from(builder.clone()).note("")));
    let error: TypeError = error.dyn_into().unwrap();
    assert_eq!(error.message(), "an empty note");
    assert_eq!(reading.note(), None);

    let error = thrown(|| drop(Sample::new(-1.0)));
    let error: RangeError = error.dyn_into().unwrap();
    assert_eq!(error.message(), "a level below zero");
    assert!(thrown(|| assert_eq!(Sample::new(1.0).kind(), "sample")).is_undefined());
}
