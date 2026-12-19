//! @ts-gen --ir dom/dom.tw --export URL URLSearchParams AbortSignal AbortController DOMTokenList Storage

#![cfg(target_arch = "wasm32")]

use js_sys::Object;
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_simple::{
    AbortController, AbortSignal, DomTokenList, Storage, Url,
};

// Node has neither interface, so each is installed before its bindings
// first read it. Neither has a constructor in WebIDL, so none is bound.
fn install() {
    js_sys::eval(
        "globalThis.DOMTokenList = class {
            #tokens = [];
            get length() { return this.#tokens.length; }
            add(...tokens) { this.#tokens.push(...tokens); }
            remove(...tokens) { this.#tokens = this.#tokens.filter(t => !tokens.includes(t)); }
            contains(token) { return this.#tokens.includes(token); }
            item(index) { return this.#tokens[index] ?? null; }
        };
        globalThis.Storage = class {
            #items = new Map();
            get length() { return this.#items.size; }
            getItem(key) { return this.#items.get(key) ?? null; }
            setItem(key, value) { this.#items.set(key, String(value)); }
            removeItem(key) { this.#items.delete(key); }
        };",
    )
    .unwrap();
}

#[wasm_bindgen_test]
fn an_interface_is_an_object() {
    let url = Url::new("https://example.com/").unwrap();
    assert!(url.is_instance_of::<Object>());
    let _: &Object = url.as_ref();
}

#[wasm_bindgen_test]
fn an_attribute_reads_and_writes() {
    let url = Url::new("https://example.com/path?q=1").unwrap();
    assert_eq!(url.pathname(), "/path");
    url.set_hash("top");
    assert_eq!(url.href(), "https://example.com/path?q=1#top");
    assert_eq!(url.origin().unwrap(), "https://example.com");
}

#[wasm_bindgen_test]
fn a_method_returns_an_interface() {
    let url = Url::new("https://example.com/?a=1&b=2").unwrap();
    let params = url.search_params();
    assert_eq!(params.get("b").as_deref(), Some("2"));
    assert_eq!(params.get("c"), None);
    assert!(params.has("a"));
}

#[wasm_bindgen_test]
fn a_static_method_has_no_receiver() {
    assert!(Url::can_parse("https://example.com/"));
    assert!(!Url::can_parse("example"));
    assert!(AbortSignal::abort().aborted());
    assert!(!AbortController::new().signal().aborted());
}

#[wasm_bindgen_test]
fn an_optional_or_union_argument_is_an_overload() {
    let base = Url::new("https://example.com/a/").unwrap();
    let from_str = Url::new_with_str_and_str("b", "https://example.com/a/").unwrap();
    let from_url = Url::new_with_str_and_url("b", &base).unwrap();
    assert_eq!(from_str.href(), "https://example.com/a/b");
    assert_eq!(from_url.href(), from_str.href());
    assert_eq!(Url::new_with_url(&base).unwrap().href(), base.href());
}

#[wasm_bindgen_test]
fn a_variadic_argument_is_a_slice() {
    install();
    let list: DomTokenList = js_sys::eval("new DOMTokenList()").unwrap().unchecked_into();
    list.add(&[JsValue::from("a"), JsValue::from("b")]).unwrap();
    list.add(&[]).unwrap();
    assert_eq!(list.length(), 2);
    assert!(list.contains("b"));
    list.remove(&[JsValue::from("a")]).unwrap();
    assert_eq!(list.item(0).as_deref(), Some("b"));
    assert_eq!(list.item(1), None);
}

#[wasm_bindgen_test]
fn a_named_property_is_read_through_its_methods() {
    install();
    let storage: Storage = js_sys::eval("new Storage()").unwrap().unchecked_into();
    storage.set_item("a", "1").unwrap();
    assert_eq!(storage.get_item("a").unwrap().as_deref(), Some("1"));
    assert_eq!(storage.length().unwrap(), 1);
    storage.remove_item("a").unwrap();
    assert_eq!(storage.get_item("a").unwrap(), None);
}
