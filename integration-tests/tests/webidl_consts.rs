//! @ts-gen --ir dom/dom.tw --export DOMException Event

#![cfg(target_arch = "wasm32")]

use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_consts::{
    DOMException, DOMExceptionABORTERR, Event, EventATTARGET, EventNONE,
};

#[wasm_bindgen_test]
fn a_constant_reads_on_the_interface_object() {
    assert_eq!(DOMException::abort_err_static(), DOMExceptionABORTERR::_20);
    assert_eq!(Event::none_static(), EventNONE::_0);
    assert_eq!(Event::at_target_static(), EventATTARGET::_2);
}

#[wasm_bindgen_test]
fn a_constant_reads_on_an_instance() {
    let aborted = DOMException::new_with_message_and_name(Some("stopped"), "AbortError").unwrap();
    assert_eq!(aborted.abort_err(), DOMExceptionABORTERR::_20);
    assert_eq!(aborted.code(), DOMExceptionABORTERR::_20 as u32 as f64);
    assert_eq!(aborted.name(), "AbortError");
}
