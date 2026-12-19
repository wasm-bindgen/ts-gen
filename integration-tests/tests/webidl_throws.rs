//! @ts-gen --ir dom/dom.tw --export URL Headers atob DOMException

#![cfg(target_arch = "wasm32")]

use js_sys::TypeError;
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_throws::{try_atob, DomException, Headers, Url};

#[wasm_bindgen_test]
fn a_constructor_that_throws_is_an_error() {
    let error = Url::new("example").unwrap_err();
    assert!(error.is_instance_of::<TypeError>());
    assert!(Url::new("https://example.com").is_ok());
}

#[wasm_bindgen_test]
fn an_operation_that_throws_is_an_error() {
    let headers = Headers::new().unwrap();
    assert!(headers.try_append("a", "1").is_ok());
    let error = headers.try_append("not a name", "1").unwrap_err();
    assert!(error.is_instance_of::<TypeError>());
}

#[wasm_bindgen_test]
fn a_thrown_exception_is_the_interface() {
    assert_eq!(try_atob("YQ==").unwrap(), "a");
    let error = try_atob("%").unwrap_err();
    let error: DomException = error.dyn_into().unwrap();
    assert_eq!(error.name(), "InvalidCharacterError");
    assert_eq!(error.code(), 5.0);
}
