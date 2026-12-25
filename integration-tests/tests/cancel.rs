#![cfg(target_arch = "wasm32")]

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Waker};

use js_sys::{JsString, Object, Reflect};
use wasm_bindgen::JsValue;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::cancel::*;

// A call whose `@js` states a `cancel` (IR.md §16) is cancelled by dropping
// the future of its `async fn` while the call is pending. The module
// records each call it is made, and the signal that call follows.

/// `f` polled once, which makes its call and leaves it pending.
fn started<F: Future>(f: F) -> Pin<Box<F>> {
    let mut f = Box::pin(f);
    let mut cx = Context::from_waker(Waker::noop());
    assert!(f.as_mut().poll(&mut cx).is_pending());
    f
}

/// Whether the signal the last call follows has aborted.
fn aborted() -> bool {
    last_signal().unwrap().is_some_and(|s| s.aborted())
}

fn field(of: &JsValue, name: &str) -> JsValue {
    Reflect::get(of, &name.into()).unwrap()
}

/// A job named `name` that follows the signal of `ctl`.
fn job(name: &str, ctl: &AbortController) -> Job {
    let init = JobInit::builder().signal(&ctl.signal()).build();
    Job::new_with_str_and_init(name, &init).unwrap()
}

#[wasm_bindgen_test]
async fn dropping_a_pending_future_aborts_its_call() {
    let pending = started(wait(1000.0));
    assert!(!aborted());
    drop(pending);
    assert!(aborted());
}

#[wasm_bindgen_test]
async fn a_settled_future_aborts_nothing() {
    assert_eq!(wait(1.0).await.unwrap(), "waited");
    assert!(!aborted());
}

#[wasm_bindgen_test]
async fn a_future_never_polled_makes_no_call() {
    let made = calls().unwrap();
    drop(wait(1.0));
    assert_eq!(calls().unwrap(), made);
}

#[wasm_bindgen_test]
async fn the_call_is_given_a_copy_of_the_callers_options() {
    let options = WaitOptions::builder().label("named").build();
    let pending = started(wait_with_options(1000.0, &options));
    let given = last_options().unwrap();
    assert!(!Object::is(&given, &options));
    assert_eq!(field(&given, "label"), "named");
    drop(pending);
    assert!(aborted());
    assert!(options.signal().is_none());
    assert_eq!(wait_with_options(1.0, &options).await.unwrap(), "named");
}

#[wasm_bindgen_test]
async fn the_callers_signal_still_aborts_the_call() {
    let ctl = AbortController::new().unwrap();
    let options = WaitOptions::builder().signal(&ctl.signal()).build();
    let pending = started(wait_with_options(1000.0, &options));
    ctl.abort_with_reason(&"stop".into()).unwrap();
    assert!(aborted());
    assert_eq!(pending.await.unwrap_err(), "stop");
    // The caller's signal is its own still, and the drop aborts beside it.
    let other = AbortController::new().unwrap();
    let options = WaitOptions::builder().signal(&other.signal()).build();
    drop(started(wait_with_options(1000.0, &options)));
    assert!(aborted());
    assert!(!other.signal().aborted());
}

#[wasm_bindgen_test]
async fn a_method_of_a_generic_class_cancels() {
    let timer = Timer::new(&JsString::from("rung")).unwrap();
    assert_eq!(timer.wait(1.0).await.unwrap(), "rung");
    assert!(!aborted());
    drop(started(timer.wait(1000.0)));
    assert!(aborted());
    let options = WaitOptions::new();
    drop(started(timer.wait_with_options(1000.0, &options)));
    assert!(aborted());
    assert!(options.signal().is_none());
}

#[wasm_bindgen_test]
async fn a_call_follows_the_signal_its_input_carries() {
    let ctl = AbortController::new().unwrap();
    let carried = job("carried", &ctl);
    let pending = started(run(&carried));
    assert!(!aborted());
    ctl.abort_with_reason(&"stop".into()).unwrap();
    assert!(aborted());
    assert_eq!(pending.await.unwrap_err(), "stop");
    let ctl = AbortController::new().unwrap();
    assert_eq!(run(&job("carried", &ctl)).await.unwrap(), "carried");
    assert!(!aborted());
}

#[wasm_bindgen_test]
async fn a_signal_given_beside_the_input_replaces_the_inputs() {
    let (carried, given) = (
        AbortController::new().unwrap(),
        AbortController::new().unwrap(),
    );
    let init = JobInit::builder().signal(&given.signal()).build();
    let replaced = job("replaced", &carried);
    let pending = started(run_with_init(&replaced, &init));
    carried.abort().unwrap();
    assert!(!aborted());
    given.abort().unwrap();
    assert!(aborted());
    assert!(pending.await.is_err());
    // `null` drops the input's signal, and gives none.
    let carried = AbortController::new().unwrap();
    let init = JobInit::builder()
        .signal_with_null()
        .name("dropped")
        .build();
    let replaced = job("replaced", &carried);
    let pending = started(run_with_init(&replaced, &init));
    carried.abort().unwrap();
    assert!(!aborted());
    assert_eq!(pending.await.unwrap(), "dropped");
}

#[wasm_bindgen_test]
async fn dropping_cancels_whatever_the_input_is() {
    drop(started(run_with_str("text")));
    assert!(aborted());
    let ctl = AbortController::new().unwrap();
    drop(started(run(&job("carried", &ctl))));
    assert!(aborted());
    assert!(!ctl.signal().aborted());
    let init = JobInit::builder().name("named").build();
    drop(started(run_with_str_and_init("text", &init)));
    assert!(aborted());
    assert!(init.signal().is_none());
    let init = JobInit::builder().signal(&ctl.signal()).build();
    drop(started(run_with_init(&job("carried", &ctl), &init)));
    assert!(aborted());
    assert!(!ctl.signal().aborted());
}

#[wasm_bindgen_test]
async fn a_promise_is_no_call_to_cancel() {
    let made = calls().unwrap();
    let promise = wait_promise(5.0);
    assert_eq!(calls().unwrap(), made + 1.0);
    drop(started(async { promise.await }));
    assert!(!aborted());
    let promise = run_with_str_promise("text");
    drop(started(async { promise.await }));
    assert!(!aborted());
    assert_eq!(run_with_str_promise("text").await.unwrap(), "text");
}

#[wasm_bindgen_test]
async fn a_throw_before_the_call_is_the_bindings_failure() {
    let made = calls().unwrap();
    assert!(run_with_str("").await.is_err());
    assert!(run_with_str_promise("").await.is_err());
    assert_eq!(calls().unwrap(), made);
}

#[wasm_bindgen_test]
async fn a_signal_nothing_rebuilds_leaves_the_call_as_declared() {
    let message = Message::new("sent").unwrap();
    drop(started(send(&message)));
    assert!(!aborted());
    let options = WaitOptions::new();
    let pending = started(send_with_options(&message, &options));
    assert!(Object::is(&last_options().unwrap(), &options));
    assert_eq!(pending.await.unwrap(), "sent");
}
