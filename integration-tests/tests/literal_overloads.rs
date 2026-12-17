#![cfg(target_arch = "wasm32")]

use js_sys::{ArrayBuffer, JsNullable, JsString, Map, Object, Promise};
use wasm_bindgen::JsValue;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::literal_overloads::{
    boxed, clash, kv_namespace, kv_store, lone, lone_free_only, opener, pick_free,
    pick_free_with_null, picker, store, subtle_crypto, try_lone_free_only, AOrB, BOrC, Boxed,
    Clash, GetOptions, Headers, KVNamespace, KVStore, LoneClass, Opener, Picker, Repeats,
    StoreReader, SubtleCrypto,
};

// Compile-only coverage that a literal union
// takes the IR's enum, that each literal arm of separate overloads is a
// wrapper with the arm's own return type and without the literal
// parameter, that a lone literal is one too, that static and `try_` forms
// follow, and that a generic arm carries its extern's ABI bounds.
#[allow(dead_code)]
async fn arms_compile(
    kv: &KVNamespace,
    headers: &Headers,
    crypto: &SubtleCrypto,
) -> Result<(), JsValue> {
    let _: Option<String> = kv.get("k").await?;
    let _: Option<String> = kv.get_text("k").await?;
    let _: JsValue = kv.get_json("k").await?;
    let _: Option<ArrayBuffer> = kv.get_array_buffer("k").await?;
    let _: Promise<JsNullable<JsString>> = kv.get_text_promise("k");
    let _: Map<JsString, JsValue> = kv.get_json_with_slice(&["a".to_string()]).await?;
    let _: bool = kv.mode(kv_namespace::Kind::Fast);
    let _: Result<bool, JsValue> = kv.try_mode(kv_namespace::Kind::Safe);
    let _: Vec<String> = headers.get_all_set_cookie();
    let _: Object = crypto.export_key_jwk("k").await?;
    let _: ArrayBuffer = crypto.export_key(subtle_crypto::Format::Spki, "k").await?;
    let _: String = SubtleCrypto::describe_raw();
    Ok(())
}

#[allow(dead_code)]
async fn generic_arms_compile(store: &KVStore<JsString>, key: &JsString) -> Result<(), JsValue> {
    let _: Option<String> = store.get_text(key).await?;
    let _: Option<Object> = store.get_json_typed::<Object>(key).await?;
    Ok(())
}

// An enum beside a `null` arm: its wrappers drop the `null` parameter and
// pass `null` themselves, under `_with_null` names.
#[allow(dead_code)]
fn null_arms_compile(picker: &Picker, buf: &ArrayBuffer, obj: &Object) -> Result<(), JsValue> {
    picker.pick(picker::Kind::A, buf);
    picker.pick_with_null(picker::Kind::B);
    picker.try_pick_with_null(picker::Kind::A)?;
    let _: Picker = Picker::make(picker::Kind::A, "x");
    let _: Picker = Picker::make_with_null(picker::Kind::B);
    let _: Result<Picker, JsValue> = Picker::try_make_with_null(picker::Kind::A);
    picker.put(picker::Kind::A, obj);
    picker.put_with_null(picker::Kind::B);
    Ok(())
}

// Literal unions repeated across overloads are an enum each.
#[allow(dead_code)]
fn repeated_literal_compiles(repeats: &Repeats) {
    let _: String = repeats.tag(AOrB::A);
    let _: String = repeats.tag(AOrB::B);
    let _: String = repeats.tag_with_b_or_c(BOrC::C);
}

// A generic class's statics taking an enum.
#[allow(dead_code)]
fn generic_class_arms_compile(obj: &Object) -> Result<(), JsValue> {
    let _: String = Boxed::label(boxed::Kind::A);
    let _: Boxed<Object> = Boxed::of(boxed::Kind::B, obj);
    let _: Boxed<Object> = Boxed::of(boxed::Kind::A, obj);
    let _: Boxed = Boxed::new(boxed::Kind::A)?;
    Ok(())
}

// A `null` arm's promise and `try_` forms, on a generic receiver and on a
// static returning its class; and a plain `null` arm beside an enum,
// whose private bindings don't collide.
#[allow(dead_code)]
async fn null_arm_forms_compile(
    picker: &Picker,
    store: &KVStore<JsString>,
    key: &JsString,
    clash: &Clash,
    buf: &ArrayBuffer,
    obj: &Object,
) -> Result<(), JsValue> {
    let _: String = picker.name_with_null(picker::Kind::A);
    let _: Result<String, JsValue> = picker.try_name_with_null(picker::Kind::B);
    let _: Option<String> = picker.load_with_null(picker::Kind::B).await?;
    store.put(key, kv_store::Kind::A, "v");
    store.put_with_null(key, kv_store::Kind::B);
    let _: Boxed<Object> = Boxed::from(boxed::Kind::A, obj);
    let _: Boxed<Object> = Boxed::from_with_null_typed(boxed::Kind::B);
    clash.mode_with_null();
    clash.mode(clash::ModeKind::X);
    clash.f(buf);
    clash.f_with_x_null();
    clash.f_with_kind_and_x(clash::FKind::A, buf);
    clash.f_with_kind_and_x_null(clash::FKind::B);
    Ok(())
}

#[allow(dead_code)]
fn free_and_constructor_null_arms_compile(buf: &ArrayBuffer, obj: &Object) -> Result<(), JsValue> {
    pick_free(pick_free::Kind::A, obj);
    pick_free_with_null(pick_free::Kind::B);
    let _: Opener = Opener::new(opener::Kind::A, buf)?;
    let _: Opener = Opener::new_with_null(opener::Kind::B)?;
    Ok(())
}

// A literal a parameter's type argument fixes is set by the binding, on a
// copy of the caller's options; one a field's own type fixes, by the
// dictionary's factory.
#[wasm_bindgen_test]
async fn literal_fields_are_filled_by_the_binding() {
    let store = store();
    let options = GetOptions::new();
    options.set_ttl(60.0);
    assert_eq!(store.read("k").await.unwrap().unwrap(), "k");
    let text = store.read_text_with_options("k", &options).await.unwrap();
    assert_eq!(text.unwrap(), "k:ttl=60,type=text");
    let json = store.read_json_with_options("k", &options).await.unwrap();
    assert_eq!(json.as_string().unwrap(), "k:ttl=60,type=json");
    let bytes = store
        .read_array_buffer_with_options("k", &options)
        .await
        .unwrap();
    let bytes = bytes.unwrap().byte_length() as usize;
    assert_eq!(bytes, "k:ttl=60,type=arrayBuffer".len());
    assert_eq!(store.tail(&options), "ttl=60,type=lines");
    // The caller's own value doesn't reach the call, and stays on its options.
    options.set_type(&JsValue::from_str("json"));
    let text = store.read_text_with_options("k", &options).await.unwrap();
    assert_eq!(text.unwrap(), "k:ttl=60,type=text");
    assert_eq!(options.type_(), Some(JsValue::from_str("json")));
    assert_eq!(store.open(&StoreReader::new()), "mode=byob");
    // A dictionary of constants alone is the call's to make.
    assert_eq!(store.get_reader(), "default");
    assert_eq!(store.get_reader_byob(), "mode=byob".len() as f64);
    assert_eq!(store.lock(), "mode=exclusive");
}

// A lone literal is the enum of it, whose arm is a constant: its binding
// takes the other parameters and passes it, named for it as any literal
// arm's binding is.
#[wasm_bindgen_test]
async fn a_lone_literal_is_passed_by_its_binding() {
    let lone = lone();
    assert_eq!(lone.open_r("p"), "r,p");
    assert_eq!(lone.try_open_r("p").unwrap(), "r,p");
    assert_eq!(lone.seek_start(), "start");
    assert_eq!(lone.seek_start_with_offset(2.0), "start,2");
    assert_eq!(lone.both_x_y(), "x,y");
    assert_eq!(lone.load_blob().await.unwrap().unwrap(), "blob");
    let loaded = wasm_bindgen_futures::JsFuture::from(lone.load_blob_promise()).await;
    assert_eq!(JsValue::from(loaded.unwrap()), "blob");
    assert_eq!(lone.spread_all(&["a".into(), "b".into()]), "all,a,b");
    assert_eq!(lone.close(), "");
    assert_eq!(lone.close_now(), "now");
    assert_eq!(lone.get_a(), 1.0);
    assert_eq!(lone.get("z"), "get:z");
    assert_eq!(lone.find_b(), 2.0);
    assert_eq!(lone.find("z"), "find:z");
    assert_eq!(lone.reset_hard(), "hard");
    assert_eq!(lone.reset_with_null(), "null");
    assert_eq!(lone.act_pdf("o"), "pdf,o");
    assert_eq!(lone.act_png(2.0), "png,2");
    assert_eq!(lone.put_raw("d"), "raw,d");
    assert_eq!(lone.put_raw_with_f64(1.0), "raw,1");
    assert_eq!(lone.put(1.0, "d", true), "1,d,true");
    assert_eq!(lone.write_eof(), "eof");
    assert_eq!(lone.write(&ArrayBuffer::new(3)), "bytes:3");
    assert_eq!(lone.read_all(), b"all");
    assert_eq!(lone.try_read_all().unwrap(), b"all");
    let _handle = lone.read_all_js_buffer();
    assert_eq!(LoneClass::new_only().unwrap().kind(), "only");
    assert_eq!(
        LoneClass::<Object>::new_only_typed().unwrap().kind(),
        "only"
    );
    assert_eq!(LoneClass::make_only().kind(), "made:only");
    assert_eq!(lone_free_only(3.0), "only,3");
    assert_eq!(try_lone_free_only(3.0).unwrap(), "only,3");
}
