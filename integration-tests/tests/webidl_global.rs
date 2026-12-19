//! @ts-gen --ir dom/dom.tw --export atob btoa performance setTimeout clearTimeout queueMicrotask

#![cfg(target_arch = "wasm32")]

use js_sys::{Function, Promise};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_global::{
    atob, btoa, clear_timeout_with_id, performance, set_timeout_with_function,
};

#[wasm_bindgen_test]
fn a_global_operation_is_a_function() {
    assert_eq!(btoa("webidl"), "d2ViaWRs");
    assert_eq!(atob("d2ViaWRs"), "webidl");
}

#[wasm_bindgen_test]
fn a_global_attribute_is_a_static() {
    let now = performance.with(|p| p.now());
    assert!(now >= 0.0);
    assert!(performance.with(|p| p.time_origin()) > 0.0);
}

#[wasm_bindgen_test]
async fn a_global_operation_takes_a_callback() {
    let cleared = Closure::<dyn FnMut()>::new(|| panic!("a cleared timeout ran"));
    let id = set_timeout_with_function(cleared.as_ref().unchecked_ref());
    clear_timeout_with_id(id);
    let ran: Promise =
        js_sys::eval("new Promise(resolve => { globalThis.resolveTimeout = resolve; })")
            .unwrap()
            .unchecked_into();
    let resolve: Function = js_sys::eval("resolveTimeout").unwrap().unchecked_into();
    set_timeout_with_function(&resolve);
    JsFuture::from(ran).await.unwrap();
}
