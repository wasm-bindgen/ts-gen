#![cfg(target_arch = "wasm32")]

// An interface read in a union with what it extends: a value is the
// interface by the properties it adds, and what has none of them is what
// it extends. `Parcel` is a class of the runtime here, and `Pallet` an
// interface, as `R2Object` is to `R2ObjectBody`: its values are plain
// objects.
use wasm_bindgen::convert::TryFromJsValue;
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
        const pallet = (key) => ({ key, size: key.length });
        const palletBody = (key) => ({
            ...pallet(key),
            body: `body of ${key}`,
            bodyUsed: false,
            text() { return this.body; },
        });
        const pick = (key, whole, bare) =>
            key === 'none' ? null : key.startsWith('body') ? whole(key) : bare(key);
        const parcel = (key) => pick(key, (k) => new Body(k), (k) => new globalThis.Parcel(k));
        // A class of its own with the properties `ParcelBody` adds.
        globalThis.Reply = class Reply {
            get body() { return 'a reply'; }
            get bodyUsed() { return true; }
            get status() { return 200; }
        };
        globalThis.ParcelError = class ParcelError extends Error {
            get code() { return 7; }
        };
        const having = (key, props) => Object.assign(new globalThis.Parcel(key), props);
        const bytes = (key) =>
            key === 'buffer'
                ? new ArrayBuffer(4)
                : key === 'view'
                  ? new Uint8Array(3)
                  : key === 'sized'
                    ? having(key, { byteLength: 5 })
                    : new globalThis.Parcel(key);
        globalThis.store = {
            Crate: class Crate {
                constructor(key) { this.key = key; }
            },
        };
        const crate = (key, props) => Object.assign(new globalThis.store.Crate(key), props);
        const sent = { status: 'sent', at: 4 };
        const lost = { status: 'lost', reason: 'rain' };
        const depot = {
            get: parcel,
            head: parcel,
            fetch: async (key) => parcel(key),
            find: (key) => (key === 'text' ? 'a string' : parcel(key)),
            load: async (key) => pick(key, palletBody, pallet),
            peek: (key) => pick(key, palletBody, pallet),
            note: (key) => Object.assign(new globalThis.Parcel(key), { note: 'fragile' }),
            track: (key) => (key === 'sent' ? sent : lost),
            trace: (key) =>
                key === 'sent' ? sent : key === 'lost' ? lost : key === 'count' ? 7 : parcel(key),
            reply: (key) => (key === 'reply' ? new globalThis.Reply() : parcel(key)),
            row: (key) => (key === 'list' ? ['a', 'b'] : having(key, { length: 2 })),
            call: (key) =>
                key === 'call' ? function named(a, b) { return 'called'; } : having(key, { name: key, length: 2 }),
            later: (key) => (key === 'later' ? Promise.resolve('late') : having(key, { then: 3 })),
            bytes: (key) => (key === 'bytes' ? new Uint8Array(3) : having(key, { byteLength: 5 })),
            buffer: (key) =>
                key === 'buffer'
                    ? new ArrayBuffer(4)
                    : key === 'sized'
                      ? having(key, { byteLength: 5 })
                      : new globalThis.Parcel(key),
            failed: (key) =>
                key === 'denied'
                    ? Object.assign(new globalThis.ParcelError('no'), { reason: 'denied' })
                    : key === 'parcel'
                      ? new globalThis.ParcelError('lost')
                      : new Error('plain'),
            flag: (key) => (key === 'flag' ? having(key, { true: true }) : new globalThis.Parcel(key)),
            signed: (key) =>
                key === 'signed' ? having(key, { kind: 'signed' }) : new globalThis.Parcel(key),
            stamped: (key) =>
                key === 'stamped'
                    ? having(key, { status: 'sent', at: 4, stamp: 'paid' })
                    : key === 'sent'
                      ? having(key, { status: 'sent', at: 4 })
                      : new globalThis.Parcel(key),
            view: bytes,
            window: bytes,
            chunk: bytes,
            verdict: (key) =>
                key === 'ok'
                    ? { ok: true, code: 0 }
                    : key === 'failed'
                      ? { ok: false, code: -1 }
                      : new globalThis.Parcel(key),
            sealed: (key) => (key === 'open' ? crate(key, {}) : crate(key, { seal: key })),
            listed: (key) =>
                key === 'listed'
                    ? crate(key, { seal: 'wax', contents: ['a', 'b'] })
                    : key === 'open'
                      ? crate(key, {})
                      : crate(key, { seal: key }),
            tagged: (key) =>
                key === 'tag' ? { $ref: 'tag', _: 1, 'ünï': 'é' } : new globalThis.Parcel(key),
            graded: (key) =>
                key === 'pass'
                    ? { grade: 'pass', score: 9 }
                    : key === 'fail'
                      ? { grade: 'fail' }
                      : { grade: 'pass', score: 'high' },
        };
        globalThis.depot = () => depot;",
    )
    .unwrap();
    depot().unwrap()
}

fn parcel(read: Option<DepotGetResult>) -> String {
    match read {
        Some(DepotGetResult::ParcelBody(body)) => {
            // The interface's own members, and its class's through `Deref`.
            assert!(!body.body_used());
            assert_eq!(body.range(), None);
            format!(
                "body:{}:{}:{}",
                body.key(),
                body.body(),
                body.text().unwrap()
            )
        }
        Some(DepotGetResult::Parcel(parcel)) => format!("parcel:{}", parcel.key()),
        None => "none".into(),
    }
}

#[wasm_bindgen_test]
fn a_body_is_the_interface_and_a_plain_object_its_class() {
    let depot = install();
    assert_eq!(
        parcel(depot.get("body-1").unwrap()),
        "body:body-1:body of body-1:body of body-1"
    );
    assert_eq!(parcel(depot.get("plain").unwrap()), "parcel:plain");
    assert_eq!(parcel(depot.get("none").unwrap()), "none");
}

// `Parcel | ParcelBody` is tested as `ParcelBody | Parcel` is.
#[wasm_bindgen_test]
fn the_interface_is_tested_first_however_the_union_is_written() {
    let depot = install();
    assert!(
        matches!(depot.head("body").unwrap(), DepotHeadResult::ParcelBody(b) if b.body() == "body of body")
    );
    assert!(
        matches!(depot.head("plain").unwrap(), DepotHeadResult::Parcel(p) if p.key() == "plain")
    );
}

#[wasm_bindgen_test]
async fn an_awaited_value_is_told_apart_too() {
    let depot = install();
    let body = depot.fetch("body").await.unwrap();
    assert!(
        matches!(body, Some(DepotFetchResult::ParcelBody(b)) if b.text().unwrap() == "body of body")
    );
    let plain = depot.fetch("plain").await.unwrap();
    assert!(matches!(plain, Some(DepotFetchResult::Parcel(p)) if p.key() == "plain"));
    assert!(depot.fetch("none").await.unwrap().is_none());
}

#[wasm_bindgen_test]
fn a_primitive_arm_stands_beside_the_two() {
    let depot = install();
    assert!(matches!(depot.find("text").unwrap(), DepotFindResult::String(s) if s == "a string"));
    assert!(matches!(
        depot.find("body").unwrap(),
        DepotFindResult::ParcelBody(_)
    ));
    assert!(matches!(depot.find("plain").unwrap(), DepotFindResult::Parcel(p) if p.size() == 5.0));
}

// As `R2Bucket#get` reads an `R2ObjectBody` and an `R2Object`: the one
// extended is an interface, any object, and each reads as itself.
#[wasm_bindgen_test]
async fn an_interface_is_told_from_the_interface_it_extends() {
    let depot = install();
    let body = depot.load("body").await.unwrap();
    assert!(matches!(
        body,
        Some(DepotLoadResult::PalletBody(b)) if b.text().unwrap() == "body of body" && b.key() == "body"
    ));
    let plain = depot.load("plain").await.unwrap();
    assert!(matches!(plain, Some(DepotLoadResult::Pallet(p)) if p.size() == 5.0));
    assert!(depot.load("none").await.unwrap().is_none());
}

// `Pallet | PalletBody` is tested as `PalletBody | Pallet` is.
#[wasm_bindgen_test]
fn the_interface_that_adds_is_tested_first_however_the_union_is_written() {
    let depot = install();
    assert!(
        matches!(depot.peek("body").unwrap(), DepotPeekResult::PalletBody(b) if b.body() == "body of body")
    );
    assert!(
        matches!(depot.peek("plain").unwrap(), DepotPeekResult::Pallet(p) if p.key() == "plain")
    );
    let body: JsValue = match depot.peek("body").unwrap() {
        DepotPeekResult::PalletBody(body) => body.into(),
        DepotPeekResult::Pallet(_) => panic!("expected the interface that adds"),
    };
    assert!(body.has_type::<PalletBody>());
    assert!(body.has_type::<Pallet>());
    let plain = JsValue::from(Pallet::new("k", 1.0));
    assert!(plain.has_type::<Pallet>());
    assert!(!plain.has_type::<PalletBody>());
}

// The test is the type's own, so a cast checks it.
#[wasm_bindgen_test]
fn a_cast_tests_for_the_properties() {
    let depot = install();
    let body: JsValue = match depot.head("body").unwrap() {
        DepotHeadResult::ParcelBody(body) => body.into(),
        DepotHeadResult::Parcel(_) => panic!("expected the interface"),
    };
    let plain: JsValue = match depot.head("plain").unwrap() {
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
    assert!(empty.has_type::<ParcelBody>());
    let half = js_sys::eval("({ body: '' })").unwrap();
    assert!(!half.has_type::<ParcelBody>());
    assert!(!JsValue::NULL.has_type::<ParcelBody>());
    assert!(!JsValue::from_str("body").has_type::<ParcelBody>());
    assert!(JsValue::from(Sent::new(1.0)).has_type::<Sent>());
    assert!(!JsValue::from(Sent::new(1.0)).has_type::<Lost>());
}

#[wasm_bindgen_test]
fn a_literal_property_tells_interfaces_apart() {
    let depot = install();
    assert!(matches!(depot.track("sent").unwrap(), DepotTrackResult::Sent(s) if s.at() == 4.0));
    assert!(
        matches!(depot.track("lost").unwrap(), DepotTrackResult::Lost(l) if l.reason() == "rain")
    );
    assert!(matches!(
        depot.trace("sent").unwrap(),
        DepotTraceResult::Sent(_)
    ));
    assert!(matches!(
        depot.trace("lost").unwrap(),
        DepotTraceResult::Lost(_)
    ));
    assert!(matches!(depot.trace("count").unwrap(), DepotTraceResult::F64(n) if n == 7.0));
    assert!(
        matches!(depot.trace("plain").unwrap(), DepotTraceResult::Parcel(p) if p.key() == "plain")
    );
}

// A tag that no arm's interface declares is none of them: the enum's
// read fails, where it would take the last arm unchecked were the enum a
// `fallback`. A binding's result is read the same way, and throws.
#[wasm_bindgen_test]
fn an_unknown_tag_fails_the_read() {
    let depot = install();
    let held = js_sys::eval("({ status: 'held' })").unwrap();
    assert!(DepotTrackResult::try_from_js_value(held.clone()).is_err());
    assert!(!held.has_type::<Sent>() && !held.has_type::<Lost>());
    let lost = js_sys::eval("({ status: 'lost', reason: 'rain' })").unwrap();
    assert!(matches!(
        DepotTrackResult::try_from_js_value(lost),
        Ok(DepotTrackResult::Lost(_))
    ));
    assert!(matches!(depot.track("sent"), Ok(DepotTrackResult::Sent(_))));
}

// A `Reply` has a `body` and a `bodyUsed`, as a `Response` does beside an
// `R2ObjectBody`, and is no `ParcelBody`: its class is tested first,
// though the union writes the interface first.
#[wasm_bindgen_test]
fn an_object_of_another_class_with_the_properties_is_its_class() {
    let depot = install();
    assert!(
        matches!(depot.reply("reply").unwrap(), DepotReplyResult::Reply(r) if r.status() == 200.0)
    );
    assert!(
        matches!(depot.reply("body").unwrap(), DepotReplyResult::ParcelBody(b) if b.body() == "body of body")
    );
}

// Each has the property its interface is told by: an array a `length`, a
// function a `name` and a `length`, a promise a `then`, and a typed array
// and a buffer a `byteLength`.
#[wasm_bindgen_test]
async fn an_array_a_function_a_promise_and_bytes_are_read_ahead_of_the_interface() {
    let depot = install();
    assert!(
        matches!(depot.row("list").unwrap(), DepotRowResult::VecOfString(v) if v == ["a", "b"])
    );
    assert!(matches!(depot.row("row").unwrap(), DepotRowResult::ParcelRow(r) if r.length() == 2.0));
    assert!(matches!(
        depot.call("call").unwrap(),
        DepotCallResult::Function(_)
    ));
    assert!(
        matches!(depot.call("named").unwrap(), DepotCallResult::ParcelCall(c) if c.name() == "named")
    );
    match depot.later("later").unwrap() {
        DepotLaterResult::Promise(p) => {
            let late = wasm_bindgen_futures::JsFuture::from(p).await.unwrap();
            assert_eq!(late.as_string().as_deref(), Some("late"));
        }
        DepotLaterResult::ParcelLater(_) => panic!("expected the promise"),
    }
    assert!(
        matches!(depot.later("soon").unwrap(), DepotLaterResult::ParcelLater(l) if l.then() == 3.0)
    );
    assert!(
        matches!(depot.bytes("bytes").unwrap(), DepotBytesResult::Uint8Array(b) if b.length() == 3)
    );
    assert!(
        matches!(depot.bytes("sized").unwrap(), DepotBytesResult::ParcelBytes(b) if b.byte_length() == 5.0)
    );
    // And the interface is still read ahead of the class it extends.
    assert!(
        matches!(depot.buffer("buffer").unwrap(), DepotBufferResult::ArrayBuffer(b) if b.byte_length() == 4)
    );
    assert!(matches!(
        depot.buffer("sized").unwrap(),
        DepotBufferResult::ParcelBytes(_)
    ));
    assert!(
        matches!(depot.buffer("plain").unwrap(), DepotBufferResult::Parcel(p) if p.key() == "plain")
    );
}

// An `Error` arm takes every `ParcelError`, so the subclass is read ahead
// of it, beside an interface that is tested.
#[wasm_bindgen_test]
fn a_subclass_is_read_ahead_of_the_class_it_extends() {
    let depot = install();
    assert!(
        matches!(depot.failed("denied").unwrap(), DepotFailedResult::ParcelDenied(d) if d.code() == 7.0)
    );
    assert!(
        matches!(depot.failed("parcel").unwrap(), DepotFailedResult::ParcelError(e) if e.code() == 7.0)
    );
    assert!(
        matches!(depot.failed("plain").unwrap(), DepotFailedResult::Error(e) if e.message() == "plain")
    );
}

// Each `ParcelSigned` is a `Parcel`, though its test names only its
// `kind`: it is read ahead of the class, which the union writes first.
#[wasm_bindgen_test]
fn an_interface_told_by_a_literal_is_read_ahead_of_the_class_it_extends() {
    let depot = install();
    assert!(
        matches!(depot.signed("signed").unwrap(), DepotSignedResult::ParcelSigned(s) if s.key() == "signed")
    );
    assert!(
        matches!(depot.signed("plain").unwrap(), DepotSignedResult::Parcel(p) if p.key() == "plain")
    );
}

// `ParcelSent` extends the class and an interface told by its `status`,
// whose test it has, and `ParcelStamped` adds a `stamp` to that: each is
// read ahead of what it extends.
#[wasm_bindgen_test]
fn an_interface_over_a_class_and_a_tested_interface_is_told_by_the_interface() {
    let depot = install();
    assert!(
        matches!(depot.stamped("stamped").unwrap(), DepotStampedResult::ParcelStamped(s) if s.stamp() == "paid")
    );
    assert!(
        matches!(depot.stamped("sent").unwrap(), DepotStampedResult::ParcelSent(s) if s.key() == "sent")
    );
    assert!(
        matches!(depot.stamped("plain").unwrap(), DepotStampedResult::Parcel(p) if p.key() == "plain")
    );
}

// A buffer and a view have a `byteLength` too and are read ahead of the
// interface, and the interface ahead of its class, in each order the
// three are written in.
#[wasm_bindgen_test]
fn a_buffer_the_interface_and_its_class_are_each_read_however_they_are_written() {
    let depot = install();
    assert!(
        matches!(depot.view("buffer").unwrap(), DepotViewResult::ArrayBuffer(b) if b.byte_length() == 4)
    );
    assert!(
        matches!(depot.view("view").unwrap(), DepotViewResult::Uint8Array(b) if b.length() == 3)
    );
    assert!(matches!(
        depot.view("sized").unwrap(),
        DepotViewResult::ParcelBytes(_)
    ));
    assert!(
        matches!(depot.view("plain").unwrap(), DepotViewResult::Parcel(p) if p.key() == "plain")
    );
    assert!(
        matches!(depot.window("buffer").unwrap(), DepotWindowResult::ArrayBuffer(b) if b.byte_length() == 4)
    );
    assert!(
        matches!(depot.window("view").unwrap(), DepotWindowResult::Uint8Array(b) if b.length() == 3)
    );
    assert!(matches!(
        depot.window("sized").unwrap(),
        DepotWindowResult::ParcelBytes(_)
    ));
    assert!(
        matches!(depot.window("plain").unwrap(), DepotWindowResult::Parcel(p) if p.key() == "plain")
    );
    assert!(
        matches!(depot.chunk("buffer").unwrap(), DepotChunkResult::ArrayBuffer(b) if b.byte_length() == 4)
    );
    assert!(
        matches!(depot.chunk("view").unwrap(), DepotChunkResult::Uint8Array(b) if b.length() == 3)
    );
    assert!(matches!(
        depot.chunk("sized").unwrap(),
        DepotChunkResult::ParcelBytes(_)
    ));
    assert!(
        matches!(depot.chunk("plain").unwrap(), DepotChunkResult::Parcel(p) if p.key() == "plain")
    );
}

// A property named `true` is a name in the test, and no literal.
#[wasm_bindgen_test]
fn a_property_named_as_a_literal_is_tested_for() {
    let depot = install();
    assert!(matches!(depot.flag("flag").unwrap(), DepotFlagResult::ParcelFlag(f) if f.true_()));
    assert!(matches!(
        depot.flag("plain").unwrap(),
        DepotFlagResult::Parcel(_)
    ));
    assert!(js_sys::eval("({ true: 0 })")
        .unwrap()
        .has_type::<ParcelFlag>());
    assert!(!js_sys::eval("({ yes: 1 })")
        .unwrap()
        .has_type::<ParcelFlag>());
}

// `ParcelNote` adds nothing a value can be tested for, so its values read
// as the class, which the lowering warns of.
#[wasm_bindgen_test]
fn an_interface_that_adds_nothing_required_reads_as_its_class() {
    let depot = install();
    assert!(matches!(depot.note("a").unwrap(), DepotNoteResult::Parcel(p) if p.key() == "a"));
}

// Two properties tell the branches of a `Verdict`, so its test is an
// alternative for each: the `ok` of one with the `code` of the other is
// neither.
#[wasm_bindgen_test]
fn a_union_of_object_types_is_tested_as_each_of_them() {
    let depot = install();
    assert!(
        matches!(depot.verdict("ok").unwrap(), DepotVerdictResult::Verdict(v) if v.ok() && v.code() == VerdictCode::_0)
    );
    assert!(
        matches!(depot.verdict("failed").unwrap(), DepotVerdictResult::Verdict(v) if !v.ok() && v.code() == VerdictCode::_Neg1)
    );
    assert!(
        matches!(depot.verdict("plain").unwrap(), DepotVerdictResult::Parcel(p) if p.key() == "plain")
    );
    let mixed = js_sys::eval("({ ok: true, code: -1 })").unwrap();
    assert!(!mixed.has_type::<Verdict>());
    assert!(DepotVerdictResult::try_from_js_value(mixed).is_err());
    let positive = js_sys::eval("({ ok: false, code: 1 })").unwrap();
    assert!(!positive.has_type::<Verdict>());
}

// `store.Crate` is found by its path, and a `CrateSealed` is one of its
// instances with either literal: an object of another class with the
// `seal` is none.
#[wasm_bindgen_test]
fn a_class_of_a_namespace_heads_a_test_by_its_path() {
    let depot = install();
    assert!(
        matches!(depot.sealed("wax").unwrap(), DepotSealedResult::CrateSealed(c) if c.seal() == CrateSealedSeal::Wax)
    );
    assert!(
        matches!(depot.sealed("lead").unwrap(), DepotSealedResult::CrateSealed(c) if c.seal() == CrateSealedSeal::Lead)
    );
    assert!(
        matches!(depot.sealed("glue").unwrap(), DepotSealedResult::Crate(c) if c.key() == "glue")
    );
    assert!(
        matches!(depot.sealed("open").unwrap(), DepotSealedResult::Crate(c) if c.key() == "open")
    );
    let loose = js_sys::eval("({ seal: 'wax' })").unwrap();
    assert!(!loose.has_type::<CrateSealed>());
    assert!(DepotSealedResult::try_from_js_value(loose).is_err());
}

// A `CrateListed` shares `wax` with a `CrateSealed`, and is the one of
// the two that holds a list: its variant is tested for the class, the
// literal and the array.
#[wasm_bindgen_test]
fn an_arm_of_a_namespaces_class_is_told_by_the_kind_of_a_property() {
    let depot = install();
    assert!(
        matches!(depot.listed("listed").unwrap(), DepotListedResult::CrateListed(c) if c.contents() == ["a", "b"])
    );
    assert!(
        matches!(depot.listed("wax").unwrap(), DepotListedResult::CrateSealed(c) if c.seal() == CrateSealedSeal::Wax)
    );
    assert!(matches!(
        depot.listed("lead").unwrap(),
        DepotListedResult::CrateSealed(_)
    ));
    assert!(
        matches!(depot.listed("open").unwrap(), DepotListedResult::Crate(c) if c.key() == "open")
    );
    let loose = js_sys::eval("({ seal: 'wax', contents: [] })").unwrap();
    assert!(DepotListedResult::try_from_js_value(loose).is_err());
}

// `$ref`, `_` and `ünï` are names in JS and none in Rust, so the test
// names each as a string.
#[wasm_bindgen_test]
fn a_property_named_as_no_identifier_is_tested_for() {
    let depot = install();
    assert!(matches!(
        depot.tagged("tag").unwrap(),
        DepotTaggedResult::Tagged(t) if t.ref_() == TaggedRef::Tag
    ));
    assert!(
        matches!(depot.tagged("plain").unwrap(), DepotTaggedResult::Parcel(p) if p.key() == "plain")
    );
    assert!(JsValue::from(Tagged::new()).has_type::<Tagged>());
    for other in [
        "({ _: 1, 'ünï': 'é' })",
        "({ $ref: 'tag', _: 2, 'ünï': 'é' })",
        "({ $ref: 'tag', _: 1, uni: 'é' })",
    ] {
        assert!(
            !js_sys::eval(other).unwrap().has_type::<Tagged>(),
            "{other}"
        );
    }
}

// `Passed` is a `Graded` whose `grade` is `"pass"`: of the two
// alternatives `Graded` is told by, the one of `"fail"` is none of its
// test, as no `grade` is both.
#[wasm_bindgen_test]
fn an_interface_that_narrows_a_tag_is_told_by_its_own_literal() {
    let depot = install();
    assert!(
        matches!(depot.graded("pass").unwrap(), DepotGradedResult::Passed(p) if p.score() == 9.0)
    );
    assert!(
        matches!(depot.graded("fail").unwrap(), DepotGradedResult::Graded(g) if g.grade() == GradedGrade::Fail)
    );
    // The arm is told from `Graded` by the number its `score` is.
    assert!(matches!(
        depot.graded("high").unwrap(),
        DepotGradedResult::Graded(g) if g.grade() == GradedGrade::Pass
    ));
    assert!(js_sys::eval("({ grade: 'pass' })")
        .unwrap()
        .has_type::<Passed>());
    assert!(!js_sys::eval("({ grade: 'fail' })")
        .unwrap()
        .has_type::<Passed>());
}
