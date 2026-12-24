//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

use js_sys::{BigInt, JsString, Symbol};

use ts_gen_integration_tests::primitive_unions_mono::{
    has_key, has_key_explicit_with_symbol, has_key_with_f64, lookup, lookup_with_f64, send,
    send_with_f64, send_with_str, set_any, set_any_with_bool, set_any_with_f64, set_any_with_str,
    set_any_with_symbol, set_flag, set_flag_with_big_int, set_keyed, set_keyed_with_symbol,
    set_level, set_maybe, set_maybe_with_f64, set_maybe_with_str, set_nullable,
    set_nullable_with_f64, set_nullable_with_null, set_value, set_value_with_f64, SetLevelLevel,
    Settings, SettingsLevel, Store, Target,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that each primitive union expands per member, with strings taking
// any `JsStringLike`.
#[allow(dead_code)]
fn primitive_union_signatures_compile(js_string: &JsString, symbol: &Symbol, big: &BigInt) {
    set_value("borrowed").unwrap();
    set_value(String::from("owned")).unwrap();
    set_value(js_string).unwrap();
    set_value_with_f64(1.5).unwrap();

    set_flag(true).unwrap();
    set_flag_with_big_int(big).unwrap();

    set_any(big).unwrap();
    set_any_with_bool(false).unwrap();
    set_any_with_f64(2.0).unwrap();
    set_any_with_str("s").unwrap();
    set_any_with_symbol(symbol).unwrap();

    set_keyed("key").unwrap();
    set_keyed_with_symbol(symbol).unwrap();

    // `1 | 2 | "auto"`: literals alone are the one enum of them.
    set_level(SetLevelLevel::_1).unwrap();
    set_level(SetLevelLevel::Auto).unwrap();
    // `string | number | null`: `null` is its own arm.
    set_nullable("s").unwrap();
    set_nullable(js_string).unwrap();
    set_nullable_with_f64(3.0).unwrap();
    set_nullable_with_null().unwrap();
    // `value?: string | number`: omission is the shorter overload.
    set_maybe().unwrap();
    set_maybe_with_str("value").unwrap();
    set_maybe_with_f64(1.0).unwrap();
    lookup("id").unwrap();
    lookup_with_f64(7.0).unwrap();

    let _: bool = has_key("key").unwrap();
    let _: bool = has_key_with_f64(0.0).unwrap();
    let _: bool = has_key_explicit_with_symbol(symbol).unwrap();

    let target = Target::new("name");
    send(&target).unwrap();
    send_with_str("to").unwrap();
    send_with_f64(42.0).unwrap();

    let store = Store::new("key").unwrap();
    let _: String = store.get_with_f64(3.0).unwrap();
    let _: Store = Store::of(true).unwrap();

    let _: Settings = Settings::new_low_with_str_and_target("id", &target);
    let _: Settings = Settings::new_with_f64_and_f64_and_bool(2.0, 1.0, false);
    let _: Settings = Settings::builder_high_with_str_and_str("id", js_string)
        .label_with_bool(true)
        .build();
    let settings = Settings::new_with_f64_and_str_and_target(2.0, "id", &target);
    settings.set_level_low();
    let _: SettingsLevel = settings.level();
    settings.set_level_with_f64(3.0);
    settings.set_id_with_f64(4.0);
}
