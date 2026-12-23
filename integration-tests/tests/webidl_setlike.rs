//! @ts-gen --ir dom/dom.tw --export CustomStateSet WGSLLanguageFeatures

#![cfg(target_arch = "wasm32")]

use js_sys::Set;
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_setlike::{CustomStateSet, WgslLanguageFeatures};

// Node has neither interface.
fn install() {
    js_sys::eval(
        "globalThis.CustomStateSet ??= class extends Set {};
        globalThis.WGSLLanguageFeatures ??= class extends Set {};",
    )
    .unwrap();
}

#[wasm_bindgen_test]
fn a_setlike_is_a_set() {
    install();
    let states: CustomStateSet = js_sys::eval("new CustomStateSet()")
        .unwrap()
        .unchecked_into();
    assert!(states.is_instance_of::<Set>());
    let set: &Set = &states;
    set.add(&"checked".into());
    set.add(&"checked".into());
    assert_eq!(set.size(), 1);
    assert!(set.has(&"checked".into()));
    assert!(set.delete(&"checked".into()));
    assert_eq!(set.size(), 0);
}

#[wasm_bindgen_test]
fn a_readonly_setlike_reads_as_a_set() {
    install();
    let features: WgslLanguageFeatures =
        js_sys::eval("new WGSLLanguageFeatures(['packed_4x8_integer_dot_product'])")
            .unwrap()
            .unchecked_into();
    let set: &Set = &features;
    assert!(set.has(&"packed_4x8_integer_dot_product".into()));
    assert_eq!(set.size(), 1);
}
