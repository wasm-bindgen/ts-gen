//! @ts-gen --fallible
#![cfg(target_arch = "wasm32")]

// Element access no `.d.ts` lowers to, from the IR written by hand in
// `ir/index-forms.tw`: `delete o[k]`, the access of a class's own
// properties, a write and a delete that throw, and a promise read.
use js_sys::TypeError;
use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::index_forms::*;

// The IR has no backing module, so the globals are installed before the
// bindings first read them. A `Shelf` is a `Proxy` over what it holds,
// which refuses the key `locked`.
fn install() {
    js_sys::eval(
        "globalThis.Shelf ??= class Shelf {
            constructor() {
                const held = new Map();
                const refuse = (key) => {
                    if (key === 'locked') throw new TypeError('locked');
                };
                return new Proxy(this, {
                    get: (_, key) => (key === 'size' ? held.size : held.get(key)),
                    set: (_, key, value) => (refuse(key), held.set(key, value), true),
                    deleteProperty: (_, key) => (refuse(key), held.delete(key), true),
                });
            }
        };
        globalThis.makeBag ??= () => ({ kept: 'one', later: Promise.resolve('soon') });",
    )
    .unwrap();
}

#[wasm_bindgen_test]
fn a_plain_object_is_read_written_and_deleted_from() {
    install();
    let bag = make_bag();
    assert_eq!(bag.at("kept").as_deref(), Some("one"));
    assert_eq!(bag.at("missing"), None);

    bag.set_at("added", "two");
    assert_eq!(bag.at("added").as_deref(), Some("two"));

    bag.remove_at("kept");
    assert_eq!(bag.at("kept"), None);
    assert_eq!(js_sys::Object::keys(&bag).length(), 2);
}

#[wasm_bindgen_test]
async fn a_promise_read_is_awaited() {
    install();
    assert_eq!(make_bag().pending("later").await.unwrap(), "soon");
}

#[wasm_bindgen_test]
fn a_proxy_traps_each_access() {
    install();
    let shelf = Shelf::new().unwrap();
    assert_eq!(shelf.at("a"), None);

    shelf.set_at("a", "first").unwrap();
    shelf.set_at("b", "second").unwrap();
    assert_eq!(shelf.at("a").as_deref(), Some("first"));
    assert_eq!(shelf.size(), 2.0);

    shelf.remove_at("a").unwrap();
    assert_eq!(shelf.at("a"), None);
    assert_eq!(shelf.size(), 1.0);
}

#[wasm_bindgen_test]
fn a_write_and_a_delete_that_throw_are_errors() {
    install();
    let shelf = Shelf::new().unwrap();
    let thrown = shelf.set_at("locked", "x").unwrap_err();
    assert_eq!(thrown.unchecked_into::<TypeError>().message(), "locked");

    let thrown = shelf.remove_at("locked").unwrap_err();
    assert!(thrown.is_instance_of::<TypeError>());
    assert_eq!(shelf.size(), 0.0);
}

#[wasm_bindgen_test]
fn a_static_access_is_of_the_class() {
    install();
    assert_eq!(Shelf::at_static("count"), None);

    Shelf::set_at_static("count", 3.0);
    assert_eq!(Shelf::at_static("count"), Some(3.0));

    Shelf::remove_at_static("count");
    assert_eq!(Shelf::at_static("count"), None);
}
