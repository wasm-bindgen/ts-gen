#![cfg(target_arch = "wasm32")]

// An interface whose only member is a call signature is the function type
// it writes, so a Rust closure is passed for one with no cast, and JS calls
// it: as a parameter, a property and a union arm, generic or not.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use js_sys::{Function, JsString, Number};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsValue;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::callback_interfaces::*;

fn frame(seen: &Rc<Cell<f64>>) -> Closure<dyn FnMut(Number)> {
    let seen = seen.clone();
    Closure::new(move |time: Number| seen.set(time.value_of()))
}

#[wasm_bindgen_test]
fn parameter_takes_a_closure() {
    let ticker = Ticker::new().unwrap();
    let seen = Rc::new(Cell::new(0.0));
    let frame = frame(&seen);
    ticker
        .request_frame(FrameCallback::closure_ref(&frame))
        .unwrap();
    assert_eq!(ticker.tick(16.5).unwrap(), 1.0);
    assert_eq!(seen.get(), 16.5);
}

#[wasm_bindgen_test]
fn property_takes_a_closure() {
    let ticker = Ticker::new().unwrap();
    assert!(ticker.onframe().is_none());
    let seen = Rc::new(Cell::new(0.0));
    let frame = frame(&seen);
    ticker.set_onframe(FrameCallback::closure_ref(&frame));
    assert!(ticker.onframe().is_some());
    ticker.tick(33.0).unwrap();
    assert_eq!(seen.get(), 33.0);
    ticker.set_onframe_with_null();
    ticker.tick(50.0).unwrap();
    assert_eq!(seen.get(), 33.0);
}

#[wasm_bindgen_test]
fn union_arm_takes_a_closure() {
    let ticker = Ticker::new().unwrap();
    let counts = Rc::new(RefCell::new(Vec::new()));
    let listener = Closure::<dyn FnMut(TickEvent)>::new({
        let counts = counts.clone();
        move |event: TickEvent| counts.borrow_mut().push(event.count())
    });
    ticker
        .add_listener(Listener::closure_ref(&listener))
        .unwrap();
    ticker.tick(0.0).unwrap();
    ticker.tick(0.0).unwrap();
    assert_eq!(*counts.borrow(), [1.0, 2.0]);
}

// Read back, the function arm is told from the object arm.
#[wasm_bindgen_test]
fn union_read_tells_a_function_from_an_object() {
    let ticker = Ticker::new().unwrap();
    let listener = Closure::<dyn FnMut(TickEvent)>::new(|_: TickEvent| {});
    ticker
        .add_listener(Listener::closure_ref(&listener))
        .unwrap();
    ticker
        .add_listener_with_listener_object(&counter().unwrap())
        .unwrap();
    ticker.tick(0.0).unwrap();
    assert!(matches!(
        ticker.listener(0.0).unwrap(),
        TickerListenerResult::Function(_)
    ));
    match ticker.listener(1.0).unwrap() {
        TickerListenerResult::ListenerObject(object) => assert_eq!(counted(&object).unwrap(), 1.0),
        other => panic!("an object reads as {other:?}"),
    }
}

#[wasm_bindgen_test]
fn generic_interface_takes_a_closure_at_its_arguments() {
    let reducer =
        Closure::<dyn FnMut(JsString, Number) -> JsString>::new(|acc: JsString, item: Number| {
            JsString::from(format!("{acc}{}", item.value_of()))
        });
    let folded = fold(
        &[1.0, 2.0, 3.0],
        Reducer::<Number, JsString>::closure_ref(&reducer),
        ">",
    )
    .unwrap();
    assert_eq!(folded, ">123");
}

#[wasm_bindgen_test]
fn type_literal_takes_a_closure() {
    let ticker = Ticker::new().unwrap();
    ticker.tick(0.0).unwrap();
    let seen = Rc::new(Cell::new(0.0));
    let done = frame(&seen);
    ticker.finish(Done::closure_ref(&done)).unwrap();
    assert_eq!(seen.get(), 1.0);
}

// A rest parameter and an all-`any` signature are the untyped `Function`.
#[wasm_bindgen_test]
fn untyped_signatures_take_any_closure() {
    let ticker = Ticker::new().unwrap();
    let parts = Rc::new(RefCell::new(Vec::new()));
    let logger = Closure::<dyn FnMut(JsValue, JsValue)>::new({
        let parts = parts.clone();
        move |a: JsValue, b: JsValue| parts.borrow_mut().extend([a.as_string(), b.as_string()])
    });
    ticker.log(Function::closure_ref(&logger)).unwrap();
    assert_eq!(
        *parts.borrow(),
        [Some("tick".to_string()), Some("0".to_string())]
    );

    let probe = Closure::<dyn FnMut(JsValue) -> JsValue>::new(|value: JsValue| value);
    assert_eq!(
        ticker
            .probe(Function::closure_ref(&probe), &JsValue::from(7))
            .unwrap(),
        7
    );
}

// A call signature beside another member lowers as an `@js(call)` method on
// the class-like interface, so both its properties and direct call work.
#[wasm_bindgen_test]
fn mixed_interface_keeps_its_members() {
    let f = labelled().unwrap();
    assert_eq!(f.label(), "labelled");
    f.call(42.0).unwrap();
    assert_eq!(f.label(), "labelled:42");
}

// An interface that extends a function type lowers the inherited call signature
// as an `@js(call)` method alongside its own properties.
#[wasm_bindgen_test]
fn extending_interface_keeps_its_members() {
    let t = tagged("js").unwrap();
    assert_eq!(t.tag(), "js");
    t.call(16.5).unwrap();
    assert_eq!(t.tag(), "js:16.5");
}

// A Proxy whose `get` trap answers every property (including `.call`) still runs
// its `apply` trap with `this === undefined`, and a throw surfaces as `Err`.
#[wasm_bindgen_test]
fn proxy_runs_apply_trap_without_reading_call_property() {
    let p = proxied("init").unwrap();
    assert_eq!(p.tag(), "init");
    p.call(16.5).unwrap();
    assert_eq!(p.tag(), "proxy:16.5:true");
    let err = p.call(-1.0).unwrap_err();
    assert!(
        err.as_string()
            .or_else(|| js_sys::JsString::from(err).as_string())
            .unwrap_or_default()
            .contains("negative"),
        "expected RangeError from apply trap"
    );
}
