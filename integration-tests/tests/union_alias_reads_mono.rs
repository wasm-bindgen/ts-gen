//! @ts-gen --experimental-generic-mono

#![cfg(target_arch = "wasm32")]

// `union_alias_reads.rs` against the per-monomorphization bindings: a union
// alias is the same enum, which reads return and a list holds, and an
// argument of it binds each arm.
use js_sys::JsString;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::union_alias_reads_mono::*;

#[wasm_bindgen_test]
fn nested_aliases_read_as_one_union() {
    assert!(matches!(
        options("zoned").unwrap().relative_to(),
        Some(RelativeOptionsRelativeTo::Zoned(z)) if z.zone() == "UTC"
    ));
    assert!(matches!(
        options("day").unwrap().relative_to(),
        Some(RelativeOptionsRelativeTo::Day(d)) if d.day() == 3.0
    ));
    assert!(matches!(
        options("string").unwrap().relative_to(),
        Some(RelativeOptionsRelativeTo::String(s)) if s == "2020-01-01"
    ));
    assert!(matches!(
        options("dayFields").unwrap().relative_to(),
        Some(RelativeOptionsRelativeTo::Object(_))
    ));
    assert!(options("missing").unwrap().relative_to().is_none());
    assert!(matches!(
        relative_to("zonedFields").unwrap(),
        RelativeToResult::Object(_)
    ));
}

#[wasm_bindgen_test]
fn alias_reads_its_own_enum() {
    match options("zonedFields").unwrap().zoned() {
        Some(ZonedLike::ZonedFields(fields)) => assert_eq!(fields.zone(), "Europe/London"),
        _ => panic!("expected the dictionary arm"),
    }
    assert!(matches!(options("zoned").unwrap().zone(), Zone::Zoned(_)));
    assert!(matches!(options("string").unwrap().zone(), Zone::String(s) if s == "2020-01-01"));
}

#[wasm_bindgen_test]
fn read_writes_back_by_its_arm() {
    let target = options("string").unwrap();
    match options("zoned").unwrap().zone() {
        Zone::Zoned(zoned) => target.set_zone_with_zoned(&zoned),
        Zone::String(s) => target.set_zone_with_str(&s),
    }
    assert!(matches!(target.zone(), Zone::Zoned(z) if z.zone() == "UTC"));
    match options("zonedFields").unwrap().zoned().unwrap() {
        ZonedLike::Zoned(zoned) => target.set_zoned_with_zoned(&zoned),
        ZonedLike::String(s) => target.set_zoned_with_str(&s),
        ZonedLike::ZonedFields(fields) => target.set_zoned_with_zoned_fields(&fields),
    }
    assert!(matches!(target.zoned(), Some(ZonedLike::ZonedFields(_))));

    let span = Span::new_with_day(&Day::new(10.0).unwrap());
    assert!(matches!(span.start(), DayLike::Day(d) if d.day() == 10.0));
    span.set_relative_to_with_str("1");
    assert!(matches!(span.relative_to(), Some(DayLike::String(s)) if s == "1"));
}

#[wasm_bindgen_test]
fn dictionaries_alone_share_the_object_arm() {
    assert_eq!(
        describe_fields(&ZonedFields::new("UTC")).unwrap(),
        "zone:UTC"
    );
    assert_eq!(
        describe_fields_with_day_fields(&DayFields::new(4.0)).unwrap(),
        "day:4"
    );
}

// Each arm is a binding of its own, a string one taking any string (`&str`,
// `String`, `&String`, `JsString`).
#[wasm_bindgen_test]
fn compare_binds_every_pair_of_arms() {
    let day = Day::new(10.0).unwrap();
    let zoned = Zoned::new("UTC").unwrap();
    let fields = DayFields::new(5.0);
    assert_eq!(Day::compare_with_day_and_day(&day, &day).unwrap(), 0.0);
    assert_eq!(Day::compare_with_day_and_str(&day, "10").unwrap(), 0.0);
    assert_eq!(Day::compare_with_day_and_zoned(&day, &zoned).unwrap(), 1.0);
    assert_eq!(
        Day::compare_with_zoned_and_two(&zoned, &fields).unwrap(),
        -1.0
    );
    assert_eq!(
        Day::compare_with_str_and_two(String::from("5"), &fields).unwrap(),
        0.0
    );
    assert_eq!(
        Day::compare_with_str_and_two(&String::from("5"), &fields).unwrap(),
        0.0
    );
    assert_eq!(
        Day::compare_with_str_and_day(JsString::from("9"), &day).unwrap(),
        -1.0
    );
    assert_eq!(Day::compare_with_one_and_day(&fields, &day).unwrap(), -1.0);
}

#[wasm_bindgen_test]
fn from_and_equals_bind_every_arm() {
    let day = Day::new(10.0).unwrap();
    let fields = DayFields::new(10.0);
    let from_day = Day::from_with_day(&day).unwrap();
    let from_str = Day::from_with_str("10").unwrap();
    let from_fields = Day::from_with_item(&fields).unwrap();
    for d in [&from_day, &from_str, &from_fields] {
        assert_eq!(d.day(), 10.0);
    }
    assert!(day.equals_with_day(&from_day).unwrap());
    assert!(day.equals_with_str("10").unwrap());
    assert!(day.equals_with_other(&fields).unwrap());
    assert!(!day.equals_with_zoned(&Zoned::new("UTC").unwrap()).unwrap());
    assert!(day.equals_with_str(String::from("10")).unwrap());

    let options = FromOptions::builder()
        .overflow(FromOptionsOverflow::Reject)
        .build();
    assert_eq!(
        Day::from_with_str_and_options("1", &options).unwrap().day(),
        1.0
    );
    assert_eq!(day.until_with_other(&fields).unwrap(), 0.0);
    assert_eq!(
        day.until_with_str_and_options("15", &options).unwrap(),
        -5.0
    );
}

#[wasm_bindgen_test]
fn primitive_arms_take_their_rust_values() {
    let day = Day::new(10.0).unwrap();
    assert_eq!(day.shift(2.0).unwrap().day(), 12.0);
    assert_eq!(day.shift_with_str("3").unwrap().day(), 13.0);
    assert_eq!(day.shift_with_bool(true).unwrap().day(), 11.0);
}

#[wasm_bindgen_test]
fn arms_compose_with_literals_nulls_and_options() {
    let day = Day::new(10.0).unwrap();
    assert_eq!(
        day.step_with_str(DayDirection::Next, "1").unwrap(),
        "next:string"
    );
    assert_eq!(
        day.step_with_day(DayDirection::Previous, &day).unwrap(),
        "previous:day"
    );
    assert_eq!(day.pick().unwrap(), "none");
    assert_eq!(day.pick_with_day(&day).unwrap(), "day");
    // `undefined` that can't be omitted is the first arm's `Option`.
    assert_eq!(
        day.between_with_day_and_str(None, "1").unwrap(),
        "undefined..string"
    );
    assert_eq!(
        day.between_with_day_and_end(Some(&day), &DayFields::new(1.0))
            .unwrap(),
        "day..fields"
    );
}

#[wasm_bindgen_test]
async fn async_binding_has_each_arm() {
    let day = Day::new(10.0).unwrap();
    assert_eq!(day.later_with_str("1").await.unwrap(), "later:string");
    assert_eq!(day.later_with_day(&day).await.unwrap(), "later:day");
}

#[wasm_bindgen_test]
fn free_functions_and_dictionary_fields_bind_each_arm() {
    let day = Day::new(10.0).unwrap();
    assert_eq!(describe_with_day(&day).unwrap(), "day:10");
    assert_eq!(describe_with_str("2").unwrap(), "string:2");
    assert_eq!(
        describe_with_item(&DayFields::new(3.0)).unwrap(),
        "fields:3"
    );
    assert_eq!(
        describe_with_zoned(&Zoned::new("UTC").unwrap()).unwrap(),
        "zoned:0"
    );

    let span = Span::new_with_str("1");
    assert_eq!(describe_span(&span).unwrap(), "string->none");
    let span = Span::builder_with_day(&day)
        .relative_to_with_day_fields(&DayFields::new(1.0))
        .build();
    assert_eq!(describe_span(&span).unwrap(), "day->fields");
    span.set_relative_to_with_str("1");
    assert_eq!(describe_span(&span).unwrap(), "day->string");

    assert_eq!(either_with_str("x").unwrap(), "string");
}

// A list holds the enum, which each arm's Rust value converts to, and a
// read is an item as it is.
#[wasm_bindgen_test]
fn list_takes_the_enum_each_arm_converts_to() {
    let day = Day::new(10.0).unwrap();
    let fields = DayFields::new(3.0);
    let items: [DayLike; 6] = [
        (&day).into(),
        "2".into(),
        (&String::from("4")).into(),
        JsString::from("5").into(),
        (&fields).into(),
        Zoned::new("UTC").unwrap().into(),
    ];
    assert_eq!(
        describe_all(&items).unwrap(),
        "day:10,string:2,string:4,string:5,fields:3,zoned:0"
    );
    let span = Span::new_with_str("7");
    let read = [span.start(), DayLike::from(day)];
    assert_eq!(describe_all(&read).unwrap(), "string:7,day:10");
}
