#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::namespace_members::{
    events, global_emitter, make, wasm, Emitter, Stream,
};
use wasm_bindgen::JsValue;

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that namespace members resolve from their use site and are
// qualified from outside their `pub mod`. The function-pointer bindings pin
// the exact parameter types, which deref coercion to `&JsValue` would hide.
#[allow(dead_code)]
fn namespace_members_compile(
    stream: &Stream,
    options: &events::Options,
    handle: &events::inner::Handle,
) {
    let _: fn(&events::Emitter, &str) -> Result<(), JsValue> = events::Emitter::on;
    let _: fn(&str, &events::Options) -> Result<events::Emitter, JsValue> = events::listen;
    let _: fn() -> Result<events::Emitter, JsValue> = make;
    let _: fn() -> Result<Emitter, JsValue> = global_emitter;
    let _: events::Emitter = options.emitter();
    let _: events::Emitter = handle.emitter();
    let _: events::Options = handle.options();
    let _: &events::Emitter = stream.as_ref();
    let _: fn() -> Result<wasm::Global, JsValue> = wasm::current;
    let _: f64 = wasm::current().unwrap().value();
}
