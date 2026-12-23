//! @ts-gen --ir dom/dom.tw --export DOMException Event

#![cfg(target_arch = "wasm32")]

use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_consts::{
    DomException, DomExceptionAbortErr, Event, EventAtTarget, EventNone,
};

#[wasm_bindgen_test]
fn a_constant_reads_on_the_interface_object() {
    assert_eq!(DomException::abort_err_static(), DomExceptionAbortErr::_20);
    assert_eq!(Event::none_static(), EventNone::_0);
    assert_eq!(Event::at_target_static(), EventAtTarget::_2);
}

#[wasm_bindgen_test]
#[allow(deprecated)]
fn a_constant_reads_on_an_instance() {
    let aborted = DomException::new_with_message_and_name(Some("stopped"), "AbortError");
    assert_eq!(aborted.abort_err(), DomExceptionAbortErr::_20);
    assert_eq!(aborted.code(), DomExceptionAbortErr::_20 as u16);
    assert_eq!(aborted.name(), "AbortError");
}
