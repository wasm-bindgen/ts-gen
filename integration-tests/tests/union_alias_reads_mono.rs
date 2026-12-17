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
        options("zoned").relative_to(),
        Some(relative_options::RelativeTo::Zoned(z)) if z.zone() == "UTC"
    ));
    assert!(matches!(
        options("day").relative_to(),
        Some(relative_options::RelativeTo::Day(d)) if d.day() == 3.0
    ));
    assert!(matches!(
        options("string").relative_to(),
        Some(relative_options::RelativeTo::String(s)) if s == "2020-01-01"
    ));
    assert!(matches!(
        options("dayFields").relative_to(),
        Some(relative_options::RelativeTo::Object(_))
    ));
    assert!(options("missing").relative_to().is_none());
    assert!(matches!(
        relative_to("zonedFields"),
        relative_to::Return::Object(_)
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
fn read_writes_back_by_its_arm() {
    let target = options("string");
    match options("zoned").zone() {
        Zone::Zoned(zoned) => target.set_zone_with_zoned(&zoned),
        Zone::String(s) => target.set_zone_with_str(&s),
    }
    assert!(matches!(target.zone(), Zone::Zoned(z) if z.zone() == "UTC"));
    match options("zonedFields").zoned().unwrap() {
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
    assert_eq!(describe_fields(&ZonedFields::new("UTC")), "zone:UTC");
    assert_eq!(
        describe_fields_with_day_fields(&DayFields::new(4.0)),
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
    assert_eq!(Day::compare_with_day_and_day(&day, &day), 0.0);
    assert_eq!(Day::compare_with_day_and_str(&day, "10"), 0.0);
    assert_eq!(Day::compare_with_day_and_zoned(&day, &zoned), 1.0);
    assert_eq!(Day::compare_with_zoned_and_two(&zoned, &fields), -1.0);
    assert_eq!(
        Day::compare_with_str_and_two(String::from("5"), &fields),
        0.0
    );
    assert_eq!(
        Day::compare_with_str_and_two(&String::from("5"), &fields),
        0.0
    );
    assert_eq!(
        Day::compare_with_str_and_day(JsString::from("9"), &day),
        -1.0
    );
    assert_eq!(
        Day::try_compare_with_one_and_day(&fields, &day).unwrap(),
        -1.0
    );
}

#[wasm_bindgen_test]
fn from_and_equals_bind_every_arm() {
    let day = Day::new(10.0).unwrap();
    let fields = DayFields::new(10.0);
    let from_day = Day::from_with_day(&day);
    let from_str = Day::from_with_str("10");
    let from_fields = Day::from_with_item(&fields);
    for d in [&from_day, &from_str, &from_fields] {
        assert_eq!(d.day(), 10.0);
    }
    assert!(day.equals_with_day(&from_day));
    assert!(day.equals_with_str("10"));
    assert!(day.equals_with_other(&fields));
    assert!(!day.equals_with_zoned(&Zoned::new("UTC").unwrap()));
    assert!(day.try_equals_with_str(String::from("10")).unwrap());

    let options = FromOptions::builder()
        .overflow(from_options::Overflow::Reject)
        .build();
    assert_eq!(Day::from_with_str_and_options("1", &options).day(), 1.0);
    assert_eq!(day.until_with_other(&fields), 0.0);
    assert_eq!(day.until_with_str_and_options("15", &options), -5.0);
}

#[wasm_bindgen_test]
fn primitive_arms_take_their_rust_values() {
    let day = Day::new(10.0).unwrap();
    assert_eq!(day.shift(2.0).day(), 12.0);
    assert_eq!(day.shift_with_str("3").day(), 13.0);
    assert_eq!(day.shift_with_bool(true).day(), 11.0);
}

#[wasm_bindgen_test]
fn arms_compose_with_literals_nulls_and_options() {
    let day = Day::new(10.0).unwrap();
    assert_eq!(day.step_with_str(day::Direction::Next, "1"), "next:string");
    assert_eq!(
        day.step_with_day(day::Direction::Previous, &day),
        "previous:day"
    );
    assert_eq!(day.pick(), "none");
    assert_eq!(day.pick_with_day(&day), "day");
    // `undefined` that can't be omitted is the first arm's `Option`.
    assert_eq!(day.between_with_day_and_str(None, "1"), "undefined..string");
    assert_eq!(
        day.between_with_day_and_end(Some(&day), &DayFields::new(1.0)),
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
    assert_eq!(describe_with_day(&day), "day:10");
    assert_eq!(describe_with_str("2"), "string:2");
    assert_eq!(describe_with_item(&DayFields::new(3.0)), "fields:3");
    assert_eq!(describe_with_zoned(&Zoned::new("UTC").unwrap()), "zoned:0");

    let span = Span::new_with_str("1");
    assert_eq!(describe_span(&span), "string->none");
    let span = Span::builder_with_day(&day)
        .relative_to_with_day_fields(&DayFields::new(1.0))
        .build();
    assert_eq!(describe_span(&span), "day->fields");
    span.set_relative_to_with_str("1");
    assert_eq!(describe_span(&span), "day->string");

    assert_eq!(either_with_str("x"), "string");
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
        describe_all(&items),
        "day:10,string:2,string:4,string:5,fields:3,zoned:0"
    );
    let span = Span::new_with_str("7");
    let read = [span.start(), DayLike::from(day)];
    assert_eq!(describe_all(&read), "string:7,day:10");
}
