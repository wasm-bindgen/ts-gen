#![cfg(target_arch = "wasm32")]

use js_sys::JsString;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::iterables::{lines, KeyValueStore, Pairs, Rows, Table};

// The fixture has no backing module, so the globals are installed before
// the bindings first read them.
fn install() {
    js_sys::eval(
        "globalThis.Pairs = class extends Map {};
        globalThis.Rows = class extends Array {};
        globalThis.lines = () => new Set(['one', 'two']);
        globalThis.Table = class extends Map {
            sorted() { return [...this.keys()].sort().values(); }
            distinct() { return new Set(this.values()).values(); }
            cursor() { return this.keys(); }
        };",
    )
    .unwrap();
}

#[wasm_bindgen_test]
fn a_reference_iterates_what_the_iterator_yields() {
    install();
    let pairs = Pairs::new().unwrap();
    pairs.set("a", 1.0).unwrap();
    pairs.set("b", 2.0).unwrap();
    let mut seen = Vec::new();
    for (key, value) in &pairs {
        seen.push((String::from(key), value.value_of()));
    }
    assert_eq!(seen, [("a".to_string(), 1.0), ("b".to_string(), 2.0)]);

    let rows = Rows::new(&JsString::from("x"), &JsString::from("y")).unwrap();
    let rows: Vec<JsString> = (&rows).into_iter().collect();
    assert_eq!(rows, ["x", "y"]);

    let lines: Vec<String> = lines().unwrap().into_iter().map(String::from).collect();
    assert_eq!(lines, ["one", "two"]);
}

#[wasm_bindgen_test]
fn a_built_in_iterator_object_is_an_iterator() {
    install();
    let table = Table::new().unwrap();
    table.set("b", 1.0).unwrap();
    table.set("a", 1.0).unwrap();
    let mut seen = Vec::new();
    for (key, value) in &table {
        seen.push((String::from(key), value.value_of()));
    }
    assert_eq!(seen, [("b".to_string(), 1.0), ("a".to_string(), 1.0)]);

    let first: JsString = table.sorted().unwrap().next().unwrap().value();
    assert_eq!(first, "a");
    let distinct = table.distinct().unwrap();
    assert_eq!(distinct.next().unwrap().value().value_of(), 1.0);
    assert!(distinct.next().unwrap().done());

    // A type that extends one has its `next()`.
    let cursor = table.cursor().unwrap();
    assert_eq!(
        cursor.next().unwrap().value().as_string().as_deref(),
        Some("b")
    );
}

// Compile-only: a synthesized `Iterable<T>` wrapper iterates the same way.
#[allow(dead_code)]
fn wrappers_iterate(store: &KeyValueStore) {
    for (key, value) in &store.list().unwrap() {
        let _: (JsString, wasm_bindgen::JsValue) = (key, value);
    }
}
