#![cfg(target_arch = "wasm32")]

use wasm_bindgen::JsValue;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::namespace_nested::{other, outer, renamed};

// `Outer.Inner.Kind` and `Other.Inner.Kind` only differ by their outer
// segment, so they only coexist when the linked module keeps the full path.
#[wasm_bindgen_test]
fn nested_enums_keep_their_own_values() {
    assert_eq!(
        JsValue::from(outer::inner::Kind::A).as_string(),
        Some("a".to_string())
    );
    assert_eq!(
        JsValue::from(other::inner::Kind::X).as_string(),
        Some("x".to_string())
    );
    assert_eq!(outer::inner::Level::One as u32, 1);
}

// The fixture has no backing module, so the global namespace is installed
// before the bindings first read it.
#[wasm_bindgen_test]
fn nested_imports_bind_to_the_full_path() {
    js_sys::eval(
        "globalThis.Outer = { Inner: {
            run() { globalThis.Outer.Inner.ran = true; },
            LIMIT: 7,
            Thing: class { static make() { return new this(); } },
        } };",
    )
    .unwrap();

    outer::inner::run().unwrap();
    let ran = js_sys::eval("globalThis.Outer.Inner.ran").unwrap();
    assert_eq!(ran.as_bool(), Some(true));
    assert_eq!(outer::inner::limit(), 7.0);
    let _: outer::inner::Thing = outer::inner::Thing::make().unwrap();
}

// JS has a namespace's value by the names it is exported under, and not by
// the one its block declares it with.
#[wasm_bindgen_test]
fn renamed_exports_bind_to_their_exported_names() {
    js_sys::eval(
        "globalThis.Renamed = {
            shown() { return 'shown'; },
            also() { return 'also'; },
            total: 3,
            kept() { return 'kept'; },
            held() { return 'held'; },
            size: 5,
            extent: 6,
            Outer: { run() { return 'run'; } },
            create: Object.assign(() => 'made', { limit: 9 }),
            Shown: class { static make() { return new this(); } },
        };",
    )
    .unwrap();

    assert_eq!(renamed::shown().unwrap(), "shown");
    assert_eq!(renamed::also().unwrap(), "also");
    assert_eq!(renamed::total(), 3.0);
    // An `export` of its own keeps the declaration's name beside the list's.
    assert_eq!(renamed::kept().unwrap(), "kept");
    assert_eq!(renamed::held().unwrap(), "held");
    assert_eq!(renamed::size(), 5.0);
    assert_eq!(renamed::extent(), 6.0);
    // A nested namespace's members bind through its exported name.
    assert_eq!(renamed::outer::run().unwrap(), "run");
    assert_eq!(renamed::create().unwrap(), "made");
    assert_eq!(renamed::create::limit(), 9.0);
    let made: renamed::Hidden = renamed::Hidden::make().unwrap();
    let _: renamed::Shown = made;
    renamed::Hidden::new().unwrap();
}
