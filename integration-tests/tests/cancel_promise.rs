//! @ts-gen --promise-returns promise

#![cfg(target_arch = "wasm32")]

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Waker};

use wasm_bindgen_test::*;

use ts_gen_integration_tests::cancel_promise::*;

// `--promise-returns promise`: the binding is the call, made as the IR
// states it, and its promise is a handle of a call under way. Dropping the
// handle abandons nothing, so nothing is cancelled.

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
async fn a_promise_is_no_call_to_cancel() {
    let made = calls().unwrap();
    let promise = wait(5.0);
    assert_eq!(calls().unwrap(), made + 1.0);
    drop(started(async { promise.await }));
    assert!(!aborted());
    assert_eq!(wait(1.0).await.unwrap(), "waited");
}

#[wasm_bindgen_test]
async fn the_call_follows_the_signals_it_is_given() {
    let ctl = AbortController::new().unwrap();
    let options = WaitOptions::builder().signal(&ctl.signal()).build();
    let promise = wait_with_options(1000.0, &options);
    ctl.abort().unwrap();
    assert!(promise.await.is_err());
    let ctl = AbortController::new().unwrap();
    let init = JobInit::builder().signal(&ctl.signal()).build();
    let job = Job::new_with_str_and_init("carried", &init).unwrap();
    let promise = run(&job);
    ctl.abort().unwrap();
    assert!(promise.await.is_err());
    assert_eq!(run_with_str("text").await.unwrap(), "text");
}

#[wasm_bindgen_test]
async fn a_throw_before_the_call_rejects_the_promise() {
    let made = calls().unwrap();
    assert!(run_with_str("").await.is_err());
    assert_eq!(calls().unwrap(), made);
}
