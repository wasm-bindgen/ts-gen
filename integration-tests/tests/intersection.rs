#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::intersection::{
    Both, Conditional, Derived, Ext, Fetcher, GenericStub, GetOptions, Provider, Refined, Shelf,
    Store, StoreOptions, Stub, Unknown, Unrelated,
};
use wasm_bindgen::{JsCast, JsValue};

// Compile-only coverage that the `extends` chains synthesised from
// intersections are accepted by wasm-bindgen and deref to their parents.
#[allow(dead_code)]
async fn intersection_bindings_compile(
    store: &Store,
    stub: &Stub,
    generic_stub: &GenericStub<JsValue>,
    derived: &Derived,
    shelf: &Shelf,
) {
    let refined = StoreOptions::new(&Conditional::new());
    let _: Option<String> = refined.range();
    let _ = store.get_with_store_options("k", &refined).await;
    let _ = store.get_with_get_options("k", &refined).await;
    let _: &GetOptions = &refined;

    let alias = Refined::new(&Conditional::new());
    let _: Conditional = alias.only_if();

    store.refine(derived).unwrap();
    // The member that is every other is the one written, listed first or
    // not; with none, a write is untyped.
    store.covered(derived).unwrap();
    store.covered_with_again(derived, derived).unwrap();
    shelf.set_top(derived);
    let _: Derived = shelf.top();
    let _: Derived = Shelf::spare();
    Shelf::set_spare(derived);
    Shelf::set_odd(derived);
    store.unrelated(derived).unwrap();
    store.same(derived).unwrap();
    store.generic(derived).unwrap();
    store.primitive("x").unwrap();
    store.anything(&JsValue::NULL).unwrap();

    // Deref reaches the first parent; the rest through AsRef.
    let both: &Both = &JsValue::NULL.unchecked_into();
    let _: &Derived = both;
    let unrelated: &Unrelated = both.as_ref();
    let _: String = unrelated.other();

    let _: String = stub.id();
    let fetcher: &Fetcher = stub;
    let _ = fetcher.fetch("x").await;

    let unknown: &Unknown = &JsValue::NULL.unchecked_into();
    let _: String = unknown.id();
    let _: &Fetcher = unknown.as_ref();
    let ext = Ext::builder().extra("x").build();
    let _: &js_sys::Date = &ext;

    let _: String = generic_stub.id();
    let provider: &Provider<JsValue> = generic_stub;
    let _ = provider.call();
    let fetcher: &Fetcher = generic_stub.as_ref();
    let _ = fetcher.fetch("x").await;
}

// A generic first parent (`Provider<T>`) no longer rules out `Eq`.
#[allow(dead_code)]
fn generic_parent_is_eq(a: &GenericStub<JsValue>, b: &GenericStub<JsValue>) -> bool {
    fn eq<T: Eq>(a: &T, b: &T) -> bool {
        a == b
    }
    eq(a, b)
}
