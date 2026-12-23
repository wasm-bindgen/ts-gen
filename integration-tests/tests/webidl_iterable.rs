//! @ts-gen --ir dom/dom.tw --export Headers URLSearchParams DOMTokenList Blob

#![cfg(target_arch = "wasm32")]

use js_sys::{ArrayTuple, Iterator, JsString, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_iterable::{
    Blob, BlobPart, DomTokenList, Headers, UrlSearchParams,
};

// Node has no `DOMTokenList`.
fn install() {
    js_sys::eval(
        "globalThis.DOMTokenList = class {
            #tokens = [];
            add(...tokens) { this.#tokens.push(...tokens); }
            [Symbol.iterator]() { return this.#tokens.values(); }
        };",
    )
    .unwrap();
}

// An iterator of the web platform extends js-sys's, which yields any
// value.
fn strings(iterator: &Iterator) -> Vec<String> {
    let mut items = Vec::new();
    loop {
        let next = iterator.next().unwrap();
        if next.done() {
            return items;
        }
        items.push(next.value().as_string().unwrap());
    }
}

#[wasm_bindgen_test]
fn a_value_iterable_iterates_its_values() {
    install();
    let list: DomTokenList = js_sys::eval("new DOMTokenList()").unwrap().unchecked_into();
    list.add(&[JsValue::from("a"), JsValue::from("b")]).unwrap();
    let tokens: Vec<String> = (&list).into_iter().map(String::from).collect();
    assert_eq!(tokens, ["a", "b"]);
}

#[wasm_bindgen_test]
fn a_pair_iterable_yields_its_entries() {
    let headers = Headers::new().unwrap();
    headers.append("b", "2").unwrap();
    headers.append("a", "1").unwrap();
    assert_eq!(strings(&headers.keys()), ["a", "b"]);
    assert_eq!(strings(&headers.values()), ["1", "2"]);
    let entry = headers.entries().next().unwrap().value();
    let entry: ArrayTuple<(JsString, JsString)> = entry.unchecked_into();
    let (name, value) = entry.into_tuple();
    assert_eq!(
        (String::from(name), String::from(value)),
        ("a".into(), "1".into())
    );
    assert!(headers.iterator().next().unwrap().value().is_object());
}

#[wasm_bindgen_test]
fn a_pair_iterable_keeps_repeated_keys() {
    let params = UrlSearchParams::new_with_str("a=1&a=2").unwrap();
    assert_eq!(params.size(), 2);
    assert_eq!(strings(&params.values()), ["1", "2"]);
}

#[wasm_bindgen_test]
async fn an_async_iterable_yields_its_values() {
    let blob = Blob::new_with_blob_parts(&[BlobPart::from("abc")]);
    let chunks = blob.stream().values().unwrap();
    let mut bytes = Vec::new();
    loop {
        let next = JsFuture::from(chunks.next().unwrap()).await.unwrap();
        let next: js_sys::IteratorNext = next.unchecked_into();
        if next.done() {
            break;
        }
        bytes.extend(next.value().unchecked_into::<Uint8Array>().to_vec());
    }
    assert_eq!(bytes, b"abc");
}
