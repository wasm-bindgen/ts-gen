#![cfg(target_arch = "wasm32")]

use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::web_sys_casing::{GpuSupportedLimits, Url2, VideoPixelFormat};

#[wasm_bindgen(inline_js = "export function keys(o) { return Object.keys(o).join(); }")]
extern "C" {
    fn keys(o: &JsValue) -> String;
}

/// `URL`, which a declared `Url` keeps its name from, is `Url2`, and
/// binds the JS class by `js_name` and `js_class`.
#[wasm_bindgen_test]
fn test_cased_class_binds_its_js_name() {
    let url = Url2::new("https://example.com/").unwrap();
    assert!(JsValue::from(url).is_instance_of::<Url2>());
    assert!(Url2::can_parse("https://example.com").unwrap());
    assert!(!Url2::can_parse("not a url").unwrap());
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

/// An arm is cased as a type is, and passes the literal it is of.
#[wasm_bindgen_test]
fn test_cased_arm_is_its_literal() {
    assert_eq!(JsValue::from(VideoPixelFormat::Bgra), "BGRA");
    assert_eq!(JsValue::from(VideoPixelFormat::I420a), "I420A");
    assert_eq!(JsValue::from(VideoPixelFormat::NotFound), "NOT_FOUND");
    assert_eq!(JsValue::from(VideoPixelFormat::Empty), "");
}
