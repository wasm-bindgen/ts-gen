#![cfg(target_arch = "wasm32")]

use js_sys::{JsNullable, JsOption, JsString, Number, Object, Promise, Uint8Array};
use wasm_bindgen::JsCast;

use ts_gen_integration_tests::nullability::*;

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage of each read carrier (`Option<T>` whichever empties a read admits)
// and each write expansion, which keeps `null` as an arm of its own.
#[allow(dead_code)]
fn nullability_signatures_compile(
    settings: &Settings,
    slot: &Slot,
    registry_value: &Registry,
    body: &Body,
    holder_value: &Holder<JsNullable<JsString>>,
) {
    let _: Option<String> = settings.plain();
    let _: Option<String> = settings.nullable();
    let _: Option<String> = settings.both();
    let _: Option<Mode> = settings.mode();
    let _: Option<f64> = settings.limit();
    let _: Option<Vec<f64>> = settings.values();
    settings.set_both("x");
    settings.set_both_with_null();
    settings.set_mode(Mode::Fast);
    settings.set_mode_with_null();
    settings.set_limit(1.0);
    settings.set_limit_with_null();
    settings.set_owner(registry_value);
    settings.set_owner_with_null();
    settings.set_values(&[1.0]);
    settings.set_values_with_null();
    settings.set_key_with_str("k");
    settings.set_key_with_f64(1.0);
    settings.set_key_with_null();
    settings.set_explicit("x");
    settings.set_required("x");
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
    let _: Option<String> = settings.required();
    let _: Settings = Settings::new_with_null();
    let _: Settings = Settings::builder("x")
        .required("r")
        .explicit("e")
        .limit(1.0)
        .owner_with_null()
        .key_with_f64(2.0)
        .build();

    let _: Option<Registry> = Registry::last();
    let _: Option<Registry> = Registry::current();
    let _: Promise<JsNullable<JsString>> = registry_value.pending();
    let _: Promise<JsOption<Number>> = registry_value.settled();
    Registry::set_fallback(registry_value);
    Registry::set_fallback_with_null();

    let _: Result<Body, _> = Body::new("x");
    let _: Result<Body, _> = Body::new_with_null();
    let _: Result<Body, _> = Body::new_with_length("x", 1.0);
    let _: Result<Body, _> = Body::new_with_null_and_length(1.0);
    body.put("x").unwrap();
    body.put_with_null().unwrap();
    let _: Body = Body::from(registry_value).unwrap();
    let _: Body = Body::from_with_null().unwrap();

    optional().unwrap();
    optional_with_x("x").unwrap();
    nullable("x").unwrap();
    nullable_with_null().unwrap();
    let _: Option<String> = both().unwrap();
    let _: Option<String> = both_with_x("x").unwrap();
    optional_both().unwrap();
    optional_both_with_x("x").unwrap();
    let _: Option<String> = aliased_null("x").unwrap();
    let _: Option<String> = opt_aliased_null().unwrap();
    let _: Option<f64> = count_with_x(1.0).unwrap();
    count_null(1.0).unwrap();
    let _: Option<bool> = flag(true).unwrap();
    let _: Option<Registry> = registry_with_r(registry_value).unwrap();
    registry_null_with_null().unwrap();
    scalar().unwrap();
    scalar_with_str("x").unwrap();
    scalar_with_f64(1.0).unwrap();
    scalar_null_with_f64(1.0).unwrap();
    scalar_optional_with_str("x").unwrap();
    let _: Option<Mode> = mode_both_with_m(Mode::Slow).unwrap();
    let _: Option<JsString> = generic(&JsString::from("x")).unwrap();
    let _: Option<JsString> = generic_with_null_typed().unwrap();
    let _: Option<JsString> = generic_both_with_x(&JsString::from("x")).unwrap();
    let _: Option<Vec<f64>> = numbers_both_with_xs(&[1.0]).unwrap();
    numbers_optional_with_xs(&[1.0]).unwrap();
    bytes_with_slice(&[1]).unwrap();
    bytes_with_null().unwrap();
    bytes_both_with_slice(&[1]).unwrap();
    bytes_both_with_uint8_array(&Uint8Array::new_with_length(1)).unwrap();
    jsdoc_with_null().unwrap();
    pair("x").unwrap();
    pair_with_f64(1.0).unwrap();
    leading(Some("a"), 1.0).unwrap();
    leading(None, 1.0).unwrap();
    leading_null(None, 1.0).unwrap();
    trailing(1.0).unwrap();
    trailing_with_b(1.0, "b").unwrap();
    chain().unwrap();
    chain_with_a("a").unwrap();
    chain_with_a_and_b(Some("a"), 1.0).unwrap();
    chain_with_a_and_b(None, 1.0).unwrap();
    chain_optional_with_a_and_b(Some("a"), 1.0).unwrap();
    chain_three().unwrap();
    chain_three_with_a_and_b_and_c(Some("a"), None, false).unwrap();
    chain_union().unwrap();
    chain_union_with_str("a").unwrap();
    chain_union_with_slice(&["a".to_string()]).unwrap();
    chain_union_with_str_and_b(None, 1.0).unwrap();
    chain_union_with_slice_and_b(&["a".to_string()], 1.0).unwrap();
    chain_alias_with_str("a").unwrap();
    chain_alias_with_registry(registry_value).unwrap();
    chain_alias_with_str_and_b(Some("a"), 1.0).unwrap();
    chain_alias_with_registry_and_b(registry_value, 1.0).unwrap();
    chain_alias_with_str_and_b(None, 1.0).unwrap();
    let _: Object<JsOption<Number>> = record(&Object::new().unchecked_into()).unwrap();

    let _: Upload = Upload::builder_file("path").build();
    let _: Upload = Upload::builder_skip().path("p").build();
    let _: Cover = Cover::new_image("src");
    let _: Cover = Cover::new_blank();
    let _: Option<JsNullable<JsString>> = holder_value.value();
    let _: Holder<JsOption<Number>> = holder(holder_value).unwrap();
}

// The awaited value of a promise takes its read carrier around the sync
// return form.
#[allow(dead_code)]
async fn nullability_async_compile() {
    let _: Result<Option<Registry>, _> = fetch_null().await;
    let _: Result<Option<f64>, _> = fetch_optional().await;
    let _: Result<Option<String>, _> = fetch_both().await;
    let _: Result<Option<JsString>, _> = fetch_generic_typed::<JsString>().await;
}
