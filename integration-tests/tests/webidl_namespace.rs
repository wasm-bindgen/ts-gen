//! @ts-gen --ir dom/dom.tw --export WebAssembly

#![cfg(target_arch = "wasm32")]

use js_sys::RangeError;
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_namespace::web_assembly;

const EMPTY_MODULE: &[u8] = b"\0asm\x01\0\0\0";

#[wasm_bindgen_test]
fn a_namespace_operation_is_a_function_of_its_module() {
    assert!(web_assembly::validate_with_slice(EMPTY_MODULE));
    assert!(!web_assembly::validate_with_slice(b"\0asm"));
}

#[wasm_bindgen_test]
async fn a_namespace_interface_is_named_in_its_module() {
    let bytes = js_sys::Uint8Array::new_from_slice(EMPTY_MODULE);
    let module: web_assembly::Module = web_assembly::compile(&bytes.buffer()).await.unwrap();
    assert_eq!(web_assembly::Module::exports(&module).len(), 0);
}

// A memory past its maximum and a table index past its length, neither of
// which Gecko's WebIDL marks.
#[wasm_bindgen_test]
fn a_namespace_interface_s_operation_that_throws_is_an_error() {
    let descriptor = web_assembly::MemoryDescriptor::builder(1.0)
        .maximum(1.0)
        .build();
    let memory = web_assembly::Memory::new(&descriptor).unwrap();
    assert_eq!(memory.grow(0.0).unwrap(), 1.0);
    let error = memory.grow(1.0).unwrap_err();
    assert!(error.is_instance_of::<RangeError>());

    let descriptor = web_assembly::TableDescriptor::new(web_assembly::TableKind::Externref, 1.0);
    let table = web_assembly::Table::new(&descriptor).unwrap();
    assert!(table.get(0.0).unwrap().is_undefined());
    let error = table.get(1.0).unwrap_err();
    assert!(error.is_instance_of::<RangeError>());
    assert!(table.set_with_value(1.0, &JsValue::NULL).is_err());
}
