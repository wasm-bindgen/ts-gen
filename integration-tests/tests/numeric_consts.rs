#![cfg(target_arch = "wasm32")]

// A numeric literal declared readonly on a static side is a constant of
// the bindings: it equals what JS reads there, and it is a pattern.
use wasm_bindgen_test::*;

use ts_gen_integration_tests::numeric_consts::*;

#[wasm_bindgen_test]
fn a_static_constant_is_what_js_reads() {
    assert_eq!(Shape::SIDES, read("Shape.SIDES").unwrap());
    assert_eq!(Shape::HALF, read("Shape.HALF").unwrap());
    assert_eq!(Shape::LARGE, read("Shape.LARGE").unwrap());
    assert_eq!(Shape::MASK, read("Shape.MASK").unwrap());
    assert_eq!(Shape::ORDER, read("Shape.ORDER").unwrap());
    assert_eq!(Context::DEPTH, read("Context.DEPTH").unwrap());
}

#[wasm_bindgen_test]
fn a_stated_width_is_the_constants_type() {
    let kind: u16 = Shape::KIND;
    let below: i8 = Shape::BELOW;
    assert_eq!(f64::from(kind), read("Shape.KIND").unwrap());
    assert_eq!(f64::from(below), read("Shape.BELOW").unwrap());
    assert_eq!(
        f64::from(Node::ELEMENT_NODE),
        read("Node.ELEMENT_NODE").unwrap()
    );
    assert_eq!(f64::from(Node::TEXT_NODE), read("Node.TEXT_NODE").unwrap());
    assert_eq!(
        f64::from(filter::SHOW_ALL),
        read("Filter.SHOW_ALL").unwrap()
    );
    assert_eq!(
        f64::from(buffer_usage::MAP_WRITE),
        read("BufferUsage.MAP_WRITE").unwrap()
    );
}

#[wasm_bindgen_test]
fn a_namespace_constant_is_what_js_reads() {
    assert_eq!(filter::ACCEPT, read("Filter.ACCEPT").unwrap());
    assert_eq!(filter::REJECT, read("Filter.REJECT").unwrap());
    assert_eq!(
        node_filter::FILTER_ACCEPT,
        read("NodeFilter.FILTER_ACCEPT").unwrap()
    );
    assert_eq!(
        node_filter::FILTER_REJECT,
        read("NodeFilter.FILTER_REJECT").unwrap()
    );
    assert_eq!(
        buffer_usage::MAP_READ,
        read("BufferUsage.MAP_READ").unwrap()
    );
    assert_eq!(VERSION, read("VERSION").unwrap());
}

#[wasm_bindgen_test]
fn a_constant_declared_twice_is_one_of_the_width_either_states() {
    let max: u8 = limits::MAX;
    assert_eq!(f64::from(max), read("Limits.MAX").unwrap());
    assert_eq!(limits::MIN, read("Limits.MIN").unwrap());
}

#[wasm_bindgen_test]
fn an_object_a_type_query_names_is_read_as_a_value() {
    // No constants: the object's getter, and a getter per property.
    let object = level();
    assert_eq!(object.debug(), Level2Debug::_0);
    assert_eq!(object.info(), Level2Info::_1);
    assert_eq!(
        f64::from(object.debug() as u32),
        read("Level.DEBUG").unwrap()
    );
    assert_eq!(f64::from(object.info() as u32), read("Level.INFO").unwrap());
}

#[wasm_bindgen_test]
fn a_constant_is_named_in_upper_snake_case() {
    assert_eq!(Casing::MAX_VALUE, read("Casing.MAX_VALUE").unwrap());
    assert_eq!(Casing::MAX_VALUE_2, read("Casing.maxValue").unwrap());
    assert_eq!(Casing::_2D, read("Casing.2D").unwrap());
    // As web-sys cases one: a name written in upper case is itself.
    assert_eq!(Casing::TEXTURE_2D, read("Casing.TEXTURE_2D").unwrap());
    assert_eq!(Casing::FLOAT_MAT2X3, read("Casing.FLOAT_MAT2x3").unwrap());
    assert_eq!(Casing::INNER_HTML, read("Casing.innerHTML").unwrap());
}

#[wasm_bindgen_test]
fn a_parameter_spelled_as_a_constant_in_scope_is_respelled() {
    assert_eq!(packets::_1, read("Packets._1").unwrap());
    assert_eq!(
        packets::tag(&packets::Tagged::new("first")).unwrap(),
        "first"
    );
}

#[wasm_bindgen_test]
fn a_constant_is_a_pattern() {
    let describe = |node: &Node| match node.node_type() as u16 {
        Node::ELEMENT_NODE => "element",
        Node::TEXT_NODE => "text",
        _ => "other",
    };
    assert_eq!(describe(&Node::new(1.0).unwrap()), "element");
    assert_eq!(describe(&Node::new(3.0).unwrap()), "text");
    assert_eq!(describe(&Node::new(8.0).unwrap()), "other");

    let sides = match read("Shape.SIDES").unwrap() {
        Shape::HALF => "half",
        Shape::SIDES => "sides",
        _ => "other",
    };
    assert_eq!(sides, "sides");
}

#[wasm_bindgen_test]
fn a_literal_that_is_no_constant_is_still_read() {
    // On instances only, and beside a constant of another value.
    let shape = Shape::new().unwrap();
    assert_eq!(shape.dimensions(), ShapeDimensions::_2);
    assert_eq!(shape.order(), ShapeOrder::_2);
    // The instance side of an interface it implements, beside its constant.
    assert_eq!(Context::new().unwrap().depth(), ContextDepth::_256);
    // Writable, a union, a string and a boolean.
    assert_eq!(Shape::count(), ShapeCount::_3);
    assert_eq!(Shape::either(), ShapeEither::_1);
    assert_eq!(Shape::label(), ShapeLabel::Shape);
    assert!(Shape::closed());
    // A `let` beside a namespace's constants: a getter and a setter.
    assert_eq!(buffer_usage::cursor(), buffer_usage::CursorFive::_5);
    buffer_usage::set_cursor(buffer_usage::CursorFive::_5);
    assert_eq!(read("BufferUsage.cursor").unwrap(), 5.0);
}
