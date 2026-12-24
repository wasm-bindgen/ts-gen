//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

use js_sys::{JsNullable, JsOption, JsString, Nullable, Number, Object, Promise};

use ts_gen_integration_tests::nullability_mono::*;

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage of each read carrier and each write expansion under
// per-monomorphization.
#[allow(dead_code)]
fn nullability_mono_signatures_compile(
    settings: &Settings,
    slot: &Slot,
    js_string: &JsString,
    registry_value: &Registry,
    holder_value: &Holder<Nullable<String>>,
) {
    let _: Option<String> = settings.both();
    let _: Option<JsString> = settings.both_js_string();
    settings.set_both("x");
    settings.set_both(js_string);
    settings.set_both_with_null();
    settings.set_explicit(String::from("x"));
    settings.set_required(js_string);
    settings.set_empties_with_null();
    slot.set_optional("x");
    slot.set_optional_with_null();
    slot.set_required("x");
    slot.set_required_with_null();
    let _: Slot = Slot::builder().required("r").build();
    let _: Slot = Slot::builder()
        .required_with_null()
        .optional_with_null()
        .build();
    settings.set_key_with_str("k");
    settings.set_key_with_f64(1.0);
    settings.set_key_with_null();
    let _: Settings = Settings::builder("x").required("r").build();
    let _: Settings = Settings::builder(js_string)
        .key_with_f64(2.0)
        .key_with_null()
        .build();

    optional_with_x("x").unwrap();
    nullable(String::from("x")).unwrap();
    nullable_with_null().unwrap();
    let _: Option<String> = both_with_x(js_string).unwrap();
    let _: Option<JsString> = both_js_string().unwrap();
    scalar().unwrap();
    scalar_with_str("x").unwrap();
    scalar_with_str(js_string).unwrap();
    scalar_with_f64(1.0).unwrap();
    scalar_null_with_f64(1.0).unwrap();
    scalar_null("x").unwrap();
    scalar_optional_with_str(js_string).unwrap();
    let _: Option<JsString> = generic(js_string.clone()).unwrap();
    let _: Option<f64> = generic(1.0).unwrap();
    let _: Option<f64> = generic_with_null_typed().unwrap();
    let _: Option<String> = generic_both_with_x(String::from("x")).unwrap();

    pair(js_string).unwrap();
    pair_with_f64(1.0).unwrap();
    // `None` needs no turbofish: a string that can be `None` is `&str`.
    leading(Some("a"), 1.0).unwrap();
    leading(None, 1.0).unwrap();
    chain_with_a_and_b(None, 1.0).unwrap();
    chain_three_with_a_and_b_and_c(None, Some(1.0), true).unwrap();
    chain_union_with_str(js_string).unwrap();
    chain_union_with_str_and_b(None, 1.0).unwrap();
    chain_union_with_str_and_b(Some("a"), 1.0).unwrap();
    chain_alias_with_str(js_string).unwrap();
    chain_alias_with_registry(registry_value).unwrap();
    chain_alias_with_str_and_b(Some("a"), 1.0).unwrap();
    chain_alias_with_registry_and_b(registry_value, 1.0).unwrap();
    chain_alias_with_str_and_b(None, 1.0).unwrap();

    let _: Upload = Upload::builder_file("path").build();
    let _: Cover = Cover::new_image(js_string);
    let _: Cover = Cover::new_blank();
    let _: Attachment = Attachment::builder_inline(js_string, "name").build();

    // Inner positions: a received `Promise` takes the read carrier and a
    // generic user type the exact one; `js_sys` containers and callbacks
    // keep the `JsGeneric` handles their `T: JsGeneric` APIs need.
    let _: Promise<Option<JsString>> = registry_value.pending();
    let _: Promise<Option<Number>> = registry_value.settled();
    let _: Nullable<String> = holder_value.get().unwrap();
    let _: Holder<Option<f64>> = holder(holder_value).unwrap();
    let _: Option<f64> = holder(holder_value).unwrap().get().unwrap();
    let _: Object<JsOption<Number>> = record(&Object::new_typed()).unwrap();
    let _: Nullable<String> = Nullable::Null;
    let _: MaybeStr = Nullable::Value(String::from("x"));
    let _: JsNullable<JsString> = JsNullable::new();
}

// The awaited value of an async binding, and of a received `Promise`, takes
// its read carrier.
#[allow(dead_code)]
async fn nullability_mono_async_compile(registry_value: &Registry) {
    let _: Result<Option<Registry>, _> = fetch_null().await;
    let _: Result<Option<f64>, _> = fetch_optional().await;
    let _: Result<Option<String>, _> = fetch_both().await;
    let _: Result<Option<f64>, _> = fetch_generic_typed::<f64>().await;
    let _: Result<Option<JsString>, _> =
        wasm_bindgen_futures::JsFuture::from(registry_value.pending()).await;
}
