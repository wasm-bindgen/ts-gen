#![cfg(target_arch = "wasm32")]

// The library declares a `Map` of its own, and the globals' interfaces
// are told by the `Map` of the standard library: each test names the
// class of the Rust type that imports it, the library's by its name and
// the standard library's by its full path, which the library's type
// doesn't stand in for.
use wasm_bindgen::convert::TryFromJsValue;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::*;

use ts_gen_integration_tests::std_class_names::*;

fn eval(js: &str) -> JsValue {
    js_sys::eval(js).unwrap()
}

// The library's `Map` that `chart` gives for `key`.
fn charted(key: &str) -> JsValue {
    match chart(key).unwrap() {
        ChartResult::Map(map) => map.into(),
        ChartResult::Pinned(pinned) => pinned.into(),
    }
}

#[wasm_bindgen_test]
fn an_interface_is_told_by_the_standard_librarys_class_of_the_librarys_name() {
    let tagged: JsValue = tag_entries("four").unwrap().into();
    assert!(tagged.has_type::<Tagged>() && tagged.is_instance_of::<js_sys::Map>());
    assert!(!tagged.is_instance_of::<Map>());
    let global = eval("Object.assign(new Map(), { kind: 'tagged', at: 1 })");
    assert!(global.has_type::<Tagged>() && global.has_type::<Labelled>());
    // The library's `Map` with the tag is no `Map` of the standard
    // library, and neither is an object with it.
    let own = charted("tagged");
    assert!(own.is_instance_of::<Map>() && !own.is_instance_of::<js_sys::Map>());
    assert!(!own.has_type::<Tagged>() && !own.has_type::<Labelled>());
    assert!(!eval("({ kind: 'tagged', at: 1 })").has_type::<Tagged>());
    assert!(!eval("new Map()").has_type::<Tagged>());
}

// `Labelled` takes a tagged map too, so the arm of `Tagged` ahead of it
// is told by the number its `at` is, in a test on the variant.
#[wasm_bindgen_test]
fn an_arm_is_told_by_the_standard_librarys_class_of_the_librarys_name() {
    assert!(
        matches!(label_entries("tagged").unwrap(), LabelEntriesResult::Tagged(t) if t.at() == 1.0)
    );
    assert!(
        matches!(label_entries("named").unwrap(), LabelEntriesResult::Labelled(l) if l.at() == "one")
    );
    assert!(
        matches!(label_entries("other").unwrap(), LabelEntriesResult::Labelled(l) if l.at() == "two")
    );
    for key in ["tagged", "labelled"] {
        assert!(LabelEntriesResult::try_from_js_value(charted(key)).is_err());
    }
    let loose = eval("({ kind: 'tagged', at: 1 })");
    assert!(LabelEntriesResult::try_from_js_value(loose).is_err());
}

#[wasm_bindgen_test]
fn the_librarys_interface_is_told_by_the_librarys_class() {
    assert!(matches!(chart("pinned").unwrap(), ChartResult::Pinned(p) if p.zoom() == 6.0));
    assert!(matches!(chart("plain").unwrap(), ChartResult::Map(m) if m.zoom() == 5.0));
    assert!(charted("pinned").has_type::<Pinned>());
    let global = eval("Object.assign(new Map(), { kind: 'pinned' })");
    assert!(!global.has_type::<Pinned>());
    assert!(ChartResult::try_from_js_value(global).is_err());
}
