//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

use js_sys::JsString;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::slice_args_mono::*;

#[wasm_bindgen_test]
fn generic_slices_arrive_as_arrays() {
    assert_eq!(generic::<f64>(&[1.0, 2.5]).unwrap(), "Array(1,2.5)");
    assert_eq!(generic::<u8>(&[3]).unwrap(), "Array(3)");
    assert_eq!(generic::<String>(&["a".to_string()]).unwrap(), "Array(a)");
    assert_eq!(
        generic::<JsString>(&[JsString::from("j")]).unwrap(),
        "Array(j)"
    );
}

#[wasm_bindgen_test]
fn class_generic_slices_arrive_as_arrays() {
    let bag = Bag::<f64>::new_typed().unwrap();
    assert_eq!(bag.take(&[1.5]).unwrap(), "Array(1.5)");
}

#[wasm_bindgen_test]
fn mixed_slice_modes_share_a_binding() {
    assert_eq!(
        mixed_generic_with_slice::<String>(&["a".to_string()], &[1.0], &[2.0]).unwrap(),
        "Array(a) Array(1) Float64Array(2)"
    );
}

#[wasm_bindgen_test]
fn a_buffer_takes_bytes_or_either_class() {
    use js_sys::{Float32Array, Uint8Array};
    let bytes = Uint8Array::new_from_slice(&[1, 2]);
    assert_eq!(hash(&[1u8, 2][..]).unwrap(), "Uint8Array(1,2)");
    assert_eq!(hash(vec![3u8]).unwrap(), "Uint8Array(3)");
    assert_eq!(hash(&bytes).unwrap(), "Uint8Array(1,2)");
    assert_eq!(hash(bytes.buffer()).unwrap(), "ArrayBuffer(1,2)");
    assert_eq!(
        hash(Float32Array::new_with_length(1)).unwrap(),
        "Float32Array(0,0,0,0)"
    );
    assert_eq!(store("k", "v").unwrap(), "k=v");
    assert_eq!(
        store_with_buffer("k", &[4u8][..]).unwrap(),
        "k=Uint8Array(4)"
    );
    assert_eq!(
        store_with_buffer("k", &bytes.buffer()).unwrap(),
        "k=ArrayBuffer(1,2)"
    );
    assert_eq!(
        concat(&[&[7u8][..], &[8u8, 9][..]]).unwrap(),
        "Uint8Array(7)+Uint8Array(8,9)"
    );
    assert_eq!(concat(&[bytes.buffer()]).unwrap(), "ArrayBuffer(1,2)");
    // Where `undefined` can't be omitted the argument still takes a class.
    assert_eq!(
        decode_with_input_and_label(Some(&[1u8][..]), "x").unwrap(),
        "x:Uint8Array(1)"
    );
    assert_eq!(
        decode_with_input_and_label(Some(bytes.buffer()), "x").unwrap(),
        "x:ArrayBuffer(1,2)"
    );
    assert_eq!(
        decode_with_input_and_label(None::<&[u8]>, "x").unwrap(),
        "x:none"
    );
}

#[wasm_bindgen_test]
async fn a_buffer_reads_as_its_bytes_or_its_handle() {
    use js_sys::Uint8Array;
    let bytes = Uint8Array::new_from_slice(&[1, 2]);
    assert_eq!(echo(&bytes.buffer()).unwrap(), [1, 2]);
    assert_eq!(echo(&[5u8, 6][..]).unwrap(), [5, 6]);
    assert!(matches!(
        echo_js_buffer(&bytes.buffer()).unwrap(),
        Buffer::ArrayBuffer(b) if b.byte_length() == 2
    ));
    // A view is its own window of its buffer, whatever its element.
    assert_eq!(slab("buffer").unwrap(), [1, 2, 3]);
    assert_eq!(slab("bytes").unwrap(), [2, 3]);
    assert_eq!(slab("floats").unwrap(), [0, 0, 128, 63, 0, 0, 0, 64]);
    assert_eq!(slab("view").unwrap(), [8, 7]);
    assert_eq!(maybe_slab().unwrap(), None);
    assert_eq!(maybe_slab_with_kind("view").unwrap(), Some(vec![8, 7]));
    assert_eq!(slab_later("floats").await.unwrap().len(), 8);
    let slab = Slab::new("bytes").unwrap();
    assert_eq!(slab.data(), [2, 3]);
    assert_eq!(slab.bytes().unwrap(), [2, 3]);
    assert_eq!(Slab::of("view").unwrap(), [8, 7]);
}

#[wasm_bindgen_test]
fn buffer_bytes_are_a_copy_unless_viewed() {
    assert!(owned(&[1u8, 2][..]).unwrap());
    assert!(!owned_view(&[1u8, 2][..]).unwrap());
    assert_eq!(peek(&[5u8, 6][..]).unwrap(), "Uint8Array(5,6)");
    // The view is the slice: the `Uint8Array` beside it has no copy.
    assert_eq!(peek_bytes(&[5u8, 6][..]).unwrap(), "view:Uint8Array(5,6)");
    let bytes = js_sys::Uint8Array::new_from_slice(&[5, 6]);
    assert_eq!(
        peek_bytes(&bytes.buffer()).unwrap(),
        "whole:ArrayBuffer(5,6)"
    );
    assert_eq!(
        peek_bytes_with_uint8_array(&bytes).unwrap(),
        "whole:Uint8Array(5,6)"
    );
    // A buffer that can be `null` is still the one argument, its bytes a
    // view, and the `null` a call of its own.
    assert_eq!(
        peek_maybe(&[5u8, 6][..], "a").unwrap(),
        "a:view:Uint8Array(5,6)"
    );
    assert_eq!(peek_maybe_with_null("a").unwrap(), "a:null");
    assert_eq!(peek_view_with_slice(&[5, 6]).unwrap(), "view:5,6");
    let mut written = [1, 2, 3];
    scramble_view_with_slice(&mut written).unwrap();
    assert_eq!(written, [3, 2, 1]);
    // A view of any other element is a binding of its own, and the
    // buffer's bytes the copy they were.
    assert_eq!(
        peek_elements_with_f32_slice(&[0.5, 2.0], "a").unwrap(),
        "a:view:Float32Array(0.5,2)"
    );
    assert_eq!(
        peek_elements(&[1u8, 2][..], "a").unwrap(),
        "a:whole:Uint8Array(1,2)"
    );
    let mut doubled: [u16; 2] = [1, 300];
    double_elements_with_slice(&mut doubled).unwrap();
    assert_eq!(doubled, [2, 600]);
    assert_eq!(peek_as("a", &[5u8][..]).unwrap(), "a:Uint8Array(5)");
    let item = Item::new("i").unwrap();
    assert_eq!(
        peek_as_with_item(&item, &[6u8][..]).unwrap(),
        "i:Uint8Array(6)"
    );
}
