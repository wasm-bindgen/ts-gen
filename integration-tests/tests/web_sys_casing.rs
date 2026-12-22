#![cfg(target_arch = "wasm32")]

use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::web_sys_casing::{GpuSupportedLimits, Url};

#[wasm_bindgen(inline_js = "export function keys(o) { return Object.keys(o).join(); }")]
extern "C" {
    fn keys(o: &JsValue) -> String;
}

/// `URL` is `Url`, and binds the JS class by `js_name` and `js_class`.
#[wasm_bindgen_test]
fn test_cased_class_binds_its_js_name() {
    let url = Url::new("https://example.com/").unwrap();
    assert!(JsValue::from(url).is_instance_of::<Url>());
    assert!(Url::can_parse("https://example.com"));
    assert!(!Url::can_parse("not a url"));
}

#[wasm_bindgen_test]
fn test_cased_member_binds_its_js_name() {
    let limits = GpuSupportedLimits::builder()
        .max_texture_dimension_2d(8.0)
        .build();
    assert_eq!(limits.max_texture_dimension_2d(), Some(8.0));
    assert_eq!(limits.max_texture_dimension_3d(), None);
    assert_eq!(keys(&limits), "maxTextureDimension2D");
}
