//! @ts-gen --ir dom/dom.tw --export TextEncoder TextDecoder Blob crypto

#![cfg(target_arch = "wasm32")]

use js_sys::Uint8Array;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_array::{crypto, Blob, BlobPart, TextDecoder, TextEncoder};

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

// `dom/views.txt` lists `encodeInto`'s destination as written into before
// the call returns, so a slice is lent as it is and filled in place.
#[wasm_bindgen_test]
fn a_typed_array_argument_is_a_slice_written_in_place() {
    let encoder = TextEncoder::new();
    let mut destination = [0u8; 8];
    let result = encoder.encode_into_with_slice("héllo", &mut destination);
    assert_eq!(result.read(), 5.0);
    assert_eq!(result.written(), 6.0);
    assert_eq!(&destination[..6], "héllo".as_bytes());
    assert_eq!(destination[6..], [0, 0]);
    // What doesn't fit whole isn't written: the `é` is two bytes.
    let mut short = [0u8; 2];
    let result = encoder.encode_into_with_slice("héllo", &mut short);
    assert_eq!((result.read(), result.written()), (1.0, 1.0));
    assert_eq!(short, [b'h', 0]);
}

// `decode(input)` copies its input as it runs, so the bytes are lent, a
// part of an array as that part. With `options`, a dictionary read after
// `input`, they are copied.
#[wasm_bindgen_test]
fn a_buffer_source_is_a_slice_read_in_place() {
    let decoder = TextDecoder::new().unwrap();
    let bytes = *b"h\xc3\xa9llo, world";
    assert_eq!(decoder.decode_with_slice(&bytes[..6]).unwrap(), "héllo");
    assert_eq!(decoder.decode_with_slice(&bytes[8..]).unwrap(), "world");
    assert_eq!(decoder.decode_with_slice(&[]).unwrap(), "");
}

// `getRandomValues` returns the array it fills, which a slice has no
// handle of: the overload of the bytes returns nothing. It rejects a
// shared memory, so an atomics build has no such overload.
#[wasm_bindgen_test]
fn a_type_parameter_s_view_is_a_slice_filled_in_place() {
    #[cfg(not(target_feature = "atomics"))]
    {
        let mut bytes = [0u8; 32];
        crypto().get_random_values_with_slice(&mut bytes).unwrap();
        assert_ne!(bytes, [0u8; 32]);
    }
    let array = Uint8Array::new_with_length(32);
    let filled = crypto().get_random_values(&array).unwrap();
    assert_ne!(filled.to_vec(), [0u8; 32]);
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
