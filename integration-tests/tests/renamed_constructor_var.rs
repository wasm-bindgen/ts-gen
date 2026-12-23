#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::renamed_constructor_var::{AlsoPlain, Bar, Foo, Late, Plain};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that a renamed interface + constructor variable is one class:
// the constructor returns the type the methods are on.
#[allow(dead_code)]
fn renamed_constructor_var_compiles() -> Result<(), wasm_bindgen::JsValue> {
    let foo: Foo = Foo::new()?;
    foo.bar()?;
    let _: Foo = Foo::from(1.0)?;
    let bar: Bar = Bar::new(2.0)?;
    let _: String = bar.baz()?;
    let _: String = Bar::version();
    let late: Late = Late::new()?;
    late.go()?;
    let _: AlsoPlain = Plain::new()?;
    Ok(())
}
