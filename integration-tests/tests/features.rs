// The fixture's bindings are gated on cargo features, which
// `just test-integration` enables: a gated binding is the binding it is
// with no gate. `just test-features` compiles them under the others.
#![cfg(all(target_arch = "wasm32", feature = "queues", feature = "r2"))]
#![cfg(all(feature = "retries", feature = "batch", feature = "d1"))]

use wasm_bindgen_test::*;

use ts_gen_integration_tests::features::*;

// The fixture has no backing module, so the globals are installed before
// the bindings first read them.
fn install() {
    js_sys::eval(
        "globalThis.Message = class Message {
            constructor(id) { this.id = id; this.delay = 0; }
            body() { return { key: this.id, size: 1, read: () => `read ${this.id}` }; }
            attach(to) { globalThis.attached.push(typeof to === 'string' ? to : to.key); }
            retry(delay) { this.delay = delay; }
            ack(all) { globalThis.acked += all ? 2 : 1; }
            static of(ids) { return ids.map((id) => new Message(id)); }
        };
        globalThis.query = (sql) => `ran ${sql}`;
        globalThis.version = '1';
        globalThis.attached = [];
        globalThis.acked = 0;
        globalThis.D1 = { open: () => ({ run(sql) { globalThis.ran = sql; } }) };",
    )
    .unwrap();
}

#[wasm_bindgen_test]
fn a_member_gated_on_two_features_calls_through() {
    install();
    let message = Message::new("a").unwrap();
    assert_eq!(message.id(), "a");
    // `queues` of its class and `r2` of its result.
    let body: R2Object = message.body().unwrap();
    assert_eq!(body.key(), "a");
    // `r2` enables `streams`, of the interface it extends.
    let stream: &Stream = body.as_ref();
    assert_eq!(stream.read().unwrap(), "read a");
    // Each arm of a union is gated on what it takes.
    message.attach(&body).unwrap();
    message.attach_with_str("b").unwrap();
    let attached = js_sys::eval("globalThis.attached.join()").unwrap();
    assert_eq!(attached.as_string().as_deref(), Some("a,b"));
}

#[wasm_bindgen_test]
fn a_member_gated_on_a_feature_of_its_own_calls_through() {
    install();
    let message = Message::new("a").unwrap();
    message.retry(2.0).unwrap();
    assert_eq!(message.delay(), 2.0);
    message.set_delay(3.0);
    assert_eq!(message.delay(), 3.0);
    message.ack().unwrap();
    message.ack_with_all(true).unwrap();
    let acked = js_sys::eval("globalThis.acked").unwrap();
    assert_eq!(acked.as_f64(), Some(3.0));
    let ids = ["a".to_string(), "b".to_string()];
    assert_eq!(Message::of(&ids).unwrap().len(), 2);
}

#[wasm_bindgen_test]
fn a_gated_function_variable_and_namespace_call_through() {
    install();
    assert_eq!(query("x").unwrap(), "ran x");
    assert_eq!(version(), "1");
    d1::open().unwrap().run("select 1").unwrap();
    let ran = js_sys::eval("globalThis.ran").unwrap();
    assert_eq!(ran.as_string().as_deref(), Some("select 1"));
}

#[wasm_bindgen_test]
fn a_gated_constant_is_the_constant_it_is_with_no_gate() {
    // `queues` of its class, and `retries` of its own.
    assert_eq!(Message::MAX_ID, 64.0);
    let retries: u8 = Message::MAX_RETRIES;
    assert_eq!(retries, 3);
    assert_eq!((D1_VERSION, API_VERSION), (1.0, 2.0));
    assert_eq!((d1::MAX_PARAMS, d1::MAX_BATCH), (100.0, 50.0));
    // Beside its class's member of an interface's property of the name.
    assert_eq!(R2Upload::ATTEMPTS, 3.0);
}
