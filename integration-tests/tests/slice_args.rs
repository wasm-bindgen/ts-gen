#![cfg(target_arch = "wasm32")]

use js_sys::{BigInt, JsString, Uint8Array, Uint8ClampedArray};
use wasm_bindgen_test::*;

use ts_gen_integration_tests::slice_args::*;

// Each view is the typed array of its element over the slice, in place.
#[wasm_bindgen_test]
fn a_buffer_lends_the_elements_its_hint_states() {
    assert_eq!(
        peek_elements_with_f32_slice(&[0.5, 2.0], "a").unwrap(),
        "a:view:Float32Array(0.5,2)"
    );
    assert_eq!(
        peek_elements_with_u16_slice(&[258, 3], "a").unwrap(),
        "a:view:Uint16Array(258,3)"
    );
    let bytes = Uint8Array::new_from_slice(&[1, 2]);
    assert_eq!(
        peek_elements_with_typed_array(&bytes, "a").unwrap(),
        "a:whole:Uint8Array(1,2)"
    );
    // The bytes it doesn't state are the buffer's copy.
    assert_eq!(
        peek_elements_with_slice(&[1, 2], "a").unwrap(),
        "a:whole:Uint8Array(1,2)"
    );
    assert_eq!(peek_elements_with_null("a").unwrap(), "a:null");
    let mut written: [u16; 3] = [1, 300, 5];
    double_elements_with_slice(&mut written).unwrap();
    assert_eq!(written, [2, 600, 10]);
}

#[wasm_bindgen_test]
fn slice_arguments_arrive_as_arrays() {
    assert_eq!(numbers(&[1.0, 2.5]).unwrap(), "Array(1,2.5)");
    assert_eq!(counts(&[3.0]).unwrap(), "Array(3)");
    assert_eq!(literals(&[1.0, 2.0]).unwrap(), "Array(1,2)");
    assert_eq!(levels(&[2.0]).unwrap(), "Array(2)");
    assert_eq!(
        strings(&["a".to_string(), "b".to_string()]).unwrap(),
        "Array(a,b)"
    );
    assert_eq!(flags(&[true, false]).unwrap(), "Array(true,false)");
    assert_eq!(bigints(&[BigInt::from(7)]).unwrap(), "Array(7)");
    assert_eq!(
        items(&[Item::new("x").unwrap(), Item::new("y").unwrap()]).unwrap(),
        "Array(x,y)"
    );
    assert_eq!(generic(&[JsString::from("g")]).unwrap(), "Array(g)");
}

#[wasm_bindgen_test]
fn typed_array_unions_pass_a_typed_copy() {
    assert_eq!(bytes_with_slice(&[1, 2]).unwrap(), "Uint8Array(1,2)");
    assert_eq!(
        bytes(&Uint8Array::new_from_slice(&[3])).unwrap(),
        "Uint8Array(3)"
    );
    assert_eq!(words_with_slice(&[-1]).unwrap(), "BigInt64Array(-1)");
    assert_eq!(
        unsigned_with_slice(&[u64::MAX]).unwrap(),
        "BigUint64Array(18446744073709551615)"
    );
    assert_eq!(buffered_with_slice(&[4]).unwrap(), "Uint8Array(4)");
    // The IR doesn't pair a `Uint8ClampedArray` with `number[]`.
    assert_eq!(clamped_with_slice(&[5.0, 255.0]).unwrap(), "Array(5,255)");
    assert_eq!(
        clamped(&Uint8ClampedArray::new_from_slice(&[6])).unwrap(),
        "Uint8ClampedArray(6)"
    );
    assert_eq!(pixels_with_slice(&[7]).unwrap(), "Uint8Array(7)");
    assert_eq!(floats().unwrap(), "none");
    assert_eq!(floats_with_slice(&[0.5]).unwrap(), "Float64Array(0.5)");
    assert_eq!(maybe_bytes_with_slice(&[5]).unwrap(), "Uint8Array(5)");
    assert_eq!(maybe_bytes().unwrap(), "none");
    assert_eq!(maybe_clamped_with_slice(&[6.0]).unwrap(), "Array(6)");
    assert_eq!(maybe_clamped().unwrap(), "none");
}

#[wasm_bindgen_test]
fn slice_modes_are_per_argument() {
    assert_eq!(
        mixed_with_slice(&[1.0], &[2]).unwrap(),
        "Array(1)|Uint8Array(2)"
    );
}

#[wasm_bindgen_test]
fn generic_array_spellings_lower_like_arrays() {
    assert_eq!(spelled(&["a".to_string()]).unwrap(), "Array(a)");
    assert_eq!(spelled_readonly(&[1.0]).unwrap(), "Array(1)");
    let handle: js_sys::Array<JsString> =
        wasm_bindgen::JsCast::unchecked_into(js_sys::Array::from_iter([JsString::from("h")]));
    assert_eq!(array_like(&handle).unwrap(), "Array(h)");
}

#[wasm_bindgen_test]
fn a_buffer_is_written_as_either_class() {
    let bytes = Uint8Array::new_from_slice(&[1, 2]);
    assert_eq!(hash_with_typed_array(&bytes).unwrap(), "Uint8Array(1,2)");
    assert_eq!(hash(&bytes.buffer()).unwrap(), "ArrayBuffer(1,2)");
    assert_eq!(peek_with_typed_array(&bytes).unwrap(), "Uint8Array(1,2)");
    assert_eq!(store("k", "v").unwrap(), "k=v");
    assert_eq!(
        store_with_array_buffer("k", &bytes.buffer()).unwrap(),
        "k=ArrayBuffer(1,2)"
    );
    assert_eq!(
        store_with_typed_array("k", &bytes).unwrap(),
        "k=Uint8Array(1,2)"
    );
    assert_eq!(hash_with_slice(&[1, 2]).unwrap(), "Uint8Array(1,2)");
    assert_eq!(store_with_slice("k", &[4]).unwrap(), "k=Uint8Array(4)");
    assert!(owned_with_slice(&[1, 2]).unwrap());
    assert_eq!(
        peek_bytes(&bytes.buffer()).unwrap(),
        "whole:ArrayBuffer(1,2)"
    );
    assert_eq!(
        peek_bytes_with_typed_array(&bytes).unwrap(),
        "whole:Uint8Array(1,2)"
    );
    assert_eq!(
        peek_bytes_with_uint8_array(&bytes).unwrap(),
        "whole:Uint8Array(1,2)"
    );
    // The `Uint8Array`'s copy is the slice, and the view is named after it.
    assert_eq!(
        peek_bytes_with_slice(&[1, 2]).unwrap(),
        "whole:Uint8Array(1,2)"
    );
    assert_eq!(
        peek_bytes_with_data_slice(&[1, 2]).unwrap(),
        "view:Uint8Array(1,2)"
    );
    let mut written = [1, 2, 3];
    scramble_with_slice(&mut written).unwrap();
    assert_eq!(written, [3, 2, 1]);
    assert_eq!(decode_with_slice(&[1]).unwrap(), "utf-8:Uint8Array(1)");
}

// The bytes lent are never `null`: the handle beside them is.
#[wasm_bindgen_test]
fn a_nullable_buffer_and_an_array_buffer_view_lend_their_bytes() {
    let bytes = Uint8Array::new_from_slice(&[1, 2]);
    assert_eq!(
        peek_maybe_with_slice(&[1, 2], "a").unwrap(),
        "a:view:Uint8Array(1,2)"
    );
    assert_eq!(
        peek_maybe(&bytes.buffer(), "a").unwrap(),
        "a:whole:ArrayBuffer(1,2)"
    );
    assert_eq!(peek_maybe_with_null("a").unwrap(), "a:null");
    assert_eq!(peek_view(&bytes).unwrap(), "whole:1,2");
    assert_eq!(peek_view_with_slice(&[1, 2, 3]).unwrap(), "view:1,2,3");
    assert_eq!(
        peek_view_with_slice_and_offset(&[1, 2, 3], 1.0).unwrap(),
        "view:2,3"
    );
    let mut written = [1, 2, 3];
    scramble_view_with_slice(&mut written).unwrap();
    assert_eq!(written, [3, 2, 1]);
    scramble_view_with_null().unwrap();
}

#[wasm_bindgen_test]
async fn a_buffer_reads_as_its_bytes_or_its_handle() {
    let bytes = Uint8Array::new_from_slice(&[1, 2]);
    assert_eq!(echo(&bytes.buffer()).unwrap(), [1, 2]);
    assert_eq!(echo_with_slice(&[5, 6]).unwrap(), [5, 6]);
    assert!(matches!(
        echo_js_buffer(&bytes.buffer()).unwrap(),
        Buffer::ArrayBuffer(b) if b.byte_length() == 2
    ));
    assert!(matches!(
        echo_with_typed_array_js_buffer(&bytes).unwrap(),
        Buffer::Uint8Array(b) if b.to_vec() == [1, 2]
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
