//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

use js_sys::JsString;
use ts_gen_integration_tests::alias_unused_params_mono::{
    brand, default_return, defaults, erase, misc, ns, qualified_return, qualified_return_js_string,
    skip, skip_return, Branded, Chained, Chosen, Color, ColorAlias, Fetcher, Handler, Local, Pair,
    Partly, Skip, WithDefault,
};
use wasm_bindgen::JsValue;

// Compile-only, like `alias_unused_params`: per-monomorphization lowering
// passes an alias the same arguments, so dropped ones don't surface as
// `_js_string` variants either.
#[allow(dead_code)]
fn alias_unused_params_mono_compile() {
    let _: fn(&Branded<Local>) -> Result<(), JsValue> = brand;
    let _: fn(&JsValue) -> Result<Partly, JsValue> = erase;
    let _: fn(&Skip<String, bool>) -> Result<(), JsValue> = skip;
    let _: fn(
        &WithDefault<f64>,
        &Chained<f64>,
        &Pair<(), ()>,
        &Fetcher<String>,
        &ns::WithInner<String>,
        &Pair<(), ()>,
    ) -> Result<(), JsValue> = defaults;
    let _: fn() -> Result<WithDefault<f64>, JsValue> = default_return;
    let _: fn() -> Result<Skip<f64, bool>, JsValue> = skip_return;
    let _: fn(
        &Handler,
        ColorAlias,
        ns::ColorOf,
        Color,
        &Pair<Chosen<f64>, String>,
    ) -> Result<(), JsValue> = misc;
    let _: fn() -> Result<ns::WithInner<String>, JsValue> = qualified_return;
    let _: fn() -> Result<ns::WithInner<JsString>, JsValue> = qualified_return_js_string;
    let _: Option<WithDefault<f64>> = None::<Pair<f64, String>>;
    let _: Option<ColorAlias> = None::<Color>;
}
