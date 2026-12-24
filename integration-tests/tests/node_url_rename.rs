#![cfg(target_arch = "wasm32")]

use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::node_url_rename::{file_url_to_path, Url};

#[wasm_bindgen_test]
fn test_renamed_class() {
    let url = Url::new("file:///tmp/a%20b").unwrap();
    assert_eq!(url.href(), "file:///tmp/a%20b");
    assert!(JsValue::from(url).is_instance_of::<Url>());
}

#[wasm_bindgen_test]
fn test_renamed_class_static() {
    assert!(Url::can_parse("https://example.com").unwrap());
    assert!(!Url::can_parse("not a url").unwrap());
}

#[wasm_bindgen_test]
fn test_renamed_function() {
    assert_eq!(file_url_to_path("file:///tmp/a%20b").unwrap(), "/tmp/a b");
}
