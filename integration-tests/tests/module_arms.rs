#![cfg(target_arch = "wasm32")]

// A test names a class by the Rust type that imports it, so each is the
// class of that type's own module wherever the test is written: in the
// block of a module, among another module's types, or on the variant of
// an enum, which is in no block.
use wasm_bindgen::convert::TryFromJsValue;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::*;

use ts_gen_integration_tests::module_arms::module_arms::solids::{
    self, Block, Brick, CastResult, Cracked, Cube, LayResult, Solid, Tile,
};
use ts_gen_integration_tests::module_arms::*;

fn eval(js: &str) -> JsValue {
    js_sys::eval(js).unwrap()
}

#[wasm_bindgen_test]
fn an_interface_is_told_by_its_modules_class() {
    assert!(matches!(draw("triangle").unwrap(), DrawResult::Polygon(p) if p.side() == "three"));
    let square: JsValue = match draw("square").unwrap() {
        DrawResult::Square(square) => square.into(),
        DrawResult::Polygon(_) => panic!("expected the square"),
    };
    assert!(square.has_type::<Square>() && square.has_type::<Shape>());
    // An object with the property is no instance of the module's class,
    // and neither is one of a global class of its name.
    let loose = eval("({ kind: 'square', side: 2 })");
    assert!(!loose.has_type::<Square>() && !loose.has_type::<Polygon>());
    assert!(DrawResult::try_from_js_value(loose).is_err());
    let global = eval(
        "globalThis.Shape = class Shape {};
        Object.assign(new globalThis.Shape(), { kind: 'square', side: 2 })",
    );
    assert!(!global.has_type::<Square>());
    assert!(DrawResult::try_from_js_value(global).is_err());
    eval("delete globalThis.Shape");
}

// `Polygon` takes a square too, so the arm of `Square` ahead of it is
// told by the number its `side` is, in a test on the variant.
#[wasm_bindgen_test]
fn an_arm_is_told_by_a_modules_class_and_the_kind_of_a_property() {
    assert!(matches!(draw("square").unwrap(), DrawResult::Square(s) if s.side() == 2.0));
    assert!(matches!(draw("named").unwrap(), DrawResult::Polygon(p) if p.side() == "two"));
    assert!(matches!(solids::lay("brick").unwrap(), LayResult::Brick(b) if b.weight() == 2.0));
    assert!(matches!(solids::lay("heavy").unwrap(), LayResult::Block(b) if b.weight() == "a lot"));
    assert!(matches!(solids::lay("slab").unwrap(), LayResult::Block(b) if b.faces() == 6.0));
    let loose = eval("({ kind: 'brick', weight: 2 })");
    assert!(!loose.has_type::<Brick>() && !loose.has_type::<Block>());
    assert!(LayResult::try_from_js_value(loose).is_err());
}

#[wasm_bindgen_test]
fn an_interface_of_a_module_is_told_by_a_global_class() {
    assert!(matches!(fail("denied").unwrap(), FailResult::Denied(d) if d.code() == 6.0));
    assert!(matches!(fail("plain").unwrap(), FailResult::Hazard(h) if h.code() == 5.0));
    let hazard = eval("Object.assign(new globalThis.Hazard(1), { reason: 'denied' })");
    assert!(hazard.has_type::<Denied>() && !hazard.has_type::<Cracked>());
    assert!(!eval("({ reason: 'denied' })").has_type::<Denied>());
}

#[wasm_bindgen_test]
fn an_interface_of_a_module_is_told_by_a_class_of_the_standard_library() {
    assert!(matches!(abort("abort").unwrap(), AbortResult::Aborted(a) if a.message() == "abort"));
    assert!(matches!(abort("other").unwrap(), AbortResult::Error(e) if e.message() == "other"));
    assert!(!eval("({ name: 'AbortError' })").has_type::<Aborted>());
}

// In the module's own `pub mod`: its class, the class of the module above
// it and the global are each found from there.
#[wasm_bindgen_test]
fn a_test_names_the_class_of_another_module_and_a_global_from_a_module() {
    assert!(matches!(solids::cast("cube").unwrap(), CastResult::Cube(c) if c.faces() == 6.0));
    assert!(matches!(solids::cast("tile").unwrap(), CastResult::Tile(t) if t.name() == "tile"));
    assert!(matches!(solids::cast("cracked").unwrap(), CastResult::Cracked(c) if c.code() == 3.0));
    assert!(matches!(solids::cast("plain").unwrap(), CastResult::Solid(s) if s.faces() == 4.0));
    let tile: JsValue = match solids::cast("tile").unwrap() {
        CastResult::Tile(tile) => tile.into(),
        _ => panic!("expected the tile"),
    };
    assert!(tile.has_type::<Tile>() && tile.has_type::<Shape>());
    assert!(!tile.has_type::<Cube>() && !tile.has_type::<Solid>());
    for loose in [
        "({ kind: 'cube' })",
        "({ kind: 'tile' })",
        "({ reason: 'cracked' })",
    ] {
        let loose = eval(loose);
        assert!(!loose.has_type::<Cube>() && !loose.has_type::<Tile>());
        assert!(!loose.has_type::<Cracked>());
        assert!(CastResult::try_from_js_value(loose).is_err());
    }
}
