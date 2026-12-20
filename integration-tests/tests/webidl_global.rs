//! @ts-gen --ir dom/dom.tw --export atob btoa performance queueMicrotask setTimeout clearTimeout

#![cfg(target_arch = "wasm32")]

use js_sys::{Function, Promise};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_global::{
    atob, btoa, clear_timeout_with_id, performance, queue_microtask, set_timeout_with_function,
};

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

// A timer's handle is a number in a browser and an object in Node.
#[wasm_bindgen_test]
async fn a_timer_s_handle_is_any_value() {
    let cleared = Closure::<dyn FnMut()>::new(|| panic!("a cleared timeout ran"));
    let handle = set_timeout_with_function(cleared.as_ref().unchecked_ref()).unwrap();
    assert!(handle.is_object());
    clear_timeout_with_id(&handle);
    let ran: Promise =
        js_sys::eval("new Promise(resolve => { globalThis.resolveTimeout = resolve; })")
            .unwrap()
            .unchecked_into();
    let resolve: Function = js_sys::eval("resolveTimeout").unwrap().unchecked_into();
    set_timeout_with_function(&resolve).unwrap();
    JsFuture::from(ran).await.unwrap();
}
