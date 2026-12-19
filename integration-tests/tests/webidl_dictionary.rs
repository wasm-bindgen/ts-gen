//! @ts-gen --ir dom/dom.tw --export CustomEvent File AesKeyGenParams

#![cfg(target_arch = "wasm32")]

use js_sys::{JsString, Object};
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_dictionary::{
    AesKeyGenParams, Algorithm, BlobPart, BlobPropertyBag, CustomEvent, CustomEventInit, EventInit,
    File, FilePropertyBag,
};

#[wasm_bindgen_test]
fn a_dictionary_is_an_object_of_its_members() {
    let init = EventInit::new();
    assert_eq!(init.bubbles(), None);
    init.set_bubbles(true);
    assert_eq!(init.bubbles(), Some(true));
    assert_eq!(Object::keys(&init).length(), 1);
}

#[wasm_bindgen_test]
fn a_dictionary_inherits_its_parents_members() {
    let init = CustomEventInit::<JsString>::builder_typed()
        .detail(&JsString::from("payload"))
        .cancelable(true)
        .build();
    let parent: &EventInit = &init;
    assert_eq!(parent.cancelable(), Some(true));
    let event = CustomEvent::new_with_event_init_dict("ping", &init).unwrap();
    assert!(event.cancelable());
    assert_eq!(event.detail(), "payload");

    let bag = FilePropertyBag::builder()
        .type_("text/plain")
        .last_modified(7.0)
        .build();
    let _: &BlobPropertyBag = &bag;
    let file = File::new_with_options(&[BlobPart::from("abc")], "a.txt", &bag).unwrap();
    assert_eq!(file.type_(), "text/plain");
    assert_eq!(file.last_modified(), 7.0);
}

#[wasm_bindgen_test]
fn a_required_member_is_an_argument_of_the_factory() {
    let params = AesKeyGenParams::new("AES-GCM", 256.0);
    assert_eq!(params.length(), 256.0);
    let algorithm: &Algorithm = &params;
    assert_eq!(algorithm.name(), "AES-GCM");
    assert_eq!(Object::keys(&params).length(), 2);
}
