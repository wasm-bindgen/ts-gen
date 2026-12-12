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
    body.put("x");
    body.put_with_null();
    let _: Body = Body::from(registry_value);
    let _: Body = Body::from_with_null();

    optional();
    optional_with_x("x");
    nullable("x");
    nullable_with_null();
    let _: Option<String> = both();
    let _: Option<String> = both_with_x("x");
    optional_both();
    optional_both_with_x("x");
    let _: Option<String> = aliased_null("x");
    let _: Option<String> = opt_aliased_null();
    let _: Option<f64> = count_with_x(1.0);
    count_null(1.0);
    let _: Option<bool> = flag(true);
    let _: Option<Registry> = registry_with_r(registry_value);
    registry_null_with_null();
    scalar();
    scalar_with_str("x");
    scalar_with_f64(1.0);
    scalar_null_with_f64(1.0);
    scalar_optional_with_str("x");
    let _: Option<Mode> = mode_both_with_m(Mode::Slow);
    let _: Option<JsString> = generic(&JsString::from("x"));
    let _: Option<JsString> = generic_with_null_typed();
    let _: Option<JsString> = generic_both_with_x(&JsString::from("x"));
    let _: Option<Vec<f64>> = numbers_both_with_xs(&[1.0]);
    numbers_optional_with_xs(&[1.0]);
    bytes_with_slice(&[1]);
    bytes_with_null();
    bytes_both_with_slice(&[1]);
    bytes_both_with_uint8_array(&Uint8Array::new_with_length(1));
    jsdoc_with_null();
    pair("x");
    pair_with_f64(1.0);
    leading(Some("a"), 1.0);
    leading(None, 1.0);
    leading_null(None, 1.0);
    trailing(1.0);
    trailing_with_b(1.0, "b");
    chain();
    chain_with_a("a");
    chain_with_a_and_b(Some("a"), 1.0);
    chain_with_a_and_b(None, 1.0);
    chain_optional_with_a_and_b(Some("a"), 1.0);
    chain_three();
    chain_three_with_a_and_b_and_c(Some("a"), None, false);
    chain_union();
    chain_union_with_str("a");
    chain_union_with_slice(&["a".to_string()]);
    chain_union_with_str_and_b(None, 1.0);
    chain_union_with_slice_and_b(&["a".to_string()], 1.0);
    chain_alias_with_str("a");
    chain_alias_with_registry(registry_value);
    chain_alias_with_str_and_b(Some("a"), 1.0);
    chain_alias_with_registry_and_b(registry_value, 1.0);
    chain_alias_with_str_and_b(None, 1.0);
    let _: Object<JsOption<Number>> = record(&Object::new().unchecked_into());

    let _: Upload = Upload::builder_file("path").build();
    let _: Upload = Upload::builder_skip().path("p").build();
    let _: Cover = Cover::new_image("src");
    let _: Cover = Cover::new_blank();
    let _: Option<JsNullable<JsString>> = holder_value.value();
    let _: Holder<JsOption<Number>> = holder(holder_value);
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
