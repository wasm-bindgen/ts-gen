//! @ts-gen --ir workers/workers.tw --export Headers URL Response KVNamespace structuredClone

#![cfg(target_arch = "wasm32")]

use js_sys::{ArrayTuple, JsString, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::workers_types::{
    structured_clone, Headers, KvNamespace, ReadableStream, Response, Url,
};

// Node has no KV: a binding is an object of the methods workerd gives it.
fn kv() -> KvNamespace {
    js_sys::eval(
        "(() => {
            const store = new Map();
            return {
                async get(key) { return store.has(key) ? store.get(key) : null; },
                async put(key, value) { store.set(key, value); },
            };
        })()",
    )
    .unwrap()
    .unchecked_into()
}

#[wasm_bindgen_test]
fn an_iterator_is_typed_by_what_it_yields() {
    let headers = Headers::new().unwrap();
    headers.append("b", "2").unwrap();
    headers.append("a", "1").unwrap();
    let keys = headers.keys();
    let key: JsString = keys.next().unwrap().value();
    assert_eq!(String::from(key), "a");
    let key: JsString = keys.next().unwrap().value();
    assert_eq!(String::from(key), "b");
    assert!(keys.next().unwrap().done());
    let entry: ArrayTuple<(JsString, JsString)> = headers.entries().next().unwrap().value();
    let (name, value) = entry.into_tuple();
    assert_eq!(
        (String::from(name), String::from(value)),
        ("a".into(), "1".into())
    );
}

#[wasm_bindgen_test]
fn a_class_reads_what_it_was_constructed_with() {
    let url = Url::new("https://example.com/path?q=1").unwrap();
    assert_eq!(url.pathname(), "/path");
    let params = url.search_params();
    assert_eq!(params.get("q").as_deref(), Some("1"));
    assert_eq!(params.get("none"), None);
}

#[wasm_bindgen_test]
fn a_type_parameter_of_a_function_is_the_callers() {
    let copy: JsString = structured_clone(JsString::from("text")).unwrap();
    assert_eq!(String::from(copy), "text");
    assert_eq!(structured_clone(4.5).unwrap(), 4.5);
}

#[wasm_bindgen_test]
async fn a_promise_is_awaited_as_its_value() {
    let response = Response::new_with_str("body").unwrap();
    assert_eq!(response.status(), 200.0);
    assert_eq!(response.text().await.unwrap(), "body");
}

#[wasm_bindgen_test]
async fn a_stream_reads_the_chunks_it_is_typed_by() {
    let response = Response::new_with_str("hi").unwrap();
    let body: ReadableStream<Uint8Array> = response.body().unwrap().unchecked_into();
    let reader = body.get_reader().unwrap();
    let chunk = reader.read().await.unwrap();
    assert!(!chunk.done());
    assert_eq!(chunk.value().unwrap().to_vec(), b"hi");
    assert!(reader.read().await.unwrap().done());
}

#[wasm_bindgen_test]
async fn a_binding_of_a_feature_is_called_through() {
    let kv = kv();
    assert_eq!(kv.get("key").await.unwrap(), None);
    kv.put("key", "value").await.unwrap();
    assert_eq!(kv.get("key").await.unwrap().as_deref(), Some("value"));
}
