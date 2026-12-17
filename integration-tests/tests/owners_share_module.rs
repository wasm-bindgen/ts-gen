#![cfg(target_arch = "wasm32")]

use wasm_bindgen_test::*;

use ts_gen_integration_tests::owners_share_module::{connect, listen, listen_2, Connect};

// Dictionaries need no backing module: the enums of `Connect` and of the
// function `connect` are apart in the one `mod connect`, and `listen`'s
// module stands beside the type of its name.
#[wasm_bindgen_test]
fn enums_of_owners_sharing_a_module_are_apart() {
    let made = Connect::new_with_str_and_f64("host", 80.0);
    assert!(matches!(made.address(), connect::Address2::String(s) if s == "host"));
    assert!(matches!(made.port(), connect::Port::F64(n) if n == 80.0));

    let of_function: connect::Address = true.into();
    assert!(matches!(of_function, connect::Address::Bool(true)));

    let heard = listen::new_with_bool(true);
    assert!(matches!(heard.port(), listen_2::Port::Bool(true)));
    let of_function: listen_2::Port2 = "80".into();
    assert!(matches!(of_function, listen_2::Port2::String(s) if s == "80"));
}
