#![cfg(target_arch = "wasm32")]

use js_sys::{Array, BigInt, Boolean, Function, JsNullable, JsString, Number, Undefined};

use ts_gen_integration_tests::nested_arrays::*;

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that every slice / `Vec` element has a wasm-bindgen ABI.
#[allow(dead_code)]
async fn nested_array_signatures_compile(
    grid: &Grid,
    callback: &Function<fn(Array<Array<JsString>>) -> Undefined>,
) {
    let _: Vec<Array<JsString>> = grid.rows().await.unwrap();
    grid.put_rows(&[Array::<Number>::new_typed()]).unwrap();
    let _: Vec<String> = grid.names().unwrap();
    let tags: Vec<Array<Boolean>> = grid.tags();
    grid.set_tags(&tags);

    let deep_rows: Vec<Array<Array<JsString>>> = deep().unwrap();
    put_deep(&deep_rows).unwrap();

    let rows: Vec<Array<JsString>> = readonly_rows(&[]).unwrap();
    let _: Vec<Array<JsString>> = generic_rows(&rows).unwrap();
    let _: Vec<Row> = alias_rows(&rows).unwrap();
    let _: Option<Vec<Array<JsString>>> = maybe_rows(&rows).unwrap();
    let _: Option<Vec<Array<JsString>>> = maybe_rows_with_null().unwrap();
    for_each_row(callback).unwrap();

    let strings: Vec<JsNullable<JsString>> = nullable_strings(&[]).unwrap();
    let _ = nullable_strings(&strings).unwrap();
    let nullable: Vec<JsNullable<Array<JsString>>> = nullable_rows(&[]).unwrap();
    let _ = nullable_rows(&nullable).unwrap();

    let bools: Vec<bool> = flags(&[]).unwrap();
    let _ = flags(&bools).unwrap();
    let _: Vec<String> = ids(&["a".to_string()]).unwrap();
    let _: Vec<String> = modes(&["a".to_string()]).unwrap();
    let _: Vec<f64> = counts(&[1.0]).unwrap();
    let big: Vec<BigInt> = bigints(&[]).unwrap();
    let _ = bigints(&big).unwrap();
    let _: Vec<Grid> = grids(&[grid.clone()]).unwrap();
}
