#![cfg(target_arch = "wasm32")]

use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::variables::*;

fn eval(js: &str) -> wasm_bindgen::JsValue {
    js_sys::eval(js).unwrap()
}

// A cached read would hand back the first value forever.
#[wasm_bindgen_test]
fn a_global_is_read_from_js_each_time() {
    eval("globalThis.ticks = 1");
    assert_eq!(ticks(), 1.0);
    eval("globalThis.ticks = 2");
    assert_eq!(ticks(), 2.0);
}

#[wasm_bindgen_test]
fn a_global_is_written_from_rust() {
    eval("globalThis.label = 'a'; globalThis.ticks = 1");
    set_label("b");
    assert_eq!(eval("globalThis.label"), "b");
    assert_eq!(label(), "b");
    set_ticks(7.0);
    assert_eq!(eval("globalThis.ticks"), 7.0);
}

#[wasm_bindgen_test]
fn a_nullable_global_reads_as_none() {
    eval("globalThis.absent = null");
    assert_eq!(absent(), None);
    set_absent("here");
    assert_eq!(absent().as_deref(), Some("here"));
    set_absent_with_null();
    assert!(eval("globalThis.absent").is_null());
}

#[wasm_bindgen_test]
fn a_read_that_throws_is_an_error() {
    eval(
        "Object.defineProperty(globalThis, 'guarded', {
            configurable: true,
            get() { throw new RangeError('out of range'); },
        })",
    );
    let error = guarded().unwrap_err();
    assert!(error.is_instance_of::<js_sys::RangeError>());
    assert_eq!(error.message(), "out of range");
    eval("Object.defineProperty(globalThis, 'guarded', { configurable: true, writable: true, value: 3 })");
    assert_eq!(guarded().unwrap(), 3.0);
    set_guarded(4.0);
    assert_eq!(guarded().unwrap(), 4.0);
}

#[wasm_bindgen_test]
fn a_constant_has_no_setter_and_is_read_each_time() {
    eval("globalThis.frozen = 1");
    assert_eq!(frozen(), 1.0);
    eval("globalThis.frozen = 2");
    assert_eq!(frozen(), 2.0);
}

#[wasm_bindgen_test]
fn a_namespace_s_variable_is_read_and_written_through_it() {
    eval("globalThis.Settings = { depth: 1, Inner: { level: 1 } }");
    assert_eq!(settings::depth(), 1.0);
    eval("Settings.depth = 2");
    assert_eq!(settings::depth(), 2.0);
    settings::set_depth(5.0);
    assert_eq!(eval("Settings.depth"), 5.0);
    assert_eq!(settings::inner::level(), 1.0);
    settings::inner::set_level(6.0);
    assert_eq!(eval("Settings.Inner.level"), 6.0);
    assert_eq!(settings::inner::level(), 6.0);
}

// `count` is the module's live binding, which only `bump` assigns.
#[wasm_bindgen_test]
fn a_module_s_export_is_read_each_time() {
    let before = count();
    bump().unwrap();
    assert_eq!(count(), before + 1.0);
    bump().unwrap();
    assert_eq!(count(), before + 2.0);
    assert_eq!(fixed(), 4.0);
}

// `configDepth` is the module's own read of `config.depth`.
#[wasm_bindgen_test]
fn a_module_namespace_s_variable_is_written() {
    config::set_depth(3.0);
    assert_eq!(config_depth().unwrap(), 3.0);
    assert_eq!(config::depth(), 3.0);
    config::set_depth(8.0);
    assert_eq!(config_depth().unwrap(), 8.0);
}
