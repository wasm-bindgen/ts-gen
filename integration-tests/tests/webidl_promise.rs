//! @ts-gen --ir dom/dom.tw --export Blob Response

#![cfg(target_arch = "wasm32")]

use js_sys::JsString;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_promise::{Blob, BlobPart, Body, Response};

#[wasm_bindgen_test]
async fn a_promise_of_a_string_is_awaited() {
    let blob = Blob::new_with_blob_parts(&[BlobPart::from("a"), BlobPart::from("b")]);
    assert_eq!(blob.text().await.unwrap(), "ab");
}

#[wasm_bindgen_test]
async fn a_promise_is_returned_as_one() {
    let blob = Blob::new_with_blob_parts(&[BlobPart::from("ab")]);
    let text: JsString = JsFuture::from(blob.text_promise())
        .await
        .unwrap()
        .unchecked_into();
    assert_eq!(text, "ab");
}

#[wasm_bindgen_test]
async fn a_promise_of_any_is_a_value() {
    let response = Response::new_with_str("[1, 2]").unwrap();
    let json = response.json().await.unwrap();
    assert!(js_sys::Array::is_array(&json));
}

#[wasm_bindgen_test]
async fn a_rejection_is_an_error() {
    let response = Response::new_with_str("not json").unwrap();
    let error = response.json().await.unwrap_err();
    assert!(error.is_instance_of::<js_sys::SyntaxError>());
}

// `Body` has no interface object: a `Response` is one by its type alone,
// and has its members as its own.
#[wasm_bindgen_test]
async fn a_mixin_is_implemented_without_an_interface_object() {
    let response = Response::new_with_str("abc").unwrap();
    assert!(!response.body_used());
    let body: &Body = response.as_ref();
    assert_eq!(body.text().await.unwrap(), "abc");
    assert!(response.body_used());
}
