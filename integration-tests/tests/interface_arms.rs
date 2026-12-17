#![cfg(target_arch = "wasm32")]

// An interface that extends a class, read in a union with it: a value is
// the interface by the properties it adds, and what has none of them is
// the class. `Parcel` is a class of the runtime here, and `Ghost` is one
// the runtime never defines, as workerd has no `R2Object`: its values are
// plain objects, and the class arm takes what the interface doesn't.
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::*;

use ts_gen_integration_tests::interface_arms::*;

// The fixture has no backing module, so the globals are installed before
// the bindings first read them.
fn install() -> Depot {
    js_sys::eval(
        "globalThis.Parcel = class Parcel {
            constructor(key) { this.key = key; this.size = key.length; }
        };
        // The properties are getters of the prototype, as a runtime's are.
        class Body extends globalThis.Parcel {
            get body() { return `body of ${this.key}`; }
            get bodyUsed() { return false; }
            get range() { return null; }
            text() { return this.body; }
        }
        const ghost = (key) => ({ key });
        const ghostBody = (key) => ({ key, body: `body of ${key}`, bodyUsed: false });
        const pick = (key, whole, bare) =>
            key === 'none' ? null : key.startsWith('body') ? whole(key) : bare(key);
        const parcel = (key) => pick(key, (k) => new Body(k), (k) => new globalThis.Parcel(k));
        const sent = { status: 'sent', at: 4 };
        const lost = { status: 'lost', reason: 'rain' };
        const depot = {
            get: parcel,
            head: parcel,
            fetch: async (key) => parcel(key),
            find: (key) => (key === 'text' ? 'a string' : parcel(key)),
            ghost: (key) => pick(key, ghostBody, ghost),
            haunt: async (key) => pick(key, ghostBody, ghost),
            note: (key) => Object.assign(new globalThis.Parcel(key), { note: 'fragile' }),
            track: (key) => (key === 'sent' ? sent : lost),
            trace: (key) =>
                key === 'sent' ? sent : key === 'lost' ? lost : key === 'count' ? 7 : parcel(key),
        };
        globalThis.depot = () => depot;",
    )
    .unwrap();
    depot()
}

fn parcel(read: Option<DepotGetResult>) -> String {
    match read {
        Some(DepotGetResult::ParcelBody(body)) => {
            // The interface's own members, and its class's through `Deref`.
            assert!(!body.body_used());
            assert_eq!(body.range(), None);
            format!("body:{}:{}:{}", body.key(), body.body(), body.text())
        }
        Some(DepotGetResult::Parcel(parcel)) => format!("parcel:{}", parcel.key()),
        None => "none".into(),
    }
}

fn ghost(read: Option<DepotGhostResult>) -> String {
    match read {
        Some(DepotGhostResult::GhostBody(body)) => format!("body:{}:{}", body.key(), body.body()),
        Some(DepotGhostResult::Ghost(ghost)) => format!("ghost:{}", ghost.key()),
        None => "none".into(),
    }
}

#[wasm_bindgen_test]
fn a_body_is_the_interface_and_a_plain_object_its_class() {
    let depot = install();
    assert_eq!(
        parcel(depot.get("body-1")),
        "body:body-1:body of body-1:body of body-1"
    );
    assert_eq!(parcel(depot.get("plain")), "parcel:plain");
    assert_eq!(parcel(depot.get("none")), "none");
    assert_eq!(
        parcel(depot.try_get("body-2").unwrap()),
        "body:body-2:body of body-2:body of body-2"
    );
}

// `Parcel | ParcelBody` is tested as `ParcelBody | Parcel` is.
#[wasm_bindgen_test]
fn the_interface_is_tested_first_however_the_union_is_written() {
    let depot = install();
    assert!(
        matches!(depot.head("body"), DepotHeadResult::ParcelBody(b) if b.body() == "body of body")
    );
    assert!(matches!(depot.head("plain"), DepotHeadResult::Parcel(p) if p.key() == "plain"));
}

#[wasm_bindgen_test]
async fn an_awaited_value_is_told_apart_too() {
    let depot = install();
    let body = depot.fetch("body").await.unwrap();
    assert!(matches!(body, Some(DepotFetchResult::ParcelBody(b)) if b.text() == "body of body"));
    let plain = depot.fetch("plain").await.unwrap();
    assert!(matches!(plain, Some(DepotFetchResult::Parcel(p)) if p.key() == "plain"));
    assert!(depot.fetch("none").await.unwrap().is_none());
}

#[wasm_bindgen_test]
fn a_primitive_arm_stands_beside_the_two() {
    let depot = install();
    assert!(matches!(depot.find("text"), DepotFindResult::String(s) if s == "a string"));
    assert!(matches!(depot.find("body"), DepotFindResult::ParcelBody(_)));
    assert!(matches!(depot.find("plain"), DepotFindResult::Parcel(p) if p.size() == 5.0));
}

// What workerd hands out: an object of no class the runtime names.
#[wasm_bindgen_test]
fn a_class_the_runtime_lacks_takes_what_its_interface_does_not() {
    let depot = install();
    let ghost_class = js_sys::eval("typeof Ghost").unwrap();
    assert_eq!(ghost_class.as_string().as_deref(), Some("undefined"));
    assert_eq!(ghost(depot.ghost("body")), "body:body:body of body");
    assert_eq!(ghost(depot.ghost("plain")), "ghost:plain");
    assert_eq!(ghost(depot.ghost("none")), "none");
}

#[wasm_bindgen_test]
async fn an_awaited_value_of_a_class_the_runtime_lacks() {
    let depot = install();
    let body = depot.haunt("body").await.unwrap();
    assert!(matches!(body, Some(DepotHauntResult::GhostBody(b)) if b.body() == "body of body"));
    let plain = depot.haunt("plain").await.unwrap();
    assert!(matches!(plain, Some(DepotHauntResult::Ghost(g)) if g.key() == "plain"));
    assert!(depot.haunt("none").await.unwrap().is_none());
}

// The test is the type's own, so a cast checks it.
#[wasm_bindgen_test]
fn a_cast_tests_for_the_properties() {
    let depot = install();
    let body: JsValue = match depot.head("body") {
        DepotHeadResult::ParcelBody(body) => body.into(),
        DepotHeadResult::Parcel(_) => panic!("expected the interface"),
    };
    let plain: JsValue = match depot.head("plain") {
        DepotHeadResult::Parcel(parcel) => parcel.into(),
        DepotHeadResult::ParcelBody(_) => panic!("expected the class"),
    };
    assert!(body.has_type::<ParcelBody>());
    assert!(body.has_type::<Parcel>());
    assert!(!plain.has_type::<ParcelBody>());
    assert!(plain.has_type::<Parcel>());
    assert!(plain.dyn_ref::<ParcelBody>().is_none());
    // A property that is there with no value is there.
    let empty = js_sys::eval("({ body: undefined, bodyUsed: undefined })").unwrap();
    assert!(empty.has_type::<GhostBody>());
    let half = js_sys::eval("({ body: '' })").unwrap();
    assert!(!half.has_type::<GhostBody>());
    assert!(!JsValue::NULL.has_type::<GhostBody>());
    assert!(!JsValue::from_str("body").has_type::<GhostBody>());
    assert!(JsValue::from(Sent::new(1.0)).has_type::<Sent>());
    assert!(!JsValue::from(Sent::new(1.0)).has_type::<Lost>());
}

#[wasm_bindgen_test]
fn a_literal_property_tells_interfaces_apart() {
    let depot = install();
    assert!(matches!(depot.track("sent"), DepotTrackResult::Sent(s) if s.at() == 4.0));
    assert!(matches!(depot.track("lost"), DepotTrackResult::Lost(l) if l.reason() == "rain"));
    assert!(matches!(depot.trace("sent"), DepotTraceResult::Sent(_)));
    assert!(matches!(depot.trace("lost"), DepotTraceResult::Lost(_)));
    assert!(matches!(depot.trace("count"), DepotTraceResult::F64(n) if n == 7.0));
    assert!(matches!(depot.trace("plain"), DepotTraceResult::Parcel(p) if p.key() == "plain"));
}

// `ParcelNote` adds nothing a value can be tested for, so its values read
// as the class, which the lowering warns of.
#[wasm_bindgen_test]
fn an_interface_that_adds_nothing_required_reads_as_its_class() {
    let depot = install();
    assert!(matches!(depot.note("a"), DepotNoteResult::Parcel(p) if p.key() == "a"));
}
