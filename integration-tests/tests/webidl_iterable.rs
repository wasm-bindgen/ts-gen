//! @ts-gen --ir dom/dom.tw --export Headers URLSearchParams ReadableStream Blob

#![cfg(target_arch = "wasm32")]

use js_sys::{ArrayTuple, AsyncIterator, Iterator, JsString, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_iterable::{Blob, BlobPart, Headers, UrlSearchParams};

// An iterator of the web platform is std's `IteratorObject`, which js-sys
// doesn't declare, so it's read as js-sys's `Iterator` here.
fn collect<T: JsCast>(iterator: impl JsCast) -> Vec<T> {
    let iterator: Iterator = iterator.unchecked_into();
    #[cfg(not(js_sys_unstable_apis))]
    let items = iterator.into_iter().map(Result::unwrap);
    #[cfg(js_sys_unstable_apis)]
    let items = iterator.into_iter();
    items.map(JsCast::unchecked_into).collect()
}

#[wasm_bindgen_test]
fn a_pair_iterable_yields_its_entries() {
    let headers = Headers::new().unwrap();
    headers.append("b", "2");
    headers.append("a", "1");
    let names: Vec<JsString> = collect(headers.keys());
    assert_eq!(names, ["a", "b"]);
    let values: Vec<JsString> = collect(headers.values());
    assert_eq!(values, ["1", "2"]);
    let entries: Vec<ArrayTuple<(JsString, JsString)>> = collect(headers.entries());
    let (name, value) = entries[1].clone().into_tuple();
    assert_eq!(
        (String::from(name), String::from(value)),
        ("b".into(), "2".into())
    );
    assert_eq!(collect::<JsValue>(headers.iterator()).len(), 2);
}

#[wasm_bindgen_test]
fn a_pair_iterable_keeps_repeated_keys() {
    let params = UrlSearchParams::new_with_str("a=1&a=2").unwrap();
    assert_eq!(params.size(), 2.0);
    let values: Vec<JsString> = collect(params.values());
    assert_eq!(values, ["1", "2"]);
}

#[wasm_bindgen_test]
async fn an_async_iterable_yields_its_values() {
    let blob = Blob::new_with_blob_parts(&[BlobPart::from("abc")]).unwrap();
    let chunks: AsyncIterator = blob.stream().values().unchecked_into();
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
