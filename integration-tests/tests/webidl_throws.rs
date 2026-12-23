//! @ts-gen --ir dom/dom.tw --export URL Headers atob DOMException

#![cfg(target_arch = "wasm32")]

use js_sys::TypeError;
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_throws::{atob, DomException, Headers, Url};

#[wasm_bindgen_test]
fn a_constructor_that_throws_is_an_error() {
    let error = Url::new("example").unwrap_err();
    assert!(error.is_instance_of::<TypeError>());
    assert!(Url::new("https://example.com").is_ok());
}

#[wasm_bindgen_test]
fn an_operation_that_throws_is_an_error() {
    let headers = Headers::new().unwrap();
    assert!(headers.append("a", "1").is_ok());
    let error = headers.append("not a name", "1").unwrap_err();
    assert!(error.is_instance_of::<TypeError>());
}

#[wasm_bindgen_test]
fn a_write_that_throws_is_an_error() {
    let url = Url::new("https://example.com/a").unwrap();
    let error = url.set_href("example").unwrap_err();
    assert!(error.is_instance_of::<TypeError>());
    assert_eq!(url.href(), "https://example.com/a");
    assert!(url.set_href("https://example.org/b").is_ok());
    assert_eq!(url.href(), "https://example.org/b");
}

// `dom/throws.txt` lists none of them.
#[wasm_bindgen_test]
fn what_no_list_names_is_no_result() {
    let _: bool = Url::can_parse("example");
    let _: Vec<String> = Headers::new().unwrap().get_set_cookie();
    let _: () = Url::new("https://example.com").unwrap().set_hash("top");
}

#[wasm_bindgen_test]
#[allow(deprecated)]
fn a_thrown_exception_is_the_interface() {
    assert_eq!(atob("YQ==").unwrap(), "a");
    let error = atob("%").unwrap_err();
    let error: DomException = error.dyn_into().unwrap();
    assert_eq!(error.name(), "InvalidCharacterError");
    assert_eq!(error.code(), 5);
}
