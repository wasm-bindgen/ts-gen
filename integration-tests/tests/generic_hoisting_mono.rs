//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

use js_sys::JsString;
use wasm_bindgen::JsValue;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::generic_hoisting_mono::{post, post_async, relay, Courier, Envelope};

#[wasm_bindgen_test]
fn free_functions_take_any_instantiation() {
    let plain: Envelope = Envelope::new("plain").unwrap();
    let typed: Envelope<String, f64> = Envelope::new_typed("typed").unwrap();
    assert_eq!(post(&plain).unwrap(), "post:plain");
    assert_eq!(post(&typed).unwrap(), "post:typed");
    assert_eq!(relay(&typed, 1.5).unwrap(), "relay:typed:1.5");
}

#[wasm_bindgen_test]
async fn async_functions_take_any_instantiation() {
    let plain: Envelope = Envelope::new("plain").unwrap();
    let typed: Envelope<JsString, bool> = Envelope::new_typed("typed").unwrap();
    assert_eq!(post_async(&plain).await.unwrap(), "post-async:plain");
    assert_eq!(post_async(&typed).await.unwrap(), "post-async:typed");
}

#[wasm_bindgen_test]
async fn methods_take_any_instantiation() {
    let plain: Envelope = Envelope::new("plain").unwrap();
    let typed: Envelope<String, f64> = Envelope::new_typed("typed").unwrap();
    let courier = Courier::new(&typed).unwrap();
    assert_eq!(
        Courier::new(&plain).unwrap().send(&typed).unwrap(),
        "send:plain:typed"
    );
    assert_eq!(courier.send(&plain).unwrap(), "send:typed:plain");
    assert_eq!(courier.send_labelled(&typed).unwrap(), "labelled:typed");
    assert_eq!(courier.send_either(&typed).unwrap(), "env:typed");
    assert_eq!(courier.send_either_with_str("s").unwrap(), "str:s");
    assert_eq!(courier.send_async(&typed).await.unwrap(), "async:typed");
    assert_eq!(courier.send_async(&plain).await.unwrap(), "async:plain");
    assert_eq!(Courier::check(&typed).unwrap(), "check:typed");
    assert_eq!(typed.forward(&plain).unwrap(), "typed->plain");
    assert_eq!(plain.forward(&typed).unwrap(), "plain->typed");
}

#[wasm_bindgen_test]
fn wrapped_and_returned_types_keep_their_defaults() {
    let plain: Envelope = Envelope::new("plain").unwrap();
    let courier = Courier::new(&plain).unwrap();
    assert_eq!(courier.send_maybe(None, "t").unwrap(), "t:none");
    assert_eq!(courier.send_maybe(Some(&plain), "t").unwrap(), "t:plain");
    let copy: Envelope<JsValue, JsValue> = plain.copy().unwrap();
    assert_eq!(copy.label(), "plain");
}
