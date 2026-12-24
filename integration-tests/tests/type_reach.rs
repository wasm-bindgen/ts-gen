#![cfg(target_arch = "wasm32")]

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::*;

use ts_gen_integration_tests::type_reach::{
    indexed_map, indexed_typed, rooted_map, task_event_map, wire_event_map, Bag, CloseEvent, Event,
    HeldMap, IndexedMap, ListenOptions, Read, RootedMap, TaskWire, Tuner, Wire, WireEventMap,
};

// The fixture has no backing module, so the globals are installed before
// the bindings first read them.
fn install() {
    js_sys::eval(
        "globalThis.Wire = class {
           listeners = {};
           addEventListener(type, listener) { this.listeners[type] = listener; }
           dispatch(type) { this.listeners[type]?.({ type, code: 1006 }); }
         };
         globalThis.TaskWire = class extends globalThis.Wire {
           on(type, listener) { this.addEventListener(type, listener); }
         };
         globalThis.Tuner = class {
           constructor(options) { this.options = options; }
           set(key, value) { this.options[key] = value; }
         };
         globalThis.indexed = (type, value) => { globalThis.indexedLast = [type, value.depth]; };",
    )
    .unwrap();
}

// A `type interface` is the map of a `_typed` twin: a marker names its
// key, and the listener takes that key's value.
#[wasm_bindgen_test]
fn a_twin_is_over_a_type_interface() {
    install();
    let wire = Wire::new().unwrap();
    let code = Rc::new(RefCell::new(None));
    let sink = code.clone();
    let on_close = Closure::<dyn FnMut(CloseEvent)>::new(move |event: CloseEvent| {
        *sink.borrow_mut() = Some(event.code());
    });
    wire.add_event_listener_typed::<wire_event_map::Close>(on_close.as_ref().unchecked_ref())
        .unwrap();
    wire.dispatch("open").unwrap();
    assert_eq!(*code.borrow(), None);
    wire.dispatch("close").unwrap();
    assert_eq!(*code.borrow(), Some(1006.0));
}

// A map that extends a map has a marker for each key of its parent.
#[wasm_bindgen_test]
fn a_map_has_its_parents_keys() {
    install();
    let wire = TaskWire::new().unwrap();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    let on = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
        sink.borrow_mut().push(event.type_());
    });
    wire.on_typed::<task_event_map::Task>(on.as_ref().unchecked_ref())
        .unwrap();
    wire.on_typed::<task_event_map::Open>(on.as_ref().unchecked_ref())
        .unwrap();
    wire.dispatch("task").unwrap();
    wire.dispatch("open").unwrap();
    assert_eq!(*seen.borrow(), ["task", "open"]);
}

// What an index reads is a value: the dictionary a marker types is whole.
#[wasm_bindgen_test]
fn an_indexed_property_is_a_whole_dictionary() {
    install();
    indexed_typed::<indexed_map::Detail>(&Read::new(3.0)).unwrap();
    let last = js_sys::eval("globalThis.indexedLast.join()").unwrap();
    assert_eq!(last.as_string().as_deref(), Some("detail,3"));
}

// A map a signature takes is the dictionary it was, with its builder.
#[wasm_bindgen_test]
fn a_map_that_is_a_value_keeps_its_builder() {
    install();
    let options = ListenOptions::builder().once(true).label("a").build();
    let tuner = Tuner::new(&options).unwrap();
    tuner.set("label", Some(&"b".into())).unwrap();
    assert_eq!(tuner.options().label().as_deref(), Some("b"));
    assert_eq!(tuner.options().once(), Some(true));
}

// No value is a `type interface`: a checked cast to one never holds, and
// it has nothing a value would be made or read by. What nothing reaches,
// and a root, keep their constructors.
#[wasm_bindgen_test]
fn no_value_is_a_type_interface() {
    let object = JsValue::from(js_sys::Object::new());
    assert!(!object.has_type::<WireEventMap>());
    assert!(!object.has_type::<IndexedMap>());
    assert!(object.has_type::<Bag>());
    let event: Event = js_sys::eval("({ type: 'open' })").unwrap().unchecked_into();
    let held = HeldMap::new(&event);
    assert_eq!(held.open().type_(), "open");
    let rooted = RootedMap::new(&event);
    assert_eq!(rooted.open().type_(), "open");
    let _ = rooted_map::Open;
}
