//! @ts-gen --ir dom/dom.tw --export atob btoa performance queueMicrotask

#![cfg(target_arch = "wasm32")]

use js_sys::{Function, Promise};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_global::{atob, btoa, performance, queue_microtask};

#[wasm_bindgen_test]
fn a_global_operation_is_a_function() {
    assert_eq!(btoa("webidl").unwrap(), "d2ViaWRs");
    assert_eq!(atob("d2ViaWRs").unwrap(), "webidl");
}

#[wasm_bindgen_test]
fn a_global_attribute_is_a_getter() {
    let now = performance().now();
    assert!(now >= 0.0);
    assert!(performance().time_origin() > 0.0);
}

// Not `setTimeout`: Node's returns an object, where WebIDL's is a `long`.
#[wasm_bindgen_test]
async fn a_global_operation_takes_a_callback() {
    let ran: Promise =
        js_sys::eval("new Promise(resolve => { globalThis.resolveMicrotask = resolve; })")
            .unwrap()
            .unchecked_into();
    let resolve: Function = js_sys::eval("resolveMicrotask").unwrap().unchecked_into();
    queue_microtask(resolve.unchecked_ref());
    JsFuture::from(ran).await.unwrap();
}
