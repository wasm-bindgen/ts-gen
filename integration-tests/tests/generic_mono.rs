//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

use js_sys::{Array, ArrayTuple, Function, JsString, Map, Uint8Array};
use wasm_bindgen::convert::{FromWasmAbi, IntoWasmAbi, OptionFromWasmAbi};
use wasm_bindgen::JsValue;

use ts_gen_integration_tests::generic_mono::{
    identity, parse_string, parse_string_js_string, roundtrip_boolean, roundtrip_number,
    EvaluationDetails, Flags, Holder, Pair, Store, TypedArrayOptions,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// signature coverage rather than runtime `wasm_bindgen_test` cases.
#[allow(dead_code)]
async fn generic_mono_signatures_compile(flags: &Flags, js_string: &JsString) {
    let holder: Holder<f64> = Holder::new(1.0).unwrap();
    let _: Result<f64, JsValue> = holder.get();
    let _: Result<(), JsValue> = holder.set(2.0);
    let holder: Holder<String> = Holder::new(String::from("value")).unwrap();
    let _: Result<String, JsValue> = holder.get();

    let _: Result<f64, JsValue> = identity(1.0);
    let _: Result<JsString, JsValue> = identity(js_string.clone());
    let _: Result<JsValue, JsValue> = identity(JsValue::NULL);
    let _: Pair<f64, bool> = Pair::new(1.0, true);

    let _: Result<String, JsValue> = flags.get_string_value("borrowed").await;
    let _: Result<String, JsValue> = flags.get_string_value(String::from("owned")).await;
    let _: Result<String, JsValue> = flags.get_string_value(js_string).await;
    let _: Result<String, JsValue> = flags.get_string_value(js_string.clone()).await;

    let _: Result<JsString, JsValue> = flags.get_string_value_js_string("default").await;
    let _: Result<EvaluationDetails<String>, JsValue> = flags.get_string_details("default").await;
    let _: Result<EvaluationDetails<JsString>, JsValue> =
        flags.get_string_details_js_string("default").await;
    let _: Result<EvaluationDetails<bool>, JsValue> = flags.get_boolean_details(false).await;
    let _: Result<EvaluationDetails<f64>, JsValue> = flags.get_number_details(0.0).await;
    let _: Result<Option<String>, JsValue> = flags.get_nullable_string("default").await;
    let _: Result<Option<JsString>, JsValue> = flags.get_nullable_string_js_string("default").await;
    let _: Result<Pair<String, String>, JsValue> = flags.get_string_pair("default").await;
    let _: Result<Pair<JsString, JsString>, JsValue> =
        flags.get_string_pair_js_string("default").await;

    let _: Result<Vec<String>, JsValue> = flags.get_string_array().await;
    let _: Result<Array<JsString>, JsValue> = flags.get_string_array_js_string().await;
    let _: Result<Map<JsString, JsString>, JsValue> = flags.get_string_map().await;
    let _: Result<ArrayTuple<(JsString, JsString)>, JsValue> = flags.get_string_tuple().await;
    let _: Result<Function<fn(JsString) -> JsString>, JsValue> = flags.get_string_callback().await;
    let _: Result<bool, JsValue> = flags.compare_strings("left", js_string.clone());

    let _: Result<String, js_sys::TypeError> = parse_string("borrowed");
    let _: Result<String, js_sys::TypeError> = parse_string(String::from("owned"));
    let _: Result<String, js_sys::TypeError> = parse_string(js_string);
    let _: Result<String, js_sys::TypeError> = parse_string(js_string.clone());
    let _: Result<JsString, js_sys::TypeError> = parse_string_js_string("borrowed");
    let _: Result<JsString, js_sys::TypeError> = parse_string_js_string(String::from("owned"));
    let _: Result<JsString, js_sys::TypeError> = parse_string_js_string(js_string);
    let _: Result<JsString, js_sys::TypeError> = parse_string_js_string(js_string.clone());

    let _: Result<bool, JsValue> = roundtrip_boolean(false);
    let _: Result<f64, JsValue> = roundtrip_number(0.0);

    let _ = EvaluationDetails::<bool>::new("flag", false);
    let _ = EvaluationDetails::<bool>::new(String::from("flag"), false);
    let _ = EvaluationDetails::<bool>::new(js_string, false);
    let _ = EvaluationDetails::<bool>::new(js_string.clone(), false);

    let bytes = Uint8Array::new_with_length(1);
    let _ = TypedArrayOptions::new(&bytes);
    let _ = TypedArrayOptions::builder(&bytes).extra(&bytes).build();
}

// A generic caller needs exactly the bounds the declarations state.
#[allow(dead_code)]
async fn generic_mono_bounds_are_declared<T>(holder: &Holder<T>, store: &Store<T>, value: T)
where
    T: FromWasmAbi + IntoWasmAbi + OptionFromWasmAbi + 'static,
{
    let _: Result<(), JsValue> = holder.set(value);
    let _: Result<T, JsValue> = holder.get();
    let _: Result<Option<T>, JsValue> = store.find("key");
    let _: Result<T, JsValue> = store.load().await;
    let _: Result<Holder<T>, JsValue> = store.load_holder().await;
}
