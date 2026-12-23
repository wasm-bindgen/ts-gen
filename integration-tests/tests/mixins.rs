#![cfg(target_arch = "wasm32")]

// A class has the members of each interface it implements as its own,
// and is upcast to it; it derefs to the class it extends alone.
use js_sys::{JsString, Number, Object, RangeError};
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::mixins::*;

#[wasm_bindgen_test]
fn a_mixins_member_is_called_on_each_class_that_includes_it() {
    let button = Button::new("ok").unwrap();
    assert_eq!(button.click().unwrap(), 1.0);
    assert_eq!(button.click_with_times(2.0).unwrap(), 3.0);
    assert_eq!(button.on("key").unwrap(), "on:key");
    assert_eq!(button.on_click(2.0).unwrap(), "on:click:2");
    // A mixin's own mixin.
    assert_eq!(button.title(), "title:ok");
    assert_eq!(button.describe().unwrap(), "Button:ok");

    let link = Link::new("/home").unwrap();
    assert_eq!(link.click().unwrap(), 1.0);
    // The same mixin at another argument.
    link.set_label(7.0);
    assert_eq!(link.label(), 7.0);
    // The class's own member is the one it has.
    assert_eq!(link.describe().unwrap(), "link:/home");
}

#[wasm_bindgen_test]
fn a_property_of_a_mixin_is_the_classes() {
    let button = Button::new("ok").unwrap();
    assert!(button.onclick().is_none());
    let seen = std::rc::Rc::new(std::cell::Cell::new(0.0));
    let sink = seen.clone();
    let handler =
        Closure::<dyn FnMut(Number)>::new(move |count: Number| sink.set(count.value_of()));
    button.set_onclick(handler.as_ref().unchecked_ref());
    button.click_with_times(4.0).unwrap();
    assert_eq!(seen.get(), 4.0);
    button.set_onclick_with_null();
    assert!(button.onclick().is_none());
}

#[wasm_bindgen_test]
fn this_is_the_class() {
    let button: Button = Button::new("ok").unwrap().relabel("go").unwrap();
    assert_eq!(button.label(), "go");
    let link: Link = Link::new("/home").unwrap().relabel(2.0).unwrap();
    assert_eq!(link.label(), 2.0);
}

#[wasm_bindgen_test]
fn what_a_mixins_member_throws_each_copy_does() {
    let toggle = Toggle::new("t").unwrap();
    let error: RangeError = toggle.click_with_times(-1.0).unwrap_err();
    assert_eq!(error.message(), "a click can't be undone");
    assert_eq!(toggle.click(), Ok(1.0));
}

#[wasm_bindgen_test]
fn a_class_derefs_to_the_class_it_extends() {
    // Whichever parent TypeScript lists first.
    let toggle = Toggle::new("t").unwrap();
    assert_eq!(toggle.id(), "t");
    assert!(toggle.is_instance_of::<Widget>());
    toggle.click().unwrap();
    assert!(toggle.checked());
    // With no class to extend it is an object.
    let surface = Surface::new().unwrap();
    assert_eq!(surface.describe().unwrap(), "Surface:surface");
    assert!(!surface.is_instance_of::<Widget>());
    let _: &Object = &surface;
}

#[wasm_bindgen_test]
fn a_class_is_upcast_to_what_it_implements() {
    let button = Button::new("ok").unwrap();
    button.click().unwrap();
    let clickable: &Clickable = button.as_ref();
    assert_eq!(clicks(clickable).unwrap(), 1.0);
    assert_eq!(clickable.click().unwrap(), 2.0);
    let surface = Surface::new().unwrap();
    assert_eq!(clicks(surface.as_ref()).unwrap(), 0.0);
    let labelled: Labelled<JsString> = surface.into();
    assert_eq!(labelled.describe().unwrap(), "Surface:surface");
}

#[wasm_bindgen_test]
fn what_the_class_it_extends_implements_is_reached_through_it() {
    let icon = IconButton::new("ok", "star").unwrap();
    // `Button`'s, by deref.
    assert_eq!(icon.click().unwrap(), 1.0);
    assert_eq!(icon.title(), "title:ok");
    // Its own mixin's.
    assert!(icon.hover().unwrap());
    assert_eq!(icon.describe().unwrap(), "hovered:IconButton");
    assert_eq!(icon.icon(), "star");
}

#[wasm_bindgen_test]
fn the_first_mixin_to_name_a_member_gives_it() {
    let chip = Chip::new("tag").unwrap();
    assert_eq!(chip.describe().unwrap(), "Chip:tag");
    assert!(chip.hover().unwrap());
}

fn id_of(widget: impl AsRef<Widget>) -> String {
    widget.as_ref().id()
}

#[wasm_bindgen_test]
fn a_class_is_upcast_to_each_of_its_ancestors_in_one_step() {
    let icon = IconButton::new("ok", "star").unwrap();
    // The class its class extends.
    let widget: &Widget = icon.as_ref();
    assert_eq!(widget.id(), "ok");
    assert_eq!(id_of(icon.clone()), "ok");
    // What that class implements, and what the interface extends, at
    // its arguments.
    let titled: &Titled = icon.as_ref();
    assert_eq!(titled.title(), "title:ok");
    let labelled: &Labelled<JsString> = icon.as_ref();
    assert_eq!(String::from(labelled.label()), "ok");
    let widget: Widget = icon.into();
    assert_eq!(widget.id(), "ok");
}

#[wasm_bindgen_test]
fn the_chain_ends_at_a_class_whose_parents_the_input_does_not_state() {
    let error = ClickError::new(3.0).unwrap();
    assert_eq!(error.clicks(), 3.0);
    // `js_sys`'s `RangeError` derefs to its `Error`.
    assert_eq!(String::from(error.message()), "3 clicks");
    let range: RangeError = error.into();
    assert_eq!(String::from(range.message()), "3 clicks");
}
