//! @ts-gen --ir dom/dom.tw --export EventTarget Event Headers

#![cfg(target_arch = "wasm32")]

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::{Function, JsString, Undefined};
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_callbacks::{
    Event, EventListener, EventListenerObject, EventTarget, Headers,
};

#[wasm_bindgen_test]
fn a_callback_function_is_called_with_its_arguments() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let types = seen.clone();
    let listener = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
        types.borrow_mut().push(event.type_())
    });
    let listener: &EventListener = listener.as_ref().unchecked_ref();
    let target = EventTarget::new();
    target.add_event_listener("ping", listener).unwrap();
    assert!(target.dispatch_event(&Event::new("ping")).unwrap());
    target.remove_event_listener("ping", listener).unwrap();
    target.dispatch_event(&Event::new("ping")).unwrap();
    assert_eq!(*seen.borrow(), ["ping"]);
}

#[wasm_bindgen_test]
fn a_callback_interface_is_an_object_of_its_operation() {
    let object: EventListenerObject = js_sys::eval(
        "globalThis.handledEvents = []; ({ handleEvent(event) { handledEvents.push(event.type); } })",
    )
    .unwrap()
    .unchecked_into();
    let target = EventTarget::new();
    target
        .add_event_listener_with_event_listener_object("ping", &object)
        .unwrap();
    target.dispatch_event(&Event::new("ping")).unwrap();
    target.dispatch_event(&Event::new("pong")).unwrap();
    let handled = js_sys::eval("handledEvents.join()").unwrap();
    assert_eq!(handled.as_string().as_deref(), Some("ping"));
}

#[wasm_bindgen_test]
fn a_typed_callback_states_its_parameters() {
    let headers = Headers::new().unwrap();
    headers.append("a", "1").unwrap();
    headers.append("b", "2").unwrap();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let pairs = seen.clone();
    let each = Closure::<dyn FnMut(JsString, JsString, Headers)>::new(
        move |value: JsString, name: JsString, _: Headers| {
            pairs
                .borrow_mut()
                .push((String::from(name), String::from(value)));
        },
    );
    let each: &Function<fn(JsString, JsString, Headers) -> Undefined> =
        each.as_ref().unchecked_ref();
    headers.for_each(each);
    assert_eq!(
        *seen.borrow(),
        [
            ("a".to_string(), "1".to_string()),
            ("b".to_string(), "2".to_string())
        ]
    );
}
