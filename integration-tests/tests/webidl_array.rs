//! @ts-gen --ir dom/dom.tw --export TextEncoder TextDecoder Blob

#![cfg(target_arch = "wasm32")]

use js_sys::Uint8Array;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_array::{Blob, BlobPart, TextDecoder, TextEncoder};

#[wasm_bindgen_test]
fn a_string_crosses_as_utf8() {
    let bytes = TextEncoder::new().encode_with_input("héllo");
    assert_eq!(bytes.to_vec(), "héllo".as_bytes());
}

#[wasm_bindgen_test]
fn a_typed_array_argument_is_written_into() {
    let destination = Uint8Array::new_with_length(8);
    let result = TextEncoder::new().encode_into("abc", &destination);
    assert_eq!(result.read(), 3.0);
    assert_eq!(result.written(), 3.0);
    assert_eq!(&destination.to_vec()[..3], b"abc");
}

#[wasm_bindgen_test]
fn a_buffer_source_takes_a_slice_a_buffer_or_a_view() {
    let decoder = TextDecoder::new().unwrap();
    assert_eq!(decoder.decode_with_slice(b"abc").unwrap(), "abc");
    let view = Uint8Array::new_from_slice(b"abc");
    assert_eq!(
        decoder.decode_with_array_buffer(&view.buffer()).unwrap(),
        "abc"
    );
    assert_eq!(decoder.decode_with_typed_array(&view).unwrap(), "abc");
    assert_eq!(decoder.decode().unwrap(), "");
}

#[wasm_bindgen_test]
async fn an_array_buffer_is_returned() {
    let blob = Blob::new_with_blob_parts(&[BlobPart::from("abc")]);
    let buffer = blob.array_buffer().await.unwrap();
    assert_eq!(buffer.byte_length(), 3);
    assert_eq!(Uint8Array::new(&buffer).to_vec(), b"abc");
}
