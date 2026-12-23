//! @ts-gen --ir dom/dom.tw --export DOMException Event

#![cfg(target_arch = "wasm32")]

use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_consts::{DomException, Event};

// No call reads it: it is its value at the width WebIDL states.
#[wasm_bindgen_test]
fn a_constant_is_its_value_at_its_width() {
    const ABORTED: u16 = DomException::ABORT_ERR;
    assert_eq!(ABORTED, 20);
    assert_eq!(Event::NONE, 0u16);
    assert_eq!(Event::AT_TARGET, 2u16);
}

#[wasm_bindgen_test]
#[allow(deprecated)]
fn a_constant_is_what_js_reads() {
    let on_interface = js_sys::eval("DOMException.ABORT_ERR").unwrap();
    assert_eq!(on_interface, f64::from(DomException::ABORT_ERR));
    let on_instance = js_sys::eval("new DOMException().ABORT_ERR").unwrap();
    assert_eq!(on_instance, f64::from(DomException::ABORT_ERR));
    let on_interface = js_sys::eval("Event.AT_TARGET").unwrap();
    assert_eq!(on_interface, f64::from(Event::AT_TARGET));
    let aborted = DomException::new_with_message_and_name(Some("stopped"), "AbortError");
    assert_eq!(aborted.code(), DomException::ABORT_ERR);
    assert_eq!(aborted.name(), "AbortError");
    assert_eq!(Event::new("ping").event_phase(), Event::NONE);
}
