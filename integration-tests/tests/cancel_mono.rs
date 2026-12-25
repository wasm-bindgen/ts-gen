//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Waker};

use js_sys::JsString;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::cancel_mono::*;

// Under `--experimental-generic-mono` a dropped future cancels its call as
// it does erased: what the wrapper computes is the same.

fn started<F: Future>(f: F) -> Pin<Box<F>> {
    let mut f = Box::pin(f);
    let mut cx = Context::from_waker(Waker::noop());
    assert!(f.as_mut().poll(&mut cx).is_pending());
    f
}

fn aborted() -> bool {
    last_signal().unwrap().is_some_and(|s| s.aborted())
}

#[wasm_bindgen_test]
async fn dropping_a_pending_future_aborts_its_call() {
    drop(started(wait(1000.0)));
    assert!(aborted());
    assert_eq!(wait_js_string(1.0).await.unwrap(), "waited");
    assert!(!aborted());
}

#[wasm_bindgen_test]
async fn a_method_of_a_generic_class_cancels() {
    let timer = Timer::new(JsString::from("rung")).unwrap();
    let options = WaitOptions::new();
    assert_eq!(
        timer.wait_with_options(1.0, &options).await.unwrap(),
        "rung"
    );
    drop(started(timer.wait_with_options(1000.0, &options)));
    assert!(aborted());
    assert!(options.signal().is_none());
}

#[wasm_bindgen_test]
async fn a_call_follows_the_signal_its_input_carries() {
    let ctl = AbortController::new().unwrap();
    let init = JobInit::builder().signal(&ctl.signal()).build();
    let job = Job::new_with_str_and_init("carried", &init).unwrap();
    let pending = started(run(&job));
    ctl.abort().unwrap();
    assert!(aborted());
    assert!(pending.await.is_err());
    drop(started(run_with_str("text")));
    assert!(aborted());
    assert!(run_with_str("").await.is_err());
}
