#![cfg(target_arch = "wasm32")]

// A struct crosses by value: a binding that names one takes a Rust struct
// and writes a plain object of its fields, and reads one back out of the
// object JS answers with. Neither side holds the other's value.
use js_sys::{Function, RangeError};
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::structs::{
    geo, Box_, Canvas, Named, Point, Range, Segment, Shapes, Sized_,
};

// The fixture has no backing module, so its globals are installed before
// the tests read them. A canvas keeps what it was last given as `last`,
// and what it last answered with as `kept`.
pub(super) fn eval(js: &str) -> JsValue {
    js_sys::eval(
        "globalThis.Canvas ??= class Canvas {
            draw(p) {
                if (p.x < 0) throw new RangeError('a point left of the origin');
                this.last = p;
                this.kept = { x: p.x + 1, y: p.y + 1 };
                if (p.label !== undefined) this.kept.label = p.label + '!';
                return this.kept;
            }
            path() {
                return [{ x: 0, y: 0 }, { x: 1, y: 2, label: 'b' }, { x: 3, y: 4, label: undefined }];
            }
            segment(s) {
                this.last = s;
                this.given = arguments.length;
                if (s === undefined) return undefined;
                const width = s['line-width'];
                return {
                    from: s.to,
                    to: s.from,
                    tags: [...s.tags].reverse(),
                    'line-width': width === undefined ? null : width * 2,
                };
            }
            async measure() {
                return { from: { x: 0, y: 0, label: 'a' }, to: { x: 3, y: 4 }, tags: ['m'], 'line-width': 5 };
            }
        };
        globalThis.Geo ??= {
            bounds(points) {
                const of = (pick, axis) => pick(...points.map(p => p[axis]));
                return {
                    min: { x: of(Math.min, 'x'), y: of(Math.min, 'y') },
                    max: { x: of(Math.max, 'x'), y: of(Math.max, 'y'), label: points.length + ' points' },
                };
            },
        };",
    )
    .unwrap();
    js_sys::eval(js).unwrap()
}

/// What the JS `expr` is of `canvas`.
pub(super) fn of(canvas: &JsValue, expr: &str) -> JsValue {
    let read: Function = Function::new_with_args("canvas", &format!("return {expr};"));
    read.call1(&JsValue::UNDEFINED, canvas).unwrap()
}

pub(super) fn point(x: f64, y: f64, label: Option<&str>) -> Point {
    Point {
        x,
        y,
        label: label.map(String::from),
    }
}

/// An object of the methods of a `Shapes`, which keeps what it was last
/// given as `last`.
pub(super) fn shapes() -> Shapes {
    eval(
        "({
            box(named) {
                const box = { name: named.name, width: 1, height: 2 };
                if (named.name !== 'flat') box.depth = 3;
                return box;
            },
            fit(range, to) {
                this.last = range;
                this.to = to;
                if (range.end === null) return null;
                return { start: range.end, end: to === undefined ? null : to.width };
            },
            get bounds() {
                return { min: { x: 0, y: 0, label: 'min' }, max: { x: 1, y: 1 } };
            },
        })",
    )
    .unchecked_into()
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
    // JS is given a plain object, each field written in the order declared.
    assert_eq!(
        of(&canvas, "JSON.stringify(canvas.last)"),
        r#"{"x":1,"y":2,"label":"a"}"#
    );
    assert_eq!(
        of(
            &canvas,
            "Object.getPrototypeOf(canvas.last) === Object.prototype"
        ),
        true
    );
}

#[wasm_bindgen_test]
fn an_absent_field_is_no_property() {
    eval("");
    let canvas = Canvas::new().unwrap();
    let drawn = canvas.draw(&point(1.0, 2.0, None)).unwrap();
    assert_eq!(of(&canvas, "'label' in canvas.last"), false);
    assert_eq!(of(&canvas, "Object.keys(canvas.last).join()"), "x,y");
    // And a property JS leaves out is `None`.
    assert_eq!((drawn.x, drawn.y, drawn.label), (2.0, 3.0, None));
}

#[wasm_bindgen_test]
fn a_struct_holds_structs_and_lists() {
    eval("");
    let canvas = Canvas::new().unwrap();
    let segment = Segment {
        from: point(1.0, 2.0, Some("from")),
        to: point(3.0, 4.0, None),
        tags: vec!["a".to_string(), "b".to_string()],
        line_width: Some(1.5),
    };
    let back = canvas.segment_with_s(&segment).unwrap().unwrap();
    assert_eq!(
        of(&canvas, "JSON.stringify(canvas.last)"),
        r#"{"from":{"x":1,"y":2,"label":"from"},"to":{"x":3,"y":4},"tags":["a","b"],"line-width":1.5}"#
    );
    assert_eq!(
        (back.from.x, back.from.y, back.from.label),
        (3.0, 4.0, None)
    );
    assert_eq!(
        (back.to.x, back.to.y, back.to.label.as_deref()),
        (1.0, 2.0, Some("from"))
    );
    assert_eq!(back.tags, ["b", "a"]);
    assert_eq!(back.line_width, Some(3.0));
}

// `"line-width"?: number | null` is one empty outside `--strict-nullable`:
// a `None` is written as no property, and a `null` and an `undefined` are
// both read as `None`.
#[wasm_bindgen_test]
fn an_optional_field_reads_null_and_undefined_as_none() {
    eval("");
    let canvas = Canvas::new().unwrap();
    let mut segment = Segment {
        from: point(0.0, 0.0, None),
        to: point(1.0, 1.0, None),
        tags: Vec::new(),
        line_width: None,
    };
    let back = canvas.segment_with_s(&segment).unwrap().unwrap();
    assert_eq!(of(&canvas, "'line-width' in canvas.last"), false);
    // The canvas answers a width it wasn't given with `null`.
    assert_eq!(back.line_width, None);
    assert_eq!(back.tags.len(), 0);

    segment.line_width = Some(0.0);
    let back = canvas.segment_with_s(&segment).unwrap().unwrap();
    assert_eq!(of(&canvas, "canvas.last['line-width']"), 0.0);
    assert_eq!(back.line_width, Some(0.0));

    let canvas: Canvas = eval(
        "({ segment: () => ({ from: { x: 0, y: 0 }, to: { x: 0, y: 0 }, tags: [], 'line-width': undefined }) })",
    )
    .unchecked_into();
    assert_eq!(canvas.segment().unwrap().unwrap().line_width, None);
}

#[wasm_bindgen_test]
fn a_list_of_structs_is_a_vec() {
    eval("");
    let path = Canvas::new().unwrap().path().unwrap();
    let labels: Vec<_> = path.iter().map(|p| p.label.as_deref()).collect();
    assert_eq!(labels, [None, Some("b"), None]);
    let at: Vec<_> = path.iter().map(|p| (p.x, p.y)).collect();
    assert_eq!(at, [(0.0, 0.0), (1.0, 2.0), (3.0, 4.0)]);

    // A slice of them is an array of objects.
    let rect = geo::bounds(&[point(1.0, 5.0, None), point(4.0, 2.0, Some("b"))]).unwrap();
    assert_eq!((rect.min.x, rect.min.y, rect.min.label), (1.0, 2.0, None));
    assert_eq!(
        (rect.max.x, rect.max.y, rect.max.label.as_deref()),
        (4.0, 5.0, Some("2 points"))
    );
}

#[wasm_bindgen_test]
fn an_optional_struct_is_an_option() {
    eval("");
    let canvas = Canvas::new().unwrap();
    assert!(canvas.segment().unwrap().is_none());
    assert_eq!(of(&canvas, "canvas.given"), 0.0);
    let segment = Segment {
        from: point(0.0, 0.0, None),
        to: point(1.0, 1.0, None),
        tags: vec!["t".to_string()],
        line_width: None,
    };
    let back = canvas.segment_with_s(&segment).unwrap().unwrap();
    assert_eq!(back.tags, ["t"]);
    assert_eq!(of(&canvas, "canvas.given"), 1.0);
}

#[wasm_bindgen_test]
async fn a_promise_of_a_struct_is_awaited_as_one() {
    eval("");
    let segment = Canvas::new().unwrap().measure().await.unwrap();
    assert_eq!(segment.from.label.as_deref(), Some("a"));
    assert_eq!(
        (segment.to.x, segment.to.y, segment.to.label),
        (3.0, 4.0, None)
    );
    assert_eq!(segment.tags, ["m"]);
    assert_eq!(segment.line_width, Some(5.0));
}

#[wasm_bindgen_test]
fn neither_side_holds_the_other_s_value() {
    eval("");
    let canvas = Canvas::new().unwrap();
    let mut given = point(1.0, 2.0, Some("a"));
    let mut drawn = canvas.draw(&given).unwrap();
    given.x = 99.0;
    given.label = None;
    drawn.y = -1.0;
    assert_eq!(
        of(&canvas, "JSON.stringify(canvas.last)"),
        r#"{"x":1,"y":2,"label":"a"}"#
    );
    assert_eq!(
        of(&canvas, "JSON.stringify(canvas.kept)"),
        r#"{"x":2,"y":3,"label":"a!"}"#
    );
    // Nor does a write in JS reach the struct that was read.
    of(&canvas, "canvas.kept.x = 50");
    assert_eq!(drawn.x, 2.0);
    // Each call writes a new object of the struct as it then is.
    canvas.draw(&given).unwrap();
    assert_eq!(
        of(&canvas, "JSON.stringify(canvas.last)"),
        r#"{"x":99,"y":2}"#
    );
}

#[wasm_bindgen_test]
fn each_field_is_read_once_in_the_order_declared() {
    let canvas: Canvas = eval(
        "({
            reads: [],
            draw() {
                const read = (name, value) => (this.reads.push(name), value);
                return {
                    get label() { return read('label', 'l'); },
                    get y() { return read('y', 2); },
                    get x() { return read('x', 1); },
                };
            },
        })",
    )
    .unchecked_into();
    let drawn = canvas.draw(&point(0.0, 0.0, None)).unwrap();
    assert_eq!(
        (drawn.x, drawn.y, drawn.label.as_deref()),
        (1.0, 2.0, Some("l"))
    );
    assert_eq!(of(&canvas, "canvas.reads.join()"), "x,y,label");
}

#[wasm_bindgen_test]
fn a_binding_that_throws_is_caught_before_its_value_is_read() {
    eval("");
    let canvas = Canvas::new().unwrap();
    let error = canvas.draw(&point(-1.0, 0.0, None)).unwrap_err();
    assert!(error.is_instance_of::<RangeError>());
    // Nothing of the call that threw was kept, nor read.
    assert_eq!(of(&canvas, "canvas.last"), JsValue::UNDEFINED);
    let drawn = canvas.draw(&point(1.0, 0.0, None)).unwrap();
    assert_eq!((drawn.x, drawn.y), (2.0, 1.0));

    // What is thrown is the `Err`, whatever the call would have returned.
    let thrower: Canvas = eval(
        "({
            path() { throw new RangeError('no path'); },
            segment() { throw 'no segment'; },
        })",
    )
    .unchecked_into();
    assert!(thrower.path().unwrap_err().is_instance_of::<RangeError>());
    assert_eq!(thrower.segment().unwrap_err(), "no segment");
}

#[wasm_bindgen_test]
async fn a_promise_that_rejects_is_an_error_and_no_struct() {
    let canvas: Canvas =
        eval("({ async measure() { throw new RangeError('no measure'); } })").unchecked_into();
    let error = canvas.measure().await.unwrap_err();
    assert!(error.is_instance_of::<RangeError>());
}

#[wasm_bindgen_test]
fn a_nullable_field_is_written_as_null() {
    let shapes = shapes();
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
    assert_eq!(of(&shapes, "canvas.to === undefined"), true);

    let to = Sized_ {
        name: "s".to_string(),
        width: 8.0,
        height: 9.0,
    };
    let fit = shapes.fit_with_to(&closed, &to).unwrap().unwrap();
    assert_eq!((fit.start, fit.end), (2.0, Some(8.0)));
    assert_eq!(
        of(&shapes, "JSON.stringify(canvas.to)"),
        r#"{"name":"s","width":8,"height":9}"#
    );
}

#[wasm_bindgen_test]
fn a_struct_is_read_from_a_method_and_a_getter_beside_handles() {
    let shapes = shapes();
    // An interface is still a handle, and the struct that extends it has
    // its fields.
    let Box_ {
        name,
        width,
        height,
        depth,
    } = shapes.box_(&Named::new("crate")).unwrap();
    assert_eq!(
        (name.as_str(), width, height, depth),
        ("crate", 1.0, 2.0, Some(3.0))
    );
    assert_eq!(shapes.box_(&Named::new("flat")).unwrap().depth, None);

    let rect = shapes.bounds();
    assert_eq!(rect.min.label.as_deref(), Some("min"));
    assert_eq!((rect.max.x, rect.max.y, rect.max.label), (1.0, 1.0, None));
}

#[wasm_bindgen_test]
fn a_struct_is_cloned_and_printed() {
    let segment = Segment {
        from: point(0.0, 0.0, None),
        to: point(1.0, 1.0, Some("to")),
        tags: vec!["t".to_string()],
        line_width: None,
    };
    let copy = segment.clone();
    assert_eq!(copy.to.label.as_deref(), Some("to"));
    assert_eq!(
        format!("{:?}", copy.from),
        "Point { x: 0.0, y: 0.0, label: None }"
    );
}
