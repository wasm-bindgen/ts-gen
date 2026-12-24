#![cfg(target_arch = "wasm32")]

use wasm_bindgen::JsValue;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::indexed_access::*;

// The fixture has no backing module, so the globals are installed before
// the bindings first read them.
fn install() {
    js_sys::eval(
        "globalThis.Item ??= class Item {
            constructor(name) { this.name = name; }
        };
        globalThis.Collection ??= class Collection {};
        globalThis.makeMap ??= () => ({ a: 'one' });
        globalThis.makeItems ??= () => {
            const items = [new Item('first'), new Item('second')];
            items.namedItem = (name) => items.find((item) => item.name === name) ?? null;
            return items;
        };
        globalThis.makeCollection ??= () => new Collection();
        globalThis.makeNullable ??= () => ({ none: null, some: 'text' });
        globalThis.makeTable ??= () => ({ one: 1 });
        globalThis.makeSequence ??= () => {
            const items = [new Item('zero'), new Item('last')];
            items.setAt = function (index, value) { this[index] = value; };
            return items;
        };
        globalThis.makeLookup ??= () => ({ key: 'held', at: (key) => key.length });
        globalThis.Registry ??= class Registry {};
        globalThis.makePositioned ??= () => [new Item('zero'), new Item('last')];
        globalThis.makeSizedKeyed ??= () => ({
            size: 1,
            first: new Item('first'),
            at(index) { return index === 0 ? this.first : undefined; },
        });
        globalThis.makeKeyedIndexed ??= () => ({ first: new Item('first') });
        globalThis.makeKeyedAndIndexed ??= () => ({ first: new Item('first') });
        globalThis.makeKeyedAt ??= () => globalThis.makeSizedKeyed();
        globalThis.makeLookupBoth ??= () => ({ key: 'held', 3: 'third', at: (key) => key.length });",
    )
    .unwrap();
}

#[wasm_bindgen_test]
fn a_string_key_reads_and_writes() {
    install();
    let map = make_map().unwrap();
    assert_eq!(map.at("a").as_deref(), Some("one"));
    assert_eq!(map.at("missing"), None);

    map.set_at("b", "two");
    assert_eq!(map.at("b").as_deref(), Some("two"));
}

#[wasm_bindgen_test]
fn a_number_key_reads_an_element_and_its_parents_do() {
    install();
    let items = make_items().unwrap();
    assert_eq!(items.at(1).unwrap().name(), "second");
    assert!(items.at(2).is_none());
    assert_eq!(items.named_item("first").unwrap().unwrap().name(), "first");
}

#[wasm_bindgen_test]
fn both_keys_are_overloads() {
    install();
    let collection = make_collection().unwrap();
    assert!(collection.at(0).is_none());

    collection.set_at(0, &Item::new("indexed").unwrap());
    collection.set_at_with_key("named", &Item::new("keyed").unwrap());
    assert_eq!(collection.at(0).unwrap().name(), "indexed");
    assert_eq!(collection.at_with_key("named").unwrap().name(), "keyed");
    assert_eq!(collection.at_with_key("0").unwrap().name(), "indexed");
}

#[wasm_bindgen_test]
fn a_null_value_reads_as_none_and_is_written() {
    install();
    let map = make_nullable().unwrap();
    assert_eq!(map.at("none"), None);
    assert_eq!(map.at("some").as_deref(), Some("text"));

    map.set_at_with_null("some");
    assert_eq!(map.at("some"), None);
    assert!(JsValue::from("some").js_in(&map));
}

#[wasm_bindgen_test]
fn a_type_parameter_is_the_value() {
    install();
    let table = make_table().unwrap();
    assert_eq!(table.at("one").unwrap().value_of(), 1.0);

    table.set_at("two", &js_sys::Number::from(2));
    assert_eq!(table.at("two").unwrap().value_of(), 2.0);
    assert!(table.at("three").is_none());
}

#[wasm_bindgen_test]
fn element_access_stands_beside_methods_of_its_names() {
    install();
    let sequence = make_sequence().unwrap();
    // `Array.prototype.at` counts back from the end, and an element
    // access doesn't.
    assert_eq!(sequence.at(-1.0).unwrap().unwrap().name(), "last");
    assert_eq!(sequence.at_index(0).unwrap().name(), "zero");

    sequence.set_at(0.0, &Item::new("called").unwrap()).unwrap();
    assert_eq!(sequence.at_index(0).unwrap().name(), "called");
    sequence.set_at_index(1, &Item::new("written").unwrap());
    assert_eq!(sequence.at(1.0).unwrap().unwrap().name(), "written");
}

#[wasm_bindgen_test]
fn a_method_keyed_as_the_access_is_called() {
    install();
    let lookup = make_lookup().unwrap();
    assert_eq!(lookup.at("key").unwrap(), 3.0);
    assert_eq!(lookup.at_index("key"), "held");
    assert!(lookup.at_index("missing").is_undefined());
}

#[wasm_bindgen_test]
fn a_read_only_field_is_made_beside_the_access() {
    install();
    let entry = Entry::new("made");
    assert_eq!(entry.at(), "made");
    assert_eq!(entry.at_index("at").as_deref(), Some("made"));

    entry.set_at_index("other", "written");
    assert_eq!(entry.at_index("other").as_deref(), Some("written"));
    assert_eq!(entry.at(), "made");
}

#[wasm_bindgen_test]
fn a_static_index_signature_is_of_the_class() {
    install();
    assert_eq!(Registry::at_static("count"), None);
    Registry::set_at_static("count", 2.0);
    assert_eq!(Registry::at_static("count"), Some(2.0));
}

#[wasm_bindgen_test]
fn an_inherited_member_keeps_its_name() {
    install();
    let items = make_positioned().unwrap();
    assert_eq!(items.at(-1.0).unwrap().unwrap().name(), "last");
    assert_eq!(items.at_index(0).unwrap().name(), "zero");

    let keyed = make_sized_keyed().unwrap();
    assert_eq!(keyed.size(), 1.0);
    assert_eq!(keyed.at(0.0).unwrap().unwrap().name(), "first");
    assert_eq!(keyed.at_index("first").unwrap().name(), "first");
    keyed.set_at("second", &Item::new("second").unwrap());
    assert_eq!(keyed.at_index("second").unwrap().name(), "second");
}

#[wasm_bindgen_test]
fn accesses_of_two_keys_are_inherited_as_overloads() {
    install();
    let own = make_keyed_indexed().unwrap();
    assert_eq!(own.at("first").unwrap().name(), "first");
    assert!(own.at_with_i(0).is_none());
    own.set_at_with_i(0, &Item::new("zero").unwrap());
    assert_eq!(own.at_with_i(0).unwrap().name(), "zero");
    own.set_at("named", &Item::new("named").unwrap());
    assert_eq!(own.at("named").unwrap().name(), "named");

    let parents = make_keyed_and_indexed().unwrap();
    assert_eq!(parents.at("first").unwrap().name(), "first");
    parents.set_at_with_i(1, &Item::new("one").unwrap());
    assert_eq!(parents.at_with_i(1).unwrap().name(), "one");
}

#[wasm_bindgen_test]
fn an_access_a_method_is_found_in_place_of_is_named_apart() {
    install();
    let keyed = make_keyed_at().unwrap();
    assert_eq!(keyed.at(0.0).unwrap().unwrap().name(), "first");
    assert_eq!(keyed.at_index("first").unwrap().name(), "first");
    keyed.set_at("second", &Item::new("second").unwrap());
    assert_eq!(keyed.at_index("second").unwrap().name(), "second");

    let lookup = make_lookup_both().unwrap();
    assert_eq!(lookup.at("key").unwrap(), 3.0);
    assert_eq!(lookup.at_index("key"), "held");
    assert_eq!(lookup.at_index_with_i(3), "third");
}

#[wasm_bindgen_test]
fn a_parent_s_field_is_set_beside_a_getter_named_as_its_setter() {
    let label = LabelSet::new("read", "set");
    assert_eq!(label.a(), "read");
    assert_eq!(label.set_a(), "set");

    let note = NoteSet::new("written", "set");
    assert_eq!(note.a(), "written");
    assert_eq!(note.set_a(), "set");
    note.set_a_2("again");
    assert_eq!(note.a(), "again");

    let more = NoteSetMore::new("written", "set", "more");
    assert_eq!(
        (more.a(), more.set_a(), more.more()),
        ("written".into(), "set".into(), "more".into())
    );
    more.set_a_2("again");
    assert_eq!(more.a(), "again");
}
