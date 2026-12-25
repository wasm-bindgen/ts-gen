#![cfg(target_arch = "wasm32")]

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::*;

use ts_gen_integration_tests::type_reach::{
    create_element_typed, indexed_map, indexed_typed, rooted_map, tag_map, task_event_map,
    wire_event_map, Anchor, Bag, CloseEvent, Event, HeldMap, IndexedMap, ListenOptions, Page, Part,
    Read, RootedMap, Tag, TagList, TagMap, TaskWire, Tuner, Wire, WireEventMap,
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
         globalThis.indexed = (type, value) => { globalThis.indexedLast = [type, value.depth]; };
         globalThis.createElement = (tag) => tag === 'a'
           ? { kind: 'html', name: tag, href: '/', visit() { return `visited ${this.href}`; } }
           : { kind: 'html', name: tag, draw() { return 2; } };
         globalThis.Page = class {
           createElement(tag) { return globalThis.createElement(tag); }
           find(selectors) {
             return ['a', 'canvas'].includes(selectors) ? this.createElement(selectors) : { kind: selectors };
           }
           querySelector(selectors) { return selectors === 'canvas' ? null : this.find(selectors); }
           querySelectorAll(selectors) {
             const items = [this.find(selectors), this.find(selectors)];
             return { length: items.length, item: (index) => items[index] };
           }
           closest(selectors) { return selectors === 'none' ? null : this.find(selectors); }
           async load(tag) { return this.createElement(tag); }
           createElementNS(namespace, name) {
             return namespace === 'tag' ? this.find(name) : { kind: namespace };
           }
         };",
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

// A lookup in the result is its marker's value: what a twin returns has
// that type's own members, and the plain name the type every key reads.
#[wasm_bindgen_test]
fn a_twin_returns_its_markers_value() {
    install();
    let page = Page::new().unwrap();
    let anchor = page.create_element_typed::<tag_map::A>().unwrap();
    assert_eq!(anchor.visit().unwrap(), "visited /");
    let canvas = page.create_element_typed::<tag_map::Canvas>().unwrap();
    assert_eq!(canvas.draw().unwrap(), 2.0);
    let tag: Tag = page.create_element("a").unwrap();
    assert_eq!(tag.name(), "a");
    let free = create_element_typed::<tag_map::A>().unwrap();
    assert_eq!(free.href(), "/");
    assert!(!JsValue::from(js_sys::Object::new()).has_type::<TagMap>());
}

// A result under an empty is an `Option` of the value, and one that takes
// the lookup as an argument takes the value.
#[wasm_bindgen_test]
fn a_twin_returns_its_markers_value_under_an_empty_and_as_an_argument() {
    install();
    let page = Page::new().unwrap();
    let found = page.query_selector_typed::<tag_map::A>().unwrap();
    assert_eq!(found.unwrap().visit().unwrap(), "visited /");
    let none = page.query_selector_typed::<tag_map::Canvas>().unwrap();
    assert!(none.is_none());
    let all = page.query_selector_all_typed::<tag_map::Canvas>().unwrap();
    assert_eq!(all.length(), 2.0);
    assert_eq!(all.item(1.0).unwrap().draw().unwrap(), 2.0);
    let erased = page.query_selector_all("a").unwrap();
    assert_eq!(erased.item(0.0).unwrap().kind(), "html");
}

// The overload of any string is the plain binding: a selector that is no
// key of the map finds what is no value of it, and the twin's key a value.
#[wasm_bindgen_test]
fn a_string_that_is_no_key_reads_what_any_string_does() {
    install();
    let page = Page::new().unwrap();
    let svg: Part = page.query_selector("svg").unwrap().unwrap();
    assert_eq!(svg.kind(), "svg");
    assert!(!svg.has_type::<Tag>());
    let anchor: Part = page.query_selector("a").unwrap().unwrap();
    assert_eq!(anchor.dyn_into::<Tag>().unwrap().name(), "a");
    let all: TagList<Part> = page.query_selector_all("svg").unwrap();
    assert_eq!(all.item(1.0).unwrap().kind(), "svg");
    // Under another name of the parameter too.
    let near: Option<Part> = page.closest("svg").unwrap();
    assert_eq!(near.unwrap().kind(), "svg");
    assert!(page.closest("none").unwrap().is_none());
    let anchor: Anchor = page.closest_typed::<tag_map::A>().unwrap().unwrap();
    assert_eq!(anchor.visit().unwrap(), "visited /");
    // No overload of `createElement` reads a string as less than a `Tag`.
    let tag: Tag = page.create_element("canvas").unwrap();
    assert_eq!(tag.kind(), "html");
    // Beside a literal the keyed overload is another call than the one
    // of any string, which is the literal's plain binding.
    let svg: Part = page.create_element_ns_tag("svg").unwrap();
    assert_eq!(svg.kind(), "svg");
    let other: Part = page.create_element_ns("math", "mi").unwrap();
    assert_eq!(other.kind(), "math");
}

// An awaited result is cast once awaited, and the promise handed back
// resolves to the value.
#[wasm_bindgen_test]
async fn a_twin_awaits_its_markers_value() {
    install();
    let page = Page::new().unwrap();
    let canvas = page.load_typed::<tag_map::Canvas>().await.unwrap();
    assert_eq!(canvas.draw().unwrap(), 2.0);
    let promise = page.load_typed_promise::<tag_map::A>();
    let anchor = wasm_bindgen_futures::JsFuture::from(promise).await.unwrap();
    assert_eq!(anchor.visit().unwrap(), "visited /");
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
