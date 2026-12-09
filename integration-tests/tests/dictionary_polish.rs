#![cfg(target_arch = "wasm32")]

use js_sys::JsString;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::dictionary_polish::{
    polish::{
        Holder, Options, PartialBoxLikeObject, PartialOmitLikeBoxLikeObject, TimeLikeObject,
        Transition,
    },
    HourOrMinuteOrHoursOrMinutes, NextOrPrevious,
};

// Dictionaries need no backing module, so these run.
#[wasm_bindgen_test]
fn short_and_deduplicated_instantiations() {
    let options = Options::default();
    options.set_box(&PartialBoxLikeObject::builder().width(2.0).build());
    assert_eq!(options.box_().unwrap().width(), Some(2.0));
    assert_eq!(options.box_().unwrap().height(), None);

    // `PartialShapeLike<TimeLikeObject>` is `TimeLikeObject` itself.
    let time: TimeLikeObject = TimeLikeObject::builder().hour(3.0).build();
    options.set_time(&time);
    assert_eq!(options.time().unwrap().hour(), Some(3.0));

    // `keyof Omit<…>` maps to its own dictionary, without `id`.
    options.set_omitted(&PartialOmitLikeBoxLikeObject::builder().height(4.0).build());
    assert_eq!(options.omitted().unwrap().height(), Some(4.0));

    options.set_unit(HourOrMinuteOrHoursOrMinutes::Minutes);
    assert!(matches!(
        options.unit(),
        Some(HourOrMinuteOrHoursOrMinutes::Minutes)
    ));

    let holder: Holder<JsString> = Default::default();
    assert_eq!(holder.value(), None);
}

#[wasm_bindgen_test]
fn literal_factories_keep_a_builder() {
    assert!(matches!(
        Transition::new(NextOrPrevious::Next).direction(),
        NextOrPrevious::Next
    ));
    let transition = Transition::new(NextOrPrevious::Next);
    transition.set_direction(NextOrPrevious::Previous);
    assert!(matches!(transition.direction(), NextOrPrevious::Previous));
}
