#![cfg(target_arch = "wasm32")]

use js_sys::{Array, Function, JsString, Number};
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::mixin_scopes::{
    Base, Both, Fixed, HasItem, Hooks, Item, Label, Listed, Mapper, Merged, Mix, Queue, Slot, Task,
    Walker, U2,
};

// The fixture has no backing module, so the globals are installed before
// the bindings first read them.
fn install() {
    js_sys::eval(
        "{ const Mapped = class {
           pick(u) { return u; }
           or(v) { return v === undefined ? this.held : v; }
           only(keep) { return [this.held].filter(keep); }
         };
         globalThis.Fixed = class extends Mapped { held = { n: 7 }; };
         globalThis.Listed = class extends Mapped { held = ['a', 'b']; };
         globalThis.Label = class extends Mapped { held = 'label'; };
         globalThis.Queue = class {
           constructor(value) { this.value = value; this.last = { n: 1 }; }
           item() { return this.last; }
           put(i) { this.last = i; }
         };
         globalThis.Slot = class {
           constructor(value) { this.value = value; }
           map(f) { return { u: f(this.value) }; }
         };
         globalThis.Walker = class {
           left = ['x', 'y'];
           next() { return this.left.length ? { done: false, value: this.left.shift() } : { done: true }; }
           [Symbol.iterator]() { return this; }
         };
         globalThis.Task = class { start() { return 1; } };
         globalThis.Base = class { base() { return 'base'; } };
         globalThis.Merged = class extends globalThis.Base { mixed() { return 'mixed'; } };
         globalThis.Both = class {
           iterator() { return 3; }
           [Symbol.iterator]() { return ['p', 'q'][Symbol.iterator](); }
         }; }",
    )
    .unwrap();
}

#[wasm_bindgen_test]
fn a_copys_own_type_parameter_reads_at_the_interfaces_arguments() {
    install();
    let fixed = Fixed::new().unwrap();
    // The default of `or<V = T>` is the argument `Item`.
    let held: Item = fixed.or().unwrap();
    assert_eq!(held.n(), 7.0);
    let picked: Item = fixed.pick(&Item::new(2.0)).unwrap();
    assert_eq!(picked.n(), 2.0);
    let keep = Closure::<dyn Fn(Item) -> bool>::new(|item: Item| item.n() > 1.0);
    let keep: &Function<fn(Item) -> js_sys::Boolean> = keep.as_ref().unchecked_ref();
    assert_eq!(fixed.only(keep).unwrap().len(), 1);
    let _: &Mapper<Item> = fixed.as_ref();

    let listed = Listed::<JsString>::new_typed().unwrap();
    let held: Vec<JsString> = listed.or().unwrap();
    assert_eq!(held, ["a", "b"]);
    let _: &Mapper<Array<JsString>> = listed.as_ref();

    assert_eq!(Label::new().unwrap().or().unwrap(), "label");
}

#[wasm_bindgen_test]
fn a_copy_names_a_declaration_past_a_type_parameter_of_its_name() {
    install();
    // `Queue<Item>`'s parameter is a number here, and `item()` still
    // returns the interface `Item`.
    let queue = Queue::new(&Number::from(5)).unwrap();
    assert_eq!(queue.value().value_of(), 5.0);
    assert_eq!(queue.item().unwrap().n(), 1.0);
    queue.put(&Item::new(9.0)).unwrap();
    let item: Item = queue.item().unwrap();
    assert_eq!(item.n(), 9.0);
    let _: &HasItem = queue.as_ref();

    let slot = Slot::new(&Number::from(4)).unwrap();
    let double = Closure::<dyn Fn(Number) -> Number>::new(|n: Number| (n.value_of() * 2.0).into());
    let double: &Function<fn(Number) -> Number> = double.as_ref().unchecked_ref();
    let mapped: U2 = slot.map(double).unwrap();
    assert_eq!(mapped.u(), 8.0);
}

#[wasm_bindgen_test]
fn a_class_implements_an_interface_without_its_optional_members() {
    install();
    let walker = Walker::new().unwrap();
    // `Iterator`'s own `next` reads what the class's does.
    let iterator: &js_sys::Iterator<JsString> = walker.as_ref();
    assert_eq!(iterator.next().unwrap().value(), "x");

    let task = Task::new().unwrap();
    assert_eq!(task.start().unwrap(), 1.0);
    // The class has no `stop`: the call is there, and throws.
    assert!(task.stop().is_err());
    let _: &Hooks = task.as_ref();
}

#[wasm_bindgen_test]
fn a_merged_class_extends_its_class_once() {
    install();
    let merged = Merged::new().unwrap();
    assert_eq!(merged.mixed().unwrap(), "mixed");
    let base: &Base = merged.as_ref();
    assert_eq!(base.base().unwrap(), "base");
    let _: &Mix = merged.as_ref();
}

#[wasm_bindgen_test]
fn a_reference_iterates_the_symbol_beside_a_method_named_iterator() {
    install();
    let both = Both::new().unwrap();
    assert_eq!(both.iterator().unwrap(), 3.0);
    let seen: Vec<String> = (&both).into_iter().map(String::from).collect();
    assert_eq!(seen, ["p", "q"]);
}
