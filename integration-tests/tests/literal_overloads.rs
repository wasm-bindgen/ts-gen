#![cfg(target_arch = "wasm32")]

use js_sys::{ArrayBuffer, JsNullable, JsString, Map, Object, Promise};
use wasm_bindgen::JsValue;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::literal_overloads::{
    lone, lone_free_only, pick_free, pick_free_with_null, store, AOrB, BOrC, Boxed, BoxedKind,
    Clash, ClashFKind, ClashModeKind, GetOptions, Headers, KvNamespace, KvNamespaceKind, KvStore,
    KvStoreKind, LoneClass, Opener, OpenerKind, PickFreeKind, Picker, PickerKind, Repeats,
    StoreReader, SubtleCrypto, SubtleCryptoFormat,
};

// Compile-only coverage that a literal union
// takes the IR's enum, that each literal arm of separate overloads is a
// wrapper with the arm's own return type and without the literal
// parameter, that a lone literal is one too, that statics follow, that
// each is a `Result`, and that a generic arm carries its extern's ABI bounds.
#[allow(dead_code)]
async fn arms_compile(
    kv: &KvNamespace,
    headers: &Headers,
    crypto: &SubtleCrypto,
) -> Result<(), JsValue> {
    let _: Option<String> = kv.get("k").await?;
    let _: Option<String> = kv.get_text("k").await?;
    let _: JsValue = kv.get_json("k").await?;
    let _: Option<ArrayBuffer> = kv.get_array_buffer("k").await?;
    let _: Promise<JsNullable<JsString>> = kv.get_text_promise("k");
    let _: Map<JsString, JsValue> = kv.get_json_with_slice(&["a".to_string()]).await?;
    let _: bool = kv.mode(KvNamespaceKind::Fast)?;
    let _: Result<bool, JsValue> = kv.mode(KvNamespaceKind::Safe);
    let _: Vec<String> = headers.get_all_set_cookie()?;
    let _: Object = crypto.export_key_jwk("k").await?;
    let _: ArrayBuffer = crypto.export_key(SubtleCryptoFormat::Spki, "k").await?;
    let _: String = SubtleCrypto::describe_raw()?;
    Ok(())
}

#[allow(dead_code)]
async fn generic_arms_compile(store: &KvStore<JsString>, key: &JsString) -> Result<(), JsValue> {
    let _: Option<String> = store.get_text(key).await?;
    let _: Option<Object> = store.get_json_typed::<Object>(key).await?;
    Ok(())
}

// An enum beside a `null` arm: its wrappers drop the `null` parameter and
// pass `null` themselves, under `_with_null` names.
#[allow(dead_code)]
fn null_arms_compile(picker: &Picker, buf: &ArrayBuffer, obj: &Object) -> Result<(), JsValue> {
    picker.pick(PickerKind::A, buf)?;
    picker.pick_with_null(PickerKind::B)?;
    let _: Result<(), JsValue> = picker.pick_with_null(PickerKind::A);
    let _: Picker = Picker::make(PickerKind::A, "x")?;
    let _: Picker = Picker::make_with_null(PickerKind::B)?;
    let _: Result<Picker, JsValue> = Picker::make_with_null(PickerKind::A);
    picker.put(PickerKind::A, obj)?;
    picker.put_with_null(PickerKind::B)?;
    Ok(())
}

// Literal unions repeated across overloads are an enum each.
#[allow(dead_code)]
fn repeated_literal_compiles(repeats: &Repeats) {
    let _: String = repeats.tag(AOrB::A).unwrap();
    let _: String = repeats.tag(AOrB::B).unwrap();
    let _: String = repeats.tag_with_b_or_c(BOrC::C).unwrap();
}

// A generic class's statics taking an enum.
#[allow(dead_code)]
fn generic_class_arms_compile(obj: &Object) -> Result<(), JsValue> {
    let _: String = Boxed::label(BoxedKind::A)?;
    let _: Boxed<Object> = Boxed::of(BoxedKind::B, obj)?;
    let _: Boxed<Object> = Boxed::of(BoxedKind::A, obj)?;
    let _: Boxed = Boxed::new(BoxedKind::A)?;
    Ok(())
}

// A `null` arm's `Result` and async forms, on a generic receiver and on a
// static returning its class; and a plain `null` arm beside an enum,
// whose private bindings don't collide.
#[allow(dead_code)]
async fn null_arm_forms_compile(
    picker: &Picker,
    store: &KvStore<JsString>,
    key: &JsString,
    clash: &Clash,
    buf: &ArrayBuffer,
    obj: &Object,
) -> Result<(), JsValue> {
    let _: String = picker.name_with_null(PickerKind::A)?;
    let _: Result<String, JsValue> = picker.name_with_null(PickerKind::B);
    let _: Option<String> = picker.load_with_null(PickerKind::B).await?;
    store.put(key, KvStoreKind::A, "v")?;
    store.put_with_null(key, KvStoreKind::B)?;
    let _: Boxed<Object> = Boxed::from(BoxedKind::A, obj)?;
    let _: Boxed<Object> = Boxed::from_with_null_typed(BoxedKind::B)?;
    clash.mode_with_null()?;
    clash.mode(ClashModeKind::X)?;
    clash.f(buf)?;
    clash.f_with_x_null()?;
    clash.f_with_kind_and_x(ClashFKind::A, buf)?;
    clash.f_with_kind_and_x_null(ClashFKind::B)?;
    Ok(())
}

#[allow(dead_code)]
fn free_and_constructor_null_arms_compile(buf: &ArrayBuffer, obj: &Object) -> Result<(), JsValue> {
    pick_free(PickFreeKind::A, obj)?;
    pick_free_with_null(PickFreeKind::B)?;
    let _: Opener = Opener::new(OpenerKind::A, buf)?;
    let _: Opener = Opener::new_with_null(OpenerKind::B)?;
    Ok(())
}

// A literal a parameter's type argument fixes is set by the binding, on a
// copy of the caller's options; one a field's own type fixes, by the
// dictionary's factory.
#[wasm_bindgen_test]
async fn literal_fields_are_filled_by_the_binding() {
    let store = store().unwrap();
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
    assert_eq!(store.tail(&options).unwrap(), "ttl=60,type=lines");
    // The caller's own value doesn't reach the call, and stays on its options.
    options.set_type(&JsValue::from_str("json"));
    let text = store.read_text_with_options("k", &options).await.unwrap();
    assert_eq!(text.unwrap(), "k:ttl=60,type=text");
    assert_eq!(options.type_(), Some(JsValue::from_str("json")));
    assert_eq!(store.open(&StoreReader::new()).unwrap(), "mode=byob");
    // A dictionary of constants alone is the call's to make.
    assert_eq!(store.get_reader().unwrap(), "default");
    assert_eq!(store.get_reader_byob().unwrap(), "mode=byob".len() as f64);
    assert_eq!(store.lock().unwrap(), "mode=exclusive");
}

// A lone literal is the enum of it, whose arm is a constant: its binding
// takes the other parameters and passes it, named for it as any literal
// arm's binding is.
#[wasm_bindgen_test]
async fn a_lone_literal_is_passed_by_its_binding() {
    let lone = lone().unwrap();
    assert_eq!(lone.open_r("p").unwrap(), "r,p");
    assert_eq!(lone.seek_start().unwrap(), "start");
    assert_eq!(lone.seek_start_with_offset(2.0).unwrap(), "start,2");
    assert_eq!(lone.both_x_y().unwrap(), "x,y");
    assert_eq!(lone.load_blob().await.unwrap().unwrap(), "blob");
    let loaded = wasm_bindgen_futures::JsFuture::from(lone.load_blob_promise()).await;
    assert_eq!(JsValue::from(loaded.unwrap()), "blob");
    assert_eq!(
        lone.spread_all(&["a".into(), "b".into()]).unwrap(),
        "all,a,b"
    );
    assert_eq!(lone.close().unwrap(), "");
    assert_eq!(lone.close_now().unwrap(), "now");
    assert_eq!(lone.get_a().unwrap(), 1.0);
    assert_eq!(lone.get("z").unwrap(), "get:z");
    assert_eq!(lone.find_b().unwrap(), 2.0);
    assert_eq!(lone.find("z").unwrap(), "find:z");
    assert_eq!(lone.reset_hard().unwrap(), "hard");
    assert_eq!(lone.reset_with_null().unwrap(), "null");
    assert_eq!(lone.act_pdf("o").unwrap(), "pdf,o");
    assert_eq!(lone.act_png(2.0).unwrap(), "png,2");
    assert_eq!(lone.put_raw("d").unwrap(), "raw,d");
    assert_eq!(lone.put_raw_with_f64(1.0).unwrap(), "raw,1");
    assert_eq!(lone.put(1.0, "d", true).unwrap(), "1,d,true");
    assert_eq!(lone.write_eof().unwrap(), "eof");
    assert_eq!(lone.write(&ArrayBuffer::new(3)).unwrap(), "bytes:3");
    assert_eq!(lone.read_all().unwrap(), b"all");
    let _handle = lone.read_all_js_buffer().unwrap();
    assert_eq!(LoneClass::new_only().unwrap().kind(), "only");
    assert_eq!(
        LoneClass::<Object>::new_only_typed().unwrap().kind(),
        "only"
    );
    assert_eq!(LoneClass::make_only().unwrap().kind(), "made:only");
    assert_eq!(lone_free_only(3.0).unwrap(), "only,3");
}
