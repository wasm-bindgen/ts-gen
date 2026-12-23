#![cfg(target_arch = "wasm32")]

use wasm_bindgen::JsValue;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::module_export_assignment::{
    check,
    module_export_assignment::{counter::Counter, global},
    nested, strict_equal, version,
};

// The members of the namespace the module assigns with `export =` are module
// exports, so these only pass when they bind as `import { strictEqual }`
// rather than through a `check` export the module does not have.
#[wasm_bindgen_test]
fn export_assigned_namespace_members_are_module_exports() {
    assert!(strict_equal(&JsValue::from(1), &JsValue::from(1)).unwrap());
    assert!(!strict_equal(&JsValue::from(1), &JsValue::from(2)).unwrap());
    assert_eq!(version(), "1.0");
    assert_eq!(nested::run().unwrap(), "nested");
}

// The assigned binding is the module's default export.
#[wasm_bindgen_test]
fn export_assigned_binding_is_the_default_export() {
    check(&JsValue::TRUE).unwrap();
    let counter = Counter::new(1.0).unwrap();
    counter.increment().unwrap();
    assert_eq!(counter.value(), 2.0);
}

// A global namespace the module assigns is the module, so its members bind as
// the module's exports rather than through a `SharedGreeter` global.
#[wasm_bindgen_test]
fn export_assigned_global_namespace_members_are_module_exports() {
    assert_eq!(global::greet("a").unwrap(), "hello a");
    let greeter = global::Greeter::new("hi").unwrap();
    assert_eq!(greeter.greet("b").unwrap(), "hi b");
}
