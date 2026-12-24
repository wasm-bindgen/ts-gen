#![cfg(target_arch = "wasm32")]

use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::node_console::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(thread_local_v2, js_namespace = process, js_name = "stdout")]
    static STDOUT: js_sys::Object;
    #[wasm_bindgen(thread_local_v2, js_namespace = process, js_name = "stderr")]
    static STDERR: js_sys::Object;
}

fn stdout() -> js_sys::Object {
    STDOUT.with(|s| s.clone())
}

fn stderr() -> js_sys::Object {
    STDERR.with(|s| s.clone())
}

/// Helper to create a Console backed by process.stdout.
fn make_console() -> Console {
    Console::new(&stdout()).unwrap()
}

#[wasm_bindgen_test]
fn test_console_log() {
    let console = make_console();

    // Variadic always takes a slice — pass empty for no args
    console.log(&[]).unwrap();
    console
        .log(&[JsValue::from("hello"), JsValue::from(42)])
        .unwrap();
}

#[wasm_bindgen_test]
fn test_console_warn_error_debug_info() {
    let console = make_console();

    console.warn(&[JsValue::from("warning!")]).unwrap();
    console.error(&[JsValue::from("error!")]).unwrap();
    console.debug(&[JsValue::from("debug!")]).unwrap();
    console.info(&[JsValue::from("info!")]).unwrap();
}

#[wasm_bindgen_test]
fn test_console_count() {
    let console = make_console();

    // No-arg: uses default label
    console.count().unwrap();

    // With label
    console.count_with_label("my-counter").unwrap();

    // Reset
    console.count_reset().unwrap();
    console.count_reset_with_label("my-counter").unwrap();
}

#[wasm_bindgen_test]
fn test_console_time() {
    let console = make_console();

    console.time().unwrap();
    console.time_with_label("my-timer").unwrap();
    console.time_end().unwrap();
    console.time_end_with_label("my-timer").unwrap();
}

#[wasm_bindgen_test]
fn test_console_time_log() {
    let console = make_console();

    // The data follows the label, so only the call with a label takes it.
    console.time_log().unwrap();
    console
        .time_log_with_label_and_data(Some("my-timer"), &[JsValue::from("extra data")])
        .unwrap();
}

#[wasm_bindgen_test]
fn test_console_group() {
    let console = make_console();

    console.group(&[]).unwrap();
    console.group(&[JsValue::from("group label")]).unwrap();
    console.group_end().unwrap();

    console.group_collapsed(&[]).unwrap();
    console
        .group_collapsed(&[JsValue::from("collapsed")])
        .unwrap();
    console.group_end().unwrap();
}

#[wasm_bindgen_test]
fn test_console_assert() {
    let console = make_console();

    // The data follows the condition, so only the call with one takes it.
    console.assert().unwrap();
    console
        .assert_with_condition_and_data(Some(true), &[])
        .unwrap();
    console
        .assert_with_condition_and_data(Some(false), &[JsValue::from("assertion failed")])
        .unwrap();
}

#[wasm_bindgen_test]
fn test_console_clear() {
    let console = make_console();
    console.clear().unwrap();
}

#[wasm_bindgen_test]
fn test_console_trace() {
    let console = make_console();
    console.trace(&[]).unwrap();
    console.trace(&[JsValue::from("stack trace")]).unwrap();
}

#[wasm_bindgen_test]
fn test_console_table() {
    let console = make_console();

    // No-arg
    console.table().unwrap();

    // With data
    console
        .table_with_tabular_data(&JsValue::from(js_sys::Array::<JsValue>::new()))
        .unwrap();
}

// Note: profile(), profileEnd(), and timeStamp() are inspector-only APIs
// that don't exist on Console instances created via `new Console(stdout)`.
// The bindings are generated and compile-checked, but we skip runtime tests.

#[wasm_bindgen_test]
fn test_calls_return_result() {
    let console = make_console();

    // Every call returns a Result
    let logged: Result<(), JsValue> = console.log(&[JsValue::from("result")]);
    logged.unwrap();
    console.count().unwrap();
    console.count_with_label("result-counter").unwrap();
    console.clear().unwrap();
}

#[wasm_bindgen_test]
fn test_constructor_overloads() {
    let _c1 = Console::new(&stdout()).unwrap();
    let _c2 = Console::new_with_stderr(&stdout(), &stderr()).unwrap();
    let _c3 = Console::new_with_stderr_and_ignore_errors(&stdout(), Some(&stderr()), true).unwrap();
    let _c4 = Console::new_with_stderr_and_ignore_errors(&stdout(), None, true).unwrap();
}
