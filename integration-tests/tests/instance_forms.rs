#![cfg(target_arch = "wasm32")]

// The tests no `.d.ts` lowers to, from the IR written by hand in
// `ir/instance-forms.tw`: a class alone, a class bare among alternatives,
// a class as the kind of a property, a class an `--external` maps, a
// generic class, a `null` literal, a class named as a type of
// TypeScript's is, one of a namespace named as a keyword of Rust's is, a
// test no value passes and an integer past 2^53.
use wasm_bindgen::convert::TryFromJsValue;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::*;

use ts_gen_integration_tests::instance_forms::*;

// The IR has no backing module, so the globals are installed before the
// tests read them.
fn eval(js: &str) -> JsValue {
    js_sys::eval(
        "globalThis.Figure ??= class Figure {
            constructor(sides) { this.sides = sides; }
        };
        globalThis.type ??= {
            Point: class Point {
                constructor(x) { this.x = x; }
            },
        };
        globalThis.string ??= class {
            constructor(text) { this.text = text; }
        };
        globalThis.Box ??= class Box {
            constructor(item) { this.item = item; }
        };",
    )
    .unwrap();
    js_sys::eval(js).unwrap()
}

#[wasm_bindgen_test]
fn a_class_alone_is_any_instance_of_it() {
    assert!(eval("new Figure(3)").has_type::<AnyFigure>());
    assert!(!eval("({ sides: 3 })").has_type::<AnyFigure>());
    assert!(!eval("new type.Point(0)").has_type::<AnyFigure>());
}

#[wasm_bindgen_test]
fn a_class_among_alternatives_is_any_instance_of_it() {
    assert!(eval("new Figure(3)").has_type::<Placed>());
    assert!(eval("new Date()").has_type::<Placed>());
    // The class of the namespace `type` is told by its property too.
    assert!(eval("new type.Point(0)").has_type::<Placed>());
    assert!(!eval("new type.Point(1)").has_type::<Placed>());
    assert!(!eval("({ x: 0 })").has_type::<Placed>());
}

#[wasm_bindgen_test]
fn a_property_is_an_instance_of_a_class() {
    let sent =
        |by: &str, at: &str, to: &str| eval(&format!("({{ by: {by}, at: {at}, to: {to} }})"));
    assert!(sent("new Figure(4)", "new Date()", "new type.Point(1)").has_type::<Sent>());
    assert!(!sent("({ sides: 4 })", "new Date()", "new type.Point(1)").has_type::<Sent>());
    assert!(!sent("new Figure(4)", "'now'", "new type.Point(1)").has_type::<Sent>());
    assert!(!sent("new Figure(4)", "new Date()", "new Figure(1)").has_type::<Sent>());
    assert!(!eval("({ by: new Figure(4), at: new Date() })").has_type::<Sent>());
}

// `Pending` is no global: the test is of the class of the type the
// `--external` maps the name to, `js_sys::Promise`.
#[wasm_bindgen_test]
fn a_class_an_external_maps_is_the_class_of_its_type() {
    let kept = "Object.assign(Promise.resolve(), { state: 'kept' })";
    assert!(eval(kept).has_type::<Kept>());
    assert!(eval("({ by: Promise.resolve() })").has_type::<Kept>());
    assert!(!eval("Promise.resolve()").has_type::<Kept>());
    assert!(!eval("({ state: 'kept' })").has_type::<Kept>());
    assert!(!eval("({ by: { then() {} } })").has_type::<Kept>());
}

// `Box<T>` is `Box_<T>` in Rust, and the test names it without its
// argument.
#[wasm_bindgen_test]
fn a_generic_class_is_named_without_its_arguments() {
    assert!(eval("new Box(1)").has_type::<Boxed>());
    assert!(eval("({ in: new Box('a') })").has_type::<Boxed>());
    assert!(!eval("new Box(2)").has_type::<Boxed>());
    assert!(!eval("({ item: 1 })").has_type::<Boxed>());
    assert!(!eval("({ in: { item: 1 } })").has_type::<Boxed>());
}

#[wasm_bindgen_test]
fn a_property_is_null() {
    assert!(eval("({ left: null })").has_type::<Ended>());
    assert!(!eval("({ left: undefined })").has_type::<Ended>());
    assert!(!eval("({ left: 0 })").has_type::<Ended>());
    assert!(!eval("({})").has_type::<Ended>());
}

// The Rust type `string` is named `self::string` in the test, where the
// word alone is the type of TypeScript's.
#[wasm_bindgen_test]
fn a_class_named_as_a_type_of_typescripts_is_a_class() {
    assert!(eval("new string('a')").has_type::<Worded>());
    assert!(eval("({ of: new string('a') })").has_type::<Worded>());
    assert!(!eval("({ text: 'a' })").has_type::<Worded>());
    assert!(!eval("({ of: 'a' })").has_type::<Worded>());
    assert!(!eval("'a'").has_type::<Worded>());
}

#[wasm_bindgen_test]
fn a_test_no_value_passes_is_false_of_every_value() {
    for value in ["({ count: 1 })", "({ count: 'many' })", "({})", "1", "null"] {
        assert!(!eval(value).has_type::<Uncounted>());
    }
    assert!(eval("({ count: 1 })").has_type::<Counted>());
}

#[wasm_bindgen_test]
fn an_integer_is_the_number_js_reads_it_as() {
    assert!(eval("({ size: 9007199254740992 })").has_type::<Vast>());
    assert!(eval("({ size: 9007199254740993 })").has_type::<Vast>());
    assert!(!eval("({ size: 9007199254740994 })").has_type::<Vast>());
}

// The arm of `Counted` has a test no value passes, so a `Counted` is read
// by no variant, and the arm of `Figure` is told by a class alone among
// its alternatives.
#[wasm_bindgen_test]
fn a_variant_is_read_by_its_own_test() {
    let read = |js: &str| Read::try_from_js_value(eval(js));
    assert!(read("({ count: 1 })").is_err());
    assert!(matches!(
        read("Object.assign(new Figure(3), { by: new Figure(4) })"),
        Ok(Read::Figure(figure)) if figure.sides() == 3.0
    ));
    assert!(matches!(read("new type.Point(2)"), Ok(Read::Figure(_))));
    assert!(read("new Figure(3)").is_err());
    assert!(matches!(
        read("({ by: new Figure(4), at: new Date(), to: new type.Point(1) })"),
        Ok(Read::Sent(_))
    ));
}
