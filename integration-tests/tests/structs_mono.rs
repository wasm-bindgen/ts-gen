//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

// The `structs` fixture under mono: a binding's `Result` is of the struct
// read, as it is on the released ABI.
use js_sys::RangeError;
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::structs_mono::{geo, Canvas, Named, Point, Range, Segment, Shapes};

use super::structs::{eval, of};

fn point(x: f64, y: f64, label: Option<&str>) -> Point {
    Point {
        x,
        y,
        label: label.map(String::from),
    }
}

#[wasm_bindgen_test]
fn a_struct_s_fields_cross_both_ways() {
    eval("");
    let canvas = Canvas::new().unwrap();
    let drawn = canvas.draw(&point(1.0, 2.0, Some("a"))).unwrap();
    assert_eq!(
        (drawn.x, drawn.y, drawn.label.as_deref()),
        (2.0, 3.0, Some("a!"))
    );
    assert_eq!(
        of(&canvas, "JSON.stringify(canvas.last)"),
        r#"{"x":1,"y":2,"label":"a"}"#
    );
    let drawn = canvas.draw(&point(1.0, 2.0, None)).unwrap();
    assert_eq!(of(&canvas, "Object.keys(canvas.last).join()"), "x,y");
    assert_eq!(drawn.label, None);
}

#[wasm_bindgen_test]
fn a_binding_that_throws_is_an_error_and_no_struct() {
    eval("");
    let canvas = Canvas::new().unwrap();
    let error = canvas.draw(&point(-1.0, 0.0, None)).unwrap_err();
    assert!(error.is_instance_of::<RangeError>());
}

#[wasm_bindgen_test]
fn a_struct_holds_structs_and_lists() {
    eval("");
    let canvas = Canvas::new().unwrap();
    assert!(canvas.segment().unwrap().is_none());
    let segment = Segment {
        from: point(1.0, 2.0, Some("from")),
        to: point(3.0, 4.0, None),
        tags: vec!["a".to_string(), "b".to_string()],
        line_width: Some(1.5),
    };
    let mut back = canvas.segment_with_s(&segment).unwrap().unwrap();
    assert_eq!(
        of(&canvas, "JSON.stringify(canvas.last)"),
        r#"{"from":{"x":1,"y":2,"label":"from"},"to":{"x":3,"y":4},"tags":["a","b"],"line-width":1.5}"#
    );
    assert_eq!(back.to.label.as_deref(), Some("from"));
    assert_eq!(back.tags, ["b", "a"]);
    assert_eq!(back.line_width, Some(3.0));
    // What was read is no view of the object that was given.
    back.from.x = 99.0;
    assert_eq!(of(&canvas, "canvas.last.to.x"), 3.0);

    let path = canvas.path().unwrap();
    let labels: Vec<_> = path.iter().map(|p| p.label.as_deref()).collect();
    assert_eq!(labels, [None, Some("b"), None]);
    let rect = geo::bounds(&path).unwrap();
    assert_eq!((rect.min.x, rect.max.y), (0.0, 4.0));
}

#[wasm_bindgen_test]
async fn a_promise_of_a_struct_is_awaited_as_one() {
    eval("");
    let segment = Canvas::new().unwrap().measure().await.unwrap();
    assert_eq!(segment.from.label.as_deref(), Some("a"));
    assert_eq!(segment.tags, ["m"]);
    assert_eq!(segment.line_width, Some(5.0));
}

#[wasm_bindgen_test]
fn a_nullable_field_is_written_as_null() {
    let shapes: Shapes = super::structs::shapes().unchecked_into();
    let open = Range {
        start: 1.0,
        end: None,
    };
    assert!(shapes.fit(&open).unwrap().is_none());
    assert_eq!(
        of(&shapes, "JSON.stringify(canvas.last)"),
        r#"{"start":1,"end":null}"#
    );
    let closed = Range {
        start: 1.0,
        end: Some(2.0),
    };
    let fit = shapes.fit(&closed).unwrap().unwrap();
    assert_eq!((fit.start, fit.end), (2.0, None));
    let boxed = shapes.box_(&Named::new("crate")).unwrap();
    assert_eq!((boxed.name.as_str(), boxed.depth), ("crate", Some(3.0)));
    assert_eq!(shapes.bounds().min.label.as_deref(), Some("min"));
}
