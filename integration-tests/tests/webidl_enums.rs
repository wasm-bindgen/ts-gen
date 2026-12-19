//! @ts-gen --ir dom/dom.tw --export Request

#![cfg(target_arch = "wasm32")]

use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_enums::{
    Request, RequestCredentials, RequestInit, RequestMode,
};

#[wasm_bindgen_test]
fn an_enum_is_written_and_read_as_its_string() {
    let init = RequestInit::builder()
        .mode(RequestMode::SameOrigin)
        .credentials(RequestCredentials::Omit)
        .build();
    assert_eq!(init.mode(), Some(RequestMode::SameOrigin));
    let request = Request::new_with_str_and_init("https://example.com/", &init).unwrap();
    assert_eq!(request.mode(), RequestMode::SameOrigin);
    assert_eq!(request.credentials(), RequestCredentials::Omit);
}

#[wasm_bindgen_test]
fn an_optional_enum_member_is_absent() {
    assert_eq!(RequestInit::new().mode(), None);
    let request = Request::new_with_str("https://example.com/").unwrap();
    assert_eq!(request.mode(), RequestMode::Cors);
}
