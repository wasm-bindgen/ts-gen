//! @ts-gen --ir dom/dom.tw --export File Blob CustomEvent AbortSignal

#![cfg(target_arch = "wasm32")]

use js_sys::Object;
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_upcast::{
    AbortSignal, Blob, BlobPart, CustomEvent, Event, EventTarget, File,
};

fn size(blob: &Blob) -> f64 {
    blob.size()
}

#[wasm_bindgen_test]
fn an_interface_derefs_to_its_parent() {
    let file = File::new(&[BlobPart::from("abc")], "a.txt").unwrap();
    assert_eq!(size(&file), 3.0);
    assert_eq!(file.name(), "a.txt");
    let event = CustomEvent::new("ping").unwrap();
    let parent: &Event = &event;
    assert_eq!(parent.type_(), "ping");
}

#[wasm_bindgen_test]
fn an_interface_is_an_instance_of_each_ancestor() {
    let signal = AbortSignal::abort();
    assert!(signal.is_instance_of::<EventTarget>());
    assert!(signal.is_instance_of::<Object>());
    let target: EventTarget = signal.into();
    assert!(target.dyn_into::<AbortSignal>().is_ok());
    let file = File::new(&[], "a.txt").unwrap();
    let blob: Blob = file.into();
    assert!(blob.is_instance_of::<File>());
    assert!(!Blob::new().unwrap().is_instance_of::<File>());
}
