#![cfg(target_arch = "wasm32")]

use js_sys::JsString;

use ts_gen_integration_tests::alias_generics::{hidden, uses};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that an instantiation left unchased, like `H.Triple<number>`,
// names an alias that is still emitted, and that an instantiation of a
// union alias is the enum of its arms. The generic union alias itself is
// no item.
#[allow(dead_code)]
fn unchased_instantiations_name_emitted_aliases(
    triple: &hidden::Triple<js_sys::Number, JsString>,
    hidden: &hidden::Hidden,
) {
    uses::triple(triple).unwrap();
    uses::either(1.0).unwrap();
    uses::either_with_e(hidden).unwrap();
    let _: uses::EitherE = hidden.into();
}
