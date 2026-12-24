#![cfg(target_arch = "wasm32")]

// Two interfaces of a union that share a discriminator's literals: the
// first is told from the second by the kind of value a property holds,
// in a test of its variant's own, as `ResponseInputItemMessage` is from
// `EasyInputMessage` by its `content`.
use wasm_bindgen::convert::TryFromJsValue;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::*;

use ts_gen_integration_tests::arm_kinds::*;

// The fixture has no backing module, so the global is installed before
// the bindings first read it.
fn install() -> Inbox {
    js_sys::eval(
        "{
        const part = (text) => ({ text });
        const messages = {
            listed: { role: 'user', content: [part('a'), part('b')] },
            easy: { role: 'user', content: 'hi' },
            system: { role: 'system', content: [] },
            told: { role: 'system', content: 'be brief' },
            assistant: { role: 'assistant', content: [part('c')] },
            // The properties are getters of a prototype, as a runtime's are.
            inherited: Object.create({
                get role() { return 'user'; },
                get content() { return [part('p')]; },
            }),
        };
        const values = {
            flag: { tag: 'a', value: true },
            size: { tag: 'a', value: 2 },
            big: { tag: 'a', value: 3n },
            label: { tag: 'a', value: 'four' },
            wider: { tag: 'b', value: 5 },
            widest: { tag: 'c', value: 6n },
            last: { tag: 'd', value: 'seven' },
        };
        const notes = {
            titled: { kind: 'note', title: 'a title' },
            counted: { kind: 'note', count: 2 },
            tally: { kind: 'tally', count: 3 },
        };
        const drafts = {
            draft: { kind: 'draft', title: 'a draft' },
            numbered: { kind: 'draft', title: 2 },
            sheet: { kind: 'sheet', title: 3 },
        };
        const inbox = {
            next: (key) => messages[key],
            last: (key) => messages[key],
            find: (key) => messages[key] ?? null,
            load: async (key) => messages[key],
            all: () => [messages.listed, messages.easy, messages.assistant],
            send: (item) =>
                `${item.role}:${Array.isArray(item.content) ? item.content.length : item.content}`,
            value: (key) => values[key],
            note: (key) => notes[key],
            mail: (key) => ({ kind: key, by: 'post' }),
            draft: (key) => drafts[key],
        };
        globalThis.inbox = () => inbox;
        }",
    )
    .unwrap();
    inbox().unwrap()
}

fn next(read: InboxNextResult) -> String {
    match read {
        InboxNextResult::InputMessage(m) => {
            let role = match m.role() {
                InputMessageRole::User => "user",
                InputMessageRole::System => "system",
                _ => "other",
            };
            format!("input:{role}:{}", m.content().len())
        }
        InboxNextResult::EasyMessage(m) => {
            let role = match m.role() {
                EasyMessageRole::User => "user",
                EasyMessageRole::System => "system",
                EasyMessageRole::Assistant => "assistant",
                _ => "other",
            };
            match m.content() {
                EasyMessageContent::String(s) => format!("easy:{role}:{s}"),
                EasyMessageContent::VecOfInputPart(parts) => format!("easy:{role}:{}", parts.len()),
            }
        }
    }
}

// By `role` alone each of these is an `InputMessage`: one whose `content`
// is a string is the `EasyMessage` it is declared as.
#[wasm_bindgen_test]
fn a_message_is_told_by_what_its_content_holds() {
    let inbox = install();
    assert_eq!(next(inbox.next("listed").unwrap()), "input:user:2");
    assert_eq!(next(inbox.next("easy").unwrap()), "easy:user:hi");
    assert_eq!(next(inbox.next("system").unwrap()), "input:system:0");
    assert_eq!(next(inbox.next("told").unwrap()), "easy:system:be brief");
    // A role the first doesn't declare is the second's, whatever it holds.
    assert_eq!(next(inbox.next("assistant").unwrap()), "easy:assistant:1");
    assert_eq!(next(inbox.next("inherited").unwrap()), "input:user:1");
}

// `EasyMessage | InputMessage` is tested as `InputMessage | EasyMessage`
// is.
#[wasm_bindgen_test]
fn the_arms_are_told_apart_however_the_union_is_written() {
    let inbox = install();
    assert!(
        matches!(inbox.last("listed").unwrap(), InboxLastResult::InputMessage(m) if m.content().len() == 2)
    );
    assert!(matches!(
        inbox.last("easy").unwrap(),
        InboxLastResult::EasyMessage(m) if matches!(m.content(), EasyMessageContent::String(s) if s == "hi")
    ));
}

#[wasm_bindgen_test]
fn an_optional_value_is_told_apart_too() {
    let inbox = install();
    assert!(matches!(
        inbox.find("listed").unwrap(),
        Some(InboxFindResult::InputMessage(_))
    ));
    assert!(matches!(
        inbox.find("easy").unwrap(),
        Some(InboxFindResult::EasyMessage(_))
    ));
    assert!(inbox.find("none").unwrap().is_none());
    assert!(matches!(
        inbox.find("told"),
        Ok(Some(InboxFindResult::EasyMessage(_)))
    ));
}

#[wasm_bindgen_test]
async fn an_awaited_value_is_told_apart_too() {
    let inbox = install();
    let listed = inbox.load("listed").await.unwrap();
    assert!(matches!(listed, InboxLoadResult::InputMessage(m) if m.content().len() == 2));
    let easy = inbox.load("easy").await.unwrap();
    assert!(matches!(easy, InboxLoadResult::EasyMessage(_)));
}

#[wasm_bindgen_test]
fn each_element_of_a_list_is_told_apart() {
    let inbox = install();
    let all = inbox.all().unwrap();
    assert!(matches!(
        &all[..],
        [
            InboxAllResult::InputMessage(_),
            InboxAllResult::EasyMessage(_),
            InboxAllResult::EasyMessage(_)
        ]
    ));
}

// A parameter of the union is a binding for each arm, and each is passed
// as it is: nothing is tested on the way out.
#[wasm_bindgen_test]
fn a_written_arm_is_passed_as_it_is() {
    let inbox = install();
    let parts = [InputPart::new("a"), InputPart::new("b")];
    let input = InputMessage::new(InputMessageRole::User, &parts);
    assert_eq!(inbox.send(&input).unwrap(), "user:2");
    let easy = EasyMessage::new_with_str(EasyMessageRole::User, "hi");
    assert_eq!(inbox.send_with_easy_message(&easy).unwrap(), "user:hi");
    let listed = EasyMessage::new_with_slice(EasyMessageRole::Assistant, &parts);
    assert_eq!(
        inbox.send_with_easy_message(&listed).unwrap(),
        "assistant:2"
    );
    assert!(matches!(InboxItem::from(input), InboxItem::InputMessage(_)));
    assert!(matches!(InboxItem::from(&easy), InboxItem::EasyMessage(_)));
}

// The test is the variant's and not the type's: a cast to the interface
// still goes by its `role` alone.
#[wasm_bindgen_test]
fn the_type_is_tested_as_it_was() {
    let easy = js_sys::eval("({ role: 'user', content: 'hi' })").unwrap();
    assert!(easy.has_type::<InputMessage>());
    assert!(easy.has_type::<EasyMessage>());
    assert!(matches!(
        InboxNextResult::try_from_js_value(easy),
        Ok(InboxNextResult::EasyMessage(_))
    ));
}

#[wasm_bindgen_test]
fn a_property_of_no_such_kind_is_the_later_arm() {
    let read = |js: &str| InboxNextResult::try_from_js_value(js_sys::eval(js).unwrap());
    // Absent, `null` and of another kind.
    for js in [
        "({ role: 'user' })",
        "({ role: 'user', content: null })",
        "({ role: 'user', content: 5 })",
        "({ role: 'user', content: { length: 0 } })",
    ] {
        assert!(
            matches!(read(js), Ok(InboxNextResult::EasyMessage(_))),
            "{js}"
        );
    }
    // A read that throws fails the variant's test, and the next is tried.
    let thrown = "({ role: 'user', get content() { throw new Error('no content'); } })";
    assert!(matches!(read(thrown), Ok(InboxNextResult::EasyMessage(_))));
    // A role neither declares is neither, as before.
    assert!(read("({ role: 'tool', content: [] })").is_err());
    assert!(read("null").is_err());
    assert!(read("'user'").is_err());
}

// Each arm is told from those after it by the kind of its `value`: a
// boolean, a number and a bigint. The last takes what is left.
#[wasm_bindgen_test]
fn a_boolean_a_number_and_a_bigint_tell_arms_apart() {
    let inbox = install();
    assert!(matches!(inbox.value("flag").unwrap(), InboxValueResult::Flag(f) if f.value()));
    assert!(matches!(inbox.value("size").unwrap(), InboxValueResult::Size(s) if s.value() == 2.0));
    assert!(matches!(inbox.value("big").unwrap(), InboxValueResult::Big(b) if b.value() == 3));
    assert!(
        matches!(inbox.value("label").unwrap(), InboxValueResult::Label(l) if l.value() == "four")
    );
    assert!(
        matches!(inbox.value("wider").unwrap(), InboxValueResult::Size(s) if s.tag() == SizeTag::B)
    );
    assert!(
        matches!(inbox.value("widest").unwrap(), InboxValueResult::Big(b) if b.tag() == BigTag::C)
    );
    assert!(
        matches!(inbox.value("last").unwrap(), InboxValueResult::Label(l) if l.tag() == LabelTag::D)
    );
    // A boolean under a tag the first arm doesn't declare is the last
    // arm's, whose own test is its tag.
    let other = js_sys::eval("({ tag: 'b', value: true })").unwrap();
    assert!(matches!(
        InboxValueResult::try_from_js_value(other),
        Ok(InboxValueResult::Label(_))
    ));
}

// `Counted` declares no `title`, so a note with one is `Titled`.
#[wasm_bindgen_test]
fn a_property_the_later_arm_doesnt_declare_tells_them_apart() {
    let inbox = install();
    assert!(
        matches!(inbox.note("titled").unwrap(), InboxNoteResult::Titled(t) if t.title() == "a title")
    );
    assert!(
        matches!(inbox.note("counted").unwrap(), InboxNoteResult::Counted(c) if c.count() == 2.0)
    );
    assert!(
        matches!(inbox.note("tally").unwrap(), InboxNoteResult::Counted(c) if c.kind() == CountedKind::Tally)
    );
}

// `Draft` reads its `title` by a getter whose setter takes a number too,
// so the two are methods in the IR: the arm is still told by the string
// the getter gives, and a draft with a number is a `Sheet`.
#[wasm_bindgen_test]
fn an_accessor_that_is_no_field_tells_arms_apart() {
    let inbox = install();
    assert!(
        matches!(inbox.draft("draft").unwrap(), InboxDraftResult::Draft(d) if d.title() == "a draft")
    );
    assert!(
        matches!(inbox.draft("numbered").unwrap(), InboxDraftResult::Sheet(s) if s.title() == 2.0)
    );
    assert!(
        matches!(inbox.draft("sheet").unwrap(), InboxDraftResult::Sheet(s) if s.kind() == SheetKind::Sheet)
    );
}

// Both hold a string as `by`, so nothing tells a `Posted` of `mail` from
// a `Signed`, which is warned of.
#[wasm_bindgen_test]
fn arms_no_property_tells_apart_are_read_as_before() {
    let inbox = install();
    assert!(matches!(
        inbox.mail("mail").unwrap(),
        InboxMailResult::Signed(_)
    ));
    assert!(matches!(inbox.mail("card").unwrap(), InboxMailResult::Posted(p) if p.by() == "post"));
}

#[wasm_bindgen_test]
fn a_converted_value_is_told_apart() {
    let listed: JsValue = js_sys::eval("({ role: 'system', content: [] })").unwrap();
    assert!(matches!(
        InboxItem::try_from_js_value(listed),
        Ok(InboxItem::InputMessage(_))
    ));
}
