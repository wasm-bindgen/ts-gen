//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

use js_sys::{Array, BigInt, Function, JsNullable, Number, Promise, Undefined};

use ts_gen_integration_tests::abi_tags_mono::*;
use wasm_bindgen::SafeInteger;

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that every `@tw-abi` scalar has a wasm-bindgen ABI, including a
// tagged leaf inside a generic handle, which stays a JS `Number`.
#[allow(dead_code)]
async fn rust_tag_mono_signatures_compile(
    response: &Response,
    callback: &Function<fn() -> Undefined>,
) {
    let _: u16 = response.status();
    let _: Option<u32> = response.content_length();
    let _: u32 = response.with_status(200).unwrap();
    let _: u32 = response.with_status_with_reason(200, "OK").unwrap();
    let _: u32 = response.count().await.unwrap();
    let _: Option<u32> = response.maybe_count().await.unwrap();
    response.upload_part(1).unwrap();
    let _: Vec<u8> = response.bytes().unwrap();
    response.listen(&[80, 443]).unwrap();
    let _: u64 = response.offset();
    let _: SafeInteger<u64> = response.size();
    let _: SafeInteger<i64> = response.delta();
    let _: Option<SafeInteger<u64>> = response.remaining();
    response.seek(SafeInteger::new(-1).unwrap()).unwrap();
    let _: Vec<SafeInteger<u64>> = response.sizes().unwrap();
    let total: u64 = response.total_size().await.unwrap().into();
    let _ = total;

    let closed: Promise<Number> = response.closed();
    let _: Number = response.closed().await.unwrap();
    let _: BigInt = response.total().await.unwrap();
    response.when_ready(&closed).unwrap();
    let matrix: Vec<Array<Number>> = response.matrix().unwrap();
    response.set_matrix(&matrix).unwrap();
    let codes: Vec<JsNullable<Number>> = response.codes().unwrap();
    response.set_codes(&codes).unwrap();

    let init = ResponseInit::builder().status(204).build();
    let _: Option<u16> = init.status();
    let _: ResponseInit = ResponseInitBuilder::from(init).status(404).build();
    let _: i32 = set_timeout(callback).unwrap();
    let _: i32 = set_timeout_with_ms(callback, 10u32).unwrap();
}
