//! @ts-gen --ir dom/dom.tw --export WebAssembly

#![cfg(target_arch = "wasm32")]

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
