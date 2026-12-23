//! @ts-gen --ir dom/dom.tw --export Headers URLSearchParams

#![cfg(target_arch = "wasm32")]

use js_sys::{JsString, Object};
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_record::{Headers, UrlSearchParams};

fn record(object: &str) -> Object<JsString> {
    js_sys::eval(object).unwrap().unchecked_into()
}

#[wasm_bindgen_test]
fn a_record_argument_is_an_object_of_its_values() {
    let headers = Headers::new_with_record(&record("({ a: '1', b: '2' })")).unwrap();
    assert_eq!(headers.get("a").unwrap().as_deref(), Some("1"));
    assert_eq!(headers.get("b").unwrap().as_deref(), Some("2"));
    let params = UrlSearchParams::new_with_record(&record("({ q: 'x y' })")).unwrap();
    assert_eq!(params.to_string(), "q=x+y");
}
