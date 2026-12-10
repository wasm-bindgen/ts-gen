//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

// `union_alias_reads.rs` against the per-monomorphization bindings: a union
// alias is the same enum, which reads return and arguments borrow.
use js_sys::JsString;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::union_alias_reads_mono::*;

fn like(item: impl Into<DayLike>) -> DayLike {
    item.into()
}

#[wasm_bindgen_test]
fn nested_aliases_read_as_one_union() {
    assert!(matches!(
        options("zoned").relative_to(),
        Some(RelativeToKind::Zoned(z)) if z.zone() == "UTC"
    ));
    assert!(matches!(
        options("day").relative_to(),
        Some(RelativeToKind::Day(d)) if d.day() == 3.0
    ));
    assert!(matches!(
        options("string").relative_to(),
        Some(RelativeToKind::String(s)) if s == "2020-01-01"
    ));
    assert!(matches!(
        options("dayFields").relative_to(),
        Some(RelativeToKind::Object(_))
    ));
    assert!(options("missing").relative_to().is_none());
    assert!(matches!(
        relative_to("zonedFields"),
        RelativeToKind::Object(_)
    ));
}

#[wasm_bindgen_test]
fn alias_reads_its_own_enum() {
    match options("zonedFields").zoned() {
        Some(ZonedLike::ZonedFields(fields)) => assert_eq!(fields.zone(), "Europe/London"),
        _ => panic!("expected the dictionary arm"),
    }
    assert!(matches!(options("zoned").zone(), Zone::Zoned(_)));
    assert!(matches!(options("string").zone(), Zone::String(s) if s == "2020-01-01"));
}

#[wasm_bindgen_test]
fn read_passes_straight_back() {
    let target = options("string");
    target.set_zone(&options("zoned").zone());
    assert!(matches!(target.zone(), Zone::Zoned(z) if z.zone() == "UTC"));
    target.set_zoned(&options("zonedFields").zoned().unwrap());
    assert!(matches!(target.zoned(), Some(ZonedLike::ZonedFields(_))));

    let span = Span::new(&like(Day::new(10.0).unwrap()));
    assert_eq!(describe(&span.start()), "day:10");
    span.set_relative_to(&like("1"));
    assert!(matches!(span.relative_to(), Some(DayLike::String(s)) if s == "1"));
}

#[wasm_bindgen_test]
fn dictionaries_alone_share_the_object_arm() {
    assert_eq!(
        describe_fields(&(&ZonedFields::new("UTC")).into()),
        "zone:UTC"
    );
    assert_eq!(describe_fields(&DayFields::new(4.0).into()), "day:4");
    assert_eq!(
        describe_fields(&Fields::Object(DayFields::new(5.0).into())),
        "day:5"
    );
}

// Each arm converts to the enum: a class instance (owned or borrowed), a
// string (`&str`, `String`, `&String`, `JsString`) and a dictionary.
#[wasm_bindgen_test]
fn compare_takes_every_arm() {
    let day = Day::new(10.0).unwrap();
    let zoned = Zoned::new("UTC").unwrap();
    let fields = DayFields::new(5.0);
    assert_eq!(Day::compare(&like(&day), &like("10")), 0.0);
    assert_eq!(Day::compare(&like(&day), &like(&zoned)), 1.0);
    assert_eq!(Day::compare(&like(zoned), &like(fields.clone())), -1.0);
    assert_eq!(Day::compare(&like(String::from("5")), &like(&fields)), 0.0);
    assert_eq!(Day::compare(&like(&String::from("5")), &like(&fields)), 0.0);
    assert_eq!(Day::compare(&like(JsString::from("9")), &like(&day)), -1.0);
    assert_eq!(Day::try_compare(&like(&fields), &like(&day)).unwrap(), -1.0);
    assert_eq!(Day::compare(&DayLike::from("10"), &like(&day)), 0.0);
}

#[wasm_bindgen_test]
fn from_and_equals_take_every_arm() {
    let day = Day::new(10.0).unwrap();
    let fields = DayFields::new(10.0);
    let from_day = Day::from(&like(&day));
    let from_str = Day::from(&like("10"));
    let from_fields = Day::from(&like(&fields));
    for d in [&from_day, &from_str, &from_fields] {
        assert_eq!(d.day(), 10.0);
    }
    assert!(day.equals(&like(&from_day)));
    assert!(day.equals(&like("10")));
    assert!(day.equals(&like(&fields)));
    assert!(!day.equals(&like(Zoned::new("UTC").unwrap())));
    assert!(day.try_equals(&like(String::from("10"))).unwrap());

    let options = FromOptions::builder()
        .overflow(OverflowKind::Reject)
        .build();
    let _ = Day::from_with_options(&like("1"), &options);
    assert_eq!(day.until(&like(&fields)), 0.0);
    assert_eq!(day.until_with_options(&like("15"), &options), -5.0);
}

#[wasm_bindgen_test]
fn primitive_arms_convert_from_their_rust_values() {
    let day = Day::new(10.0).unwrap();
    assert_eq!(day.shift(&2.0.into()).day(), 12.0);
    assert_eq!(day.shift(&"3".into()).day(), 13.0);
    assert_eq!(day.shift(&true.into()).day(), 11.0);
    assert_eq!(day.shift(&Offset::F64(4.0)).day(), 14.0);
}

#[wasm_bindgen_test]
fn compose_with_literals_nulls_options_and_async() {
    let day = Day::new(10.0).unwrap();
    assert_eq!(day.step(DirectionKind::Next, &like("1")), "next:string");
    assert_eq!(
        day.step(DirectionKind::Previous, &like(&day)),
        "previous:day"
    );
    assert_eq!(day.pick(), "none");
    assert_eq!(day.pick_with_other(&like(&day)), "day");
    // `undefined` that can't be omitted takes the enum in its `Option`.
    assert_eq!(day.between(None, &like("1")), "undefined..string");
    assert_eq!(
        day.between(Some(&DayLike::from(&day)), &like(DayFields::new(1.0))),
        "day..fields"
    );
}

#[wasm_bindgen_test]
async fn async_binding_borrows_the_enum() {
    let day = Day::new(10.0).unwrap();
    assert_eq!(day.later(&like("1")).await.unwrap(), "later:string");
    assert_eq!(day.later(&like(&day)).await.unwrap(), "later:day");
}

#[wasm_bindgen_test]
fn free_functions_and_dictionary_fields_take_the_alias() {
    let day = Day::new(10.0).unwrap();
    assert_eq!(describe(&like(&day)), "day:10");
    assert_eq!(describe(&like("2")), "string:2");
    assert_eq!(describe(&like(DayFields::new(3.0))), "fields:3");
    assert_eq!(describe(&like(Zoned::new("UTC").unwrap())), "zoned:0");

    let span = Span::new(&like("1"));
    assert_eq!(describe_span(&span), "string->none");
    let span = Span::builder(&like(&day))
        .relative_to(&like(DayFields::new(1.0)))
        .build();
    assert_eq!(describe_span(&span), "day->fields");
    span.set_relative_to(&like("1"));
    assert_eq!(describe_span(&span), "day->string");

    assert_eq!(either_with_str("x"), "string");
}
