#![cfg(target_arch = "wasm32")]

use wasm_bindgen_test::*;

use ts_gen_integration_tests::slice_hints::*;

#[wasm_bindgen_test]
fn view_aliases_wasm_memory_and_copy_detaches() {
    let mut buf = vec![1.0, 2.0];
    keep_view_with_data_slice(&buf).unwrap();
    buf[0] = 9.0;
    // The retained view reads through to the caller's buffer.
    assert_eq!(first().unwrap(), 9.0);

    keep_copy_with_slice(&buf).unwrap();
    buf[0] = 5.0;
    // The retained copy is detached from it.
    assert_eq!(first().unwrap(), 9.0);
}

#[wasm_bindgen_test]
fn unshared_view_copies_only_under_atomics() {
    let mut buf = vec![1, 2];
    keep_unshared_view_with_data_slice(&buf).unwrap();
    buf[0] = 9;
    // An atomics build's memory is shared, so the callee gets a copy there.
    let expected = if cfg!(target_feature = "atomics") {
        1.0
    } else {
        9.0
    };
    assert_eq!(first().unwrap(), expected);

    keep_shared_view_with_data_slice(&buf).unwrap();
    buf[0] = 4;
    assert_eq!(first().unwrap(), 4.0);
}

#[wasm_bindgen_test]
fn mut_view_writes_land_in_the_slice() {
    let mut buf = [0u8; 3];
    fill_view_with_buf_slice(&mut buf).unwrap();
    assert_eq!(buf, [7, 7, 7]);
    #[cfg(not(target_feature = "atomics"))]
    {
        fill_unshared_view_with_buf_slice(&mut buf).unwrap();
        assert_eq!(buf, [6, 6, 6]);
    }
}

#[wasm_bindgen_test]
fn hints_select_the_wire_shape() {
    assert_eq!(entries_with_slice(&[-1, 2]).unwrap(), "Array(-1,2)");
    assert_eq!(bytes_with_slice(&[7, 8]).unwrap(), "Array(7,8)");
    assert_eq!(list_copy(&[0.5]).unwrap(), "Float64Array(0.5)");
    assert_eq!(list_view(&[0.5]).unwrap(), "Float64Array(0.5)");
    assert_eq!(digest_with_slice(&[7, 8]).unwrap(), "Uint8Array(7,8)");
    assert_eq!(
        digest(&js_sys::Uint8Array::new_from_slice(&[3])).unwrap(),
        "Uint8Array(3)"
    );
    let target = Target::builder().buffer_with_slice(&[0.5]).build();
    assert_eq!(describe_target(&target).unwrap(), "Float64Array(0.5)");
}
