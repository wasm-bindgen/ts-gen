#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::namespace_merge::{
    bar::Power, foo::Options, make, make::Config, make_foo, shape::Axis, Bar, Foo, Shape,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that `Name.Member` resolves through a namespace merged with a
// same-named class, function or interface. The function-pointer bindings pin
// the exact parameter types, which deref coercion to `&JsValue` would hide.
#[allow(dead_code)]
fn namespace_merge_compiles(bar: &Bar, shape: &Shape) {
    let _: fn(&Foo, &Options) -> Result<(), wasm_bindgen::JsValue> = Foo::m;
    let _: fn(&Config) -> Result<(), wasm_bindgen::JsValue> = make;
    let _: Foo = make_foo().unwrap();
    let _: Bar = bar.power(Power::On).unwrap();
    shape.axis(Axis::X).unwrap();
    let _ = Options::new("a");
    let _ = Config::new("c");
}
