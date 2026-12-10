//! Wire layouts: the layouts IR.md states, checked directly, and a golden
//! rendering of every IR.md example under each test profile
//! (`tests/layout/<profile>.txt`, rewritten with `BLESS=1`).

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path as FsPath;

use ts_gen_abi::ir::*;
use ts_gen_abi::key::{Keyed, Role};
use ts_gen_abi::layout::*;
use ts_gen_abi::profile::Profile;
use ts_gen_abi::resolve::Context;
use ts_gen_abi::text;

fn profile(src: &str) -> Profile {
    Profile::parse(src).unwrap()
}

const PROFILES: &[(&str, &str)] = &[
    ("linear32", "all-linear"),
    ("linear64", "all-linear\nmemory = 64"),
    ("gc", "all-gc"),
    ("gc-host", "all-gc\nstr = host\nmemory = 32"),
    ("host", "all-host"),
    (
        "mixed",
        "all-linear\nmemory = 64\nvec = gc\nstr = gc+wtf16\nhandles = gc",
    ),
];

fn parse(src: &str) -> Ir {
    let src = if src.trim_start().starts_with("ir ") {
        src.to_string()
    } else {
        format!("ir 1;\n{src}")
    };
    text::parse(&src).unwrap_or_else(|e| panic!("{e}\n{src}"))
}

fn member<'a>(keys: &'a [Keyed<'a>], key: &str) -> &'a Keyed<'a> {
    keys.iter()
        .find(|k| k.key == key)
        .unwrap_or_else(|| panic!("no member {key}"))
}

fn sig(ir: &Ir, p: &Profile, key: &str) -> String {
    let l = Layouts::new(ir, p);
    let keys = l.keys.members();
    l.member(member(&keys, key), &[])
        .unwrap()
        .core()
        .to_string()
}

fn ty(src: &str) -> Type {
    let ir = parse(&format!("f(x: {src});"));
    match &ir.items[0] {
        Decl::Member(m) => m.params[0].ty.clone(),
        _ => unreachable!(),
    }
}

fn wire_of(ir: &Ir, p: &Profile, t: &str, flow: Flow) -> String {
    let l = Layouts::new(ir, p);
    let r = l.repr(&ty(t), &Context::default(), flow).unwrap();
    let w: Vec<String> = l.wire(&r).unwrap().iter().map(|v| v.to_string()).collect();
    format!("({})", w.join(", "))
}

const BODY: &str = r#"
class ReadableStream {}
enum Body {
  Text(str);
  Bytes(u8[]);
  Stream(ReadableStream);
}
f(b: Body);
"#;

#[test]
fn body_enum_slots() {
    let ir = parse(BODY);
    let lin = profile("all-linear");
    assert_eq!(sig(&ir, &lin, "f(Body)"), "(i32, i32, i32, externref)");
    let l = Layouts::new(&ir, &lin);
    let r = l
        .repr(&Type::named(["Body"]), &Context::default(), Flow::ToJs)
        .unwrap();
    let Kind::Enum { layout, .. } = &r.kind else {
        panic!()
    };
    let arms: Vec<(&str, i64, Vec<usize>)> = layout
        .arms
        .iter()
        .map(|a| (a.name.as_str(), a.index, a.slots.clone()))
        .collect();
    assert_eq!(
        arms,
        [
            ("Text", 1, vec![0, 1]),
            ("Bytes", 2, vec![0, 1]),
            ("Stream", 3, vec![2]),
        ]
    );
    // GC: slots are nullable so unused ones can be null. A WTF-16 `str`
    // and a `u8[]` are distinct arrays; a UTF-8 `str` shares the `u8[]`'s.
    assert_eq!(
        sig(&ir, &profile("all-gc"), "f(Body)"),
        "(i32, (ref null (array (mut i16))), (ref null (array (mut i8))), externref)"
    );
    assert_eq!(
        sig(&ir, &profile("all-gc\nstr = gc+utf8"), "f(Body)"),
        "(i32, (ref null (array (mut i8))), externref)"
    );
}

#[test]
fn an_enum_layout_carries_its_test_order() {
    let ir = parse(
        r#"
class C {}
interface I {}
enum Base {
  Text(str);
  Obj(I);
}
enum Child extends Base {
  Num(f64);
  Inst(C);
  @fallback Other(Any);
}
"#,
    );
    let p = profile("all-linear");
    let l = Layouts::new(&ir, &p);
    let layout = l
        .enum_of(&Path::new(["Child"]), &Context::default(), Flow::ToLang)
        .unwrap();
    let names: Vec<&str> = layout
        .tests
        .iter()
        .map(|i| layout.arms[*i].name.as_str())
        .collect();
    // The child's arms by kind, then the base's, then the fallback.
    assert_eq!(names, ["Inst", "Num", "Obj", "Text", "Other"]);
    assert_eq!(layout.own_tier, 2);
    let ranks: Vec<u8> = layout.arms.iter().map(|a| a.rank).collect();
    assert_eq!(ranks, [3, 2, 3, 1, 4]);
}

#[test]
fn an_arm_is_tested_as_what_its_alias_names() {
    let ranks = |src: &str| {
        let ir = parse(src);
        let p = profile("all-linear");
        let l = Layouts::new(&ir, &p);
        let layout = l
            .enum_of(&Path::new(["E"]), &Context::default(), Flow::ToLang)
            .unwrap();
        let ranks: Vec<u8> = layout.arms.iter().map(|a| a.rank).collect();
        (ranks, layout.tests.clone())
    };
    let aliased = ranks(
        r#"
class C {}
interface I {}
type Text<T> = str!;
type Inst = C?;
type Either = Nested;
enum Nested { I(I); F64(f64); }
enum E {
  A(I);
  B(Text<I>);
  D(Inst);
  G(Either);
}
"#,
    );
    let written = ranks(
        r#"
class C {}
interface I {}
enum Nested { I(I); F64(f64); }
enum E {
  A(I);
  B(str!);
  D(C?);
  G(Nested);
}
"#,
    );
    assert_eq!(aliased, written);
    assert_eq!(aliased, (vec![2, 3, 1, 2], vec![2, 0, 3, 1]));
}

#[test]
fn first_fit_never_needs_more_slots_than_positional() {
    let ir = parse(
        r#"
class C {}
enum E {
  A(u32, C);
  B(C);
  D(C, C, f64);
  G(f64, u32);
}
f(e: E);
"#,
    );
    // A: i32 0, extern 1. B: extern 1. D: extern 1, extern 2, f64 3.
    // G: f64 3, i32 0.
    assert_eq!(
        sig(&ir, &profile("all-linear"), "f(E)"),
        "(i32, i32, externref, externref, f64)"
    );
}

#[test]
fn err_and_its_children_share_the_tag_wire() {
    let ir = parse(
        r#"
enum KvError extends err {
  @js(instance = DOMException[name = "NotFoundError"]) NotFound(Str);
}
class Kv {
  get(key: str): str throws KvError;
}
"#,
    );
    for (_, p) in PROFILES {
        let p = profile(p);
        let l = Layouts::new(&ir, &p);
        let cx = Context::default();
        assert_eq!(
            l.tag(&Path::new(["KvError"]), &cx).unwrap(),
            [ValType::I32, ValType::EXTERNREF]
        );
        assert_eq!(
            l.tag(&Path::err(), &cx).unwrap(),
            [ValType::I32, ValType::EXTERNREF]
        );
        let e = l
            .enum_of(&Path::new(["KvError"]), &cx, Flow::ToLang)
            .unwrap();
        let arms: Vec<(&str, i64)> = e.arms.iter().map(|a| (a.name.as_str(), a.index)).collect();
        assert_eq!(arms, [("TypeError", 1), ("Error", -1), ("NotFound", 2)]);
        let keys = l.keys.members();
        let s = l.member(member(&keys, "Kv#get(str)"), &[]).unwrap();
        assert_eq!(s.throws.unwrap().path, "KvError");
    }
}

#[test]
fn combined_bases_keep_their_stated_indices() {
    let ir = parse(
        r#"
enum DateUnit { @js("day") Day; }
enum TimeUnit { @js("hour") Hour = 2; @js("minute") Minute; }
enum Unit extends TimeUnit, DateUnit { @js("week") Week; }
"#,
    );
    let p = profile("all-gc");
    let l = Layouts::new(&ir, &p);
    let e = l
        .enum_of(&Path::new(["Unit"]), &Context::default(), Flow::ToLang)
        .unwrap();
    let arms: Vec<(&str, i64)> = e.arms.iter().map(|a| (a.name.as_str(), a.index)).collect();
    assert_eq!(arms, [("Hour", 2), ("Minute", 3), ("Day", 1), ("Week", 4)]);
}

#[test]
fn nullable_encodings() {
    let ir = parse("enum Method { @js(\"GET\") Get; }\nenum Flags: u32 { Read = 1; }\nclass C {}");
    let lin = profile("all-linear");
    let cases = [
        ("bool?", "(i32)"),
        ("u8?", "(i32)"),
        ("i16?", "(i32)"),
        ("i53?", "(i64)"),
        ("u32?", "(i32, i32)"),
        ("i64?", "(i32, i64)"),
        ("f16?", "(i32, f32)"),
        ("f64?", "(i32, f64)"),
        ("Method?", "(i32)"),
        ("Flags", "(i32)"),
        ("Flags?", "(i32, i32)"),
        ("str?", "(i32, i32)"),
        ("C?", "(externref)"),
        ("(u32, bool)?", "(i32, i32, i32)"),
        ("str?!", "(i32, i32, i32)"),
        ("Str?!", "(externref)"),
    ];
    for (t, w) in cases {
        assert_eq!(wire_of(&ir, &lin, t, Flow::ToJs), w, "{t}");
    }
    let l = Layouts::new(&ir, &lin);
    let r = l.repr(&ty("u8?"), &Context::default(), Flow::ToJs).unwrap();
    assert_eq!(
        r.kind,
        Kind::NullScalar(Scalar::U8, ScalarNull::Niche(i32::MIN as i64))
    );
    let r = l
        .repr(&ty("bool?"), &Context::default(), Flow::ToJs)
        .unwrap();
    assert_eq!(r.kind, Kind::NullScalar(Scalar::Bool, ScalarNull::Niche(2)));
    let r = l
        .repr(&ty("u53?"), &Context::default(), Flow::ToJs)
        .unwrap();
    assert_eq!(
        r.kind,
        Kind::NullScalar(Scalar::U53, ScalarNull::Niche(i64::MIN))
    );
    let gc = profile("all-gc");
    assert_eq!(
        wire_of(&ir, &gc, "str?", Flow::ToJs),
        "((ref null (array (mut i16))))"
    );
    assert_eq!(
        wire_of(&ir, &gc, "str", Flow::ToJs),
        "((ref (array (mut i16))))"
    );
}

#[test]
fn tuples_flatten_in_direct_positions() {
    let ir = parse("f(p: (u32, (f64, bool)));");
    assert_eq!(
        sig(&ir, &profile("all-linear"), "f((u32,(f64,bool)))"),
        "(i32, f64, i32)"
    );
}

#[test]
fn linear_array_splits_memory_and_table() {
    let ir = parse("class Request {}");
    let lin = profile("all-linear");
    let l = Layouts::new(&ir, &lin);
    let r = l
        .repr(
            &ty("arr<(u32, str, Request)>"),
            &Context::default(),
            Flow::ToJs,
        )
        .unwrap();
    assert_eq!(
        l.wire(&r).unwrap(),
        [ValType::I32, ValType::I32, ValType::I32]
    );
    let Kind::Array { elem, .. } = &r.kind else {
        panic!()
    };
    let e = l.elem(elem).unwrap();
    assert_eq!((e.size, e.align), (12, 4));
    let fields: Vec<(u32, FieldKind)> = e
        .fields
        .iter()
        .map(|f| (f.offset, f.kind.clone()))
        .collect();
    assert_eq!(
        fields,
        [
            (0, FieldKind::Scalar(Scalar::U32)),
            (4, FieldKind::Ptr),
            (8, FieldKind::Len)
        ]
    );
    assert_eq!(e.refs, [ValType::EXTERNREF]);
    assert_eq!(l.alloc(&r).unwrap(), Some(Alloc { size: 12, align: 4 }));

    // Packed, unaligned: a nullable scalar is `(u8 present, T)`.
    let r = l
        .repr(&ty("arr<(u8, f64?)>"), &Context::default(), Flow::ToJs)
        .unwrap();
    let Kind::Array { elem, .. } = &r.kind else {
        panic!()
    };
    let e = l.elem(elem).unwrap();
    let fields: Vec<(u32, FieldKind)> = e
        .fields
        .iter()
        .map(|f| (f.offset, f.kind.clone()))
        .collect();
    assert_eq!(
        fields,
        [
            (0, FieldKind::Scalar(Scalar::U8)),
            (1, FieldKind::Present),
            (2, FieldKind::Scalar(Scalar::F64)),
        ]
    );
    assert_eq!((e.size, e.align), (10, 8));

    // References only: `(base, len)`; memory64 widens `len` but not `base`.
    assert_eq!(wire_of(&ir, &lin, "arr<Request>", Flow::ToJs), "(i32, i32)");
    let m64 = profile("all-linear\nmemory = 64");
    assert_eq!(wire_of(&ir, &m64, "arr<Request>", Flow::ToJs), "(i32, i64)");
    assert_eq!(
        wire_of(&ir, &m64, "arr<(u32, Request)>", Flow::ToJs),
        "(i64, i32, i64)"
    );
    assert_eq!(wire_of(&ir, &m64, "str", Flow::ToJs), "(i64, i64)");
}

#[test]
fn gc_array_elements() {
    let ir = parse("class Request {}");
    let gc = profile("all-gc");
    assert_eq!(
        wire_of(&ir, &gc, "arr<(u32, str)>", Flow::ToJs),
        "((ref (array (mut (ref null (struct (field i32) (field (ref (array (mut i16))))))))))"
    );
    assert_eq!(
        wire_of(&ir, &gc, "arr<u8[]>", Flow::ToJs),
        "((ref (array (mut (ref null (array (mut i8)))))))"
    );
    assert_eq!(
        wire_of(&ir, &gc, "arr<Request>?", Flow::ToJs),
        "((ref null (array (mut externref))))"
    );
    assert_eq!(
        wire_of(&ir, &gc, "f16[]", Flow::ToJs),
        "((ref (array (mut i16))))"
    );
    assert_eq!(
        wire_of(&ir, &gc, "u32[]", Flow::ToJs),
        "((ref (array (mut i32))))"
    );
}

#[test]
fn reference_wire_types() {
    let ir = parse(
        r#"
class Request {}
class Response {}
class Cache {
  put(request: Request, response: Response): future<unit>;
}
class Map<K, V> {
  get(key: K): V?;
  set(key: K, value: V);
}
export class Counter {
  new();
  increment(by: u32): future<u32>;
  get count(): u32;
  static create(): Counter;
}
class EventTarget {
  addEventListener(type: str, listener: fn(Event));
}
class Event {}
"#,
    );
    let lin = profile("all-linear");
    let gc = profile("all-gc");
    for p in [&lin, &gc] {
        assert_eq!(
            sig(&ir, p, "Cache#put(Request,Response)"),
            "(externref, externref, externref) -> (externref)"
        );
    }
    // Erased `T`: `externref` in linear, `anyref` with GC handles.
    assert_eq!(
        sig(&ir, &lin, "Map#set(K,V)"),
        "(externref, externref, externref)"
    );
    assert_eq!(sig(&ir, &gc, "Map#set(K,V)"), "(externref, anyref, anyref)");
    // Exported class instance members take `(this, handle, args…)`.
    assert_eq!(
        sig(&ir, &lin, "Counter#increment(u32)"),
        "(externref, i32, i32) -> (externref)"
    );
    assert_eq!(
        sig(&ir, &gc, "Counter#increment(u32)"),
        "(externref, anyref, i32) -> (externref)"
    );
    assert_eq!(sig(&ir, &lin, "Counter.new()"), "(externref) -> (i32)");
    assert_eq!(sig(&ir, &lin, "Counter.create()"), "() -> (i32)");
    assert_eq!(
        sig(
            &ir,
            &profile("all-linear\nmemory = 64"),
            "Counter#get:count()"
        ),
        "(externref, i64) -> (i32)"
    );
    // A callback the language provides is its handle.
    assert_eq!(
        sig(&ir, &lin, "EventTarget#addEventListener(str,fn(Event))"),
        "(externref, i32, i32, i32)"
    );
    assert_eq!(
        sig(&ir, &gc, "EventTarget#addEventListener(str,fn(Event))"),
        "(externref, (ref (array (mut i16))), anyref)"
    );
}

#[test]
fn host_carriers_are_externref() {
    let ir = parse(
        r#"
class Map<K, V> {
  set(key: K, value: V);
}
export class Counter {
  increment(by: u32): u32;
}
class EventTarget {
  addEventListener(type: str, listener: fn(Event));
}
class Event {}
f(bytes: u8[], xs: arr<(u32, str)>, into: *mut f64[]): u8[]?;
"#,
    );
    let host = profile("all-host");
    assert_eq!(
        sig(&ir, &host, "Map#set(K,V)"),
        "(externref, externref, externref)"
    );
    assert_eq!(
        sig(&ir, &host, "Counter#increment(u32)"),
        "(externref, externref, i32) -> (i32)"
    );
    assert_eq!(
        sig(&ir, &host, "EventTarget#addEventListener(str,fn(Event))"),
        "(externref, externref, externref)"
    );
    assert_eq!(
        sig(&ir, &host, "f(u8[],arr<(u32,str)>,*mut:f64[])"),
        "(externref, externref, externref) -> (externref)"
    );
    // Host sequences inside a linear `arr<T>` are table entries.
    let mixed = profile("all-linear\nvec = host");
    let l = Layouts::new(&ir, &mixed);
    let r = l
        .repr(&ty("arr<u8[]>"), &Context::default(), Flow::ToJs)
        .unwrap();
    let Kind::Array { elem, .. } = &r.kind else {
        panic!()
    };
    let e = l.elem(elem).unwrap();
    assert!(e.fields.is_empty());
    assert_eq!(e.refs, vec![ValType::EXTERNREF]);
}

#[test]
fn mono_variants_substitute_their_arguments() {
    let ir = parse(
        r#"
class Map<K, V> {
  get(key: K): V?;
}
class Array<T> {
  map<U>(f: fn(T) -> U): arr<U>;
}
"#,
    );
    let lin = profile("all-linear");
    let l = Layouts::new(&ir, &lin);
    let keys = l.keys.members();
    let s = l
        .member(
            member(&keys, "Map#get(K)"),
            &[Type::Str, Type::Scalar(Scalar::F64)],
        )
        .unwrap();
    assert_eq!(s.core().to_string(), "(externref, i32, i32) -> (i32, f64)");
    assert_eq!(s.results[0].repr.ty, "f64?");
    let s = l
        .member(
            member(&keys, "Array#map(fn(T)->U)"),
            &[Type::Scalar(Scalar::F64), Type::StrBox],
        )
        .unwrap();
    assert_eq!(s.params[1].repr.ty, "fn(f64)->Str");
    assert_eq!(s.results[0].repr.ty, "arr<Str>");
    assert_eq!(s.core().to_string(), "(externref, i32) -> (i32, i32)");
    let Kind::Fn { provided, .. } = &s.params[1].repr.kind else {
        panic!()
    };
    assert!(provided.is_some());
    let t = l.fn_op(&s.params[1].repr).unwrap();
    assert_eq!(t.core().to_string(), "(i32, f64) -> (externref)");
    assert!(l.member(member(&keys, "Map#get(K)"), &[Type::Str]).is_err());
}

/// An empty applies to what a substitution or an alias puts under it: a `?`
/// takes `null` too, so it replaces the empties there, and a `!` over a `?`
/// is `T?!`.
#[test]
fn empties_compose() {
    let ir = parse(
        "class Foo {}\ntype M = Foo!;\ntype N = Foo?;\n\
         class Widget<T> {\n  get(): T?;\n  peek(): T;\n  take(): T!;\n  both(): T?!;\n}\n\
         a(): M?;\nb(): M!;\nc(): M;\nd(): N!;\ne(): N?;\n",
    );
    let p = Profile::all_linear();
    let l = Layouts::new(&ir, &p);
    let keys = l.keys.members();
    let result = |key: &str, arg: Option<&str>| {
        let args: Vec<Type> = arg.map(ty).into_iter().collect();
        let s = l.member(member(&keys, key), &args).unwrap();
        let r = &s.results[0];
        (r.repr.ty.clone(), r.wire.len(), r.repr.js_null)
    };
    for (key, arg, spelled, wire, null) in [
        ("Widget#get()", "Foo", "Foo?", 1, false),
        ("Widget#get()", "Foo?", "Foo?", 1, false),
        ("Widget#get()", "Foo!", "Foo?", 1, false),
        ("Widget#get()", "Foo?!", "Foo?", 1, false),
        ("Widget#peek()", "Foo!", "Foo!", 1, true),
        ("Widget#peek()", "Foo?!", "Foo?!", 2, false),
        ("Widget#take()", "Foo", "Foo!", 1, true),
        ("Widget#take()", "Foo!", "Foo!", 1, true),
        ("Widget#take()", "Foo?", "Foo?!", 2, false),
        ("Widget#take()", "Foo?!", "Foo?!", 2, false),
        ("Widget#both()", "Foo?", "Foo?!", 2, false),
        ("Widget#both()", "Foo!", "Foo?!", 2, false),
        ("Widget#both()", "Foo?!", "Foo?!", 2, false),
    ] {
        assert_eq!(
            result(key, Some(arg)),
            (spelled.to_string(), wire, null),
            "{key} at {arg}"
        );
    }
    // Erased, a type parameter keeps the empties written on it.
    assert_eq!(result("Widget#get()", None).0, "T?");
    assert_eq!(result("Widget#both()", None), ("T?!".to_string(), 2, false));
    // An alias's empties are its type's, where it's written bare too.
    assert_eq!(result("a()", None), ("Foo?".to_string(), 1, false));
    assert_eq!(result("b()", None), ("Foo!".to_string(), 1, true));
    assert_eq!(result("c()", None), ("Foo!".to_string(), 1, true));
    assert_eq!(result("d()", None), ("Foo?!".to_string(), 2, false));
    assert_eq!(result("e()", None), ("Foo?".to_string(), 1, false));

    // An indexed type's empties are under the ones written on it.
    let ir = parse(
        "interface Sizes {\n  get width(): u32;\n  get label(): Foo!;\n  get tag(): Foo?;\n}\n\
         class Foo {}\n\
         enum SizesKind {\n  U32(u32);\n  Foo(Foo);\n}\n\
         class Shape {\n  static read<K in keyof Sizes>(key: K): (Sizes[K] = SizesKind?!)?;\n  \
         static take<K in keyof Sizes>(key: K): (Sizes[K] = SizesKind?!)!;\n}\n",
    );
    let l = Layouts::new(&ir, &p);
    let keys = l.keys.members();
    for (key, at, spelled, wire) in [
        ("Shape.read(K)", "\"label\"", "Foo?", 1),
        ("Shape.take(K)", "\"label\"", "Foo!", 1),
        ("Shape.take(K)", "\"tag\"", "Foo?!", 2),
    ] {
        let s = l.member(member(&keys, key), &[ty(at)]).unwrap();
        let r = &s.results[0];
        assert_eq!(
            (r.repr.ty.as_str(), r.wire.len()),
            (spelled, wire),
            "{key} at {at}"
        );
    }

    // And through an alias of one, written bare too.
    let ir = parse(
        "interface Sizes {\n  get label(): Foo!;\n  get tag(): Foo?;\n}\nclass Foo {}\n\
         type L = Sizes[\"label\"];\ntype LL = L;\ntype G = Sizes[\"tag\"];\n\
         a(): L?;\nb(): L;\nc(): LL?;\nd(): G!;\n",
    );
    let l = Layouts::new(&ir, &p);
    let keys = l.keys.members();
    for (key, wire, null) in [
        ("a()", 1, false),
        ("b()", 1, true),
        ("c()", 1, false),
        ("d()", 2, false),
    ] {
        let s = l.member(member(&keys, key), &[]).unwrap();
        let r = &s.results[0];
        assert_eq!((r.wire.len(), r.repr.js_null), (wire, null), "{key}");
    }
}

/// An alias of a box is a box under `?!` too, and a type argument's
/// empties are read whole.
#[test]
fn aliased_box_and_argument_empties() {
    let ir = parse("class W<T> {}\ntype B = Str;\na(): B?!;\nb(): Str?!;\nc(): W<Str?!>;\n");
    let p = Profile::parse("box-none = unit").unwrap();
    let l = Layouts::new(&ir, &p);
    let keys = l.keys.members();
    let repr = |key: &str| {
        let s = l.member(member(&keys, key), &[]).unwrap();
        s.results[0].repr.clone()
    };
    assert_eq!(repr("a()").kind, repr("b()").kind);
    assert!(matches!(repr("a()").kind, Kind::Host { .. }));
    let Kind::Host {
        of: Host::Class { args, .. },
        ..
    } = repr("c()").kind
    else {
        panic!()
    };
    assert_eq!((&args[0].of, args[0].nullable), (&ArgOf::Box("str"), true));
}

#[test]
fn an_alias_is_transparent_as_a_type_argument() {
    let ir = parse(
        "type Name = str;\ntype Opt<T> = T?;\nclass Box<T> {}\nf(a: Box<Name>, b: Box<str>, c: Box<Opt<Box<Name>>>, d: Box<Box<str>?>);",
    );
    let lin = profile("all-linear");
    let l = Layouts::new(&ir, &lin);
    let keys = l.keys.members();
    let s = l
        .member(
            member(&keys, "f(Box<str>,Box<str>,Box<Box<str>?>,Box<Box<str>?>)"),
            &[],
        )
        .unwrap();
    assert_eq!(s.params[0].repr, s.params[1].repr);
    assert_eq!(s.params[2].repr, s.params[3].repr);
}

/// A type parameter an alias drops isn't in the type: the layout is the
/// one with the alias written out.
#[test]
fn a_type_parameter_an_alias_drops_isnt_erased() {
    let ir =
        parse("type A<T> = arr<str>;\nx<M>(a: A<M?!>, b: arr<str>, f: fn(A<M>), g: fn(arr<str>));");
    let lin = profile("all-linear");
    let l = Layouts::new(&ir, &lin);
    let keys = l.keys.members();
    let s = l
        .member(
            member(&keys, "x(arr<str>,arr<str>,fn(arr<str>),fn(arr<str>))"),
            &[],
        )
        .unwrap();
    assert_eq!(s.params[0].repr, s.params[1].repr);
    assert_eq!(s.params[2].repr, s.params[3].repr);
}

#[test]
fn an_alias_of_a_box_nests_as_its_box() {
    let ir = parse("type List<T> = Arr<T>;\nf(a: List<str>?!, b: Arr<str>?!);");
    for p in ["all-linear", "all-linear\nbox-none = unit"] {
        let p = profile(p);
        let l = Layouts::new(&ir, &p);
        let keys = l.keys.members();
        let s = l
            .member(member(&keys, "f(Arr<str>?!,Arr<str>?!)"), &[])
            .unwrap();
        assert_eq!(s.params[0].repr, s.params[1].repr);
    }
}

#[test]
fn a_mono_argument_names_a_module_declaration() {
    let ir = parse("class Bag<T> { put(v: T); }\nmodule \"m\" { enum E { @js(\"a\") A; } }");
    let lin = profile("all-linear");
    let l = Layouts::new(&ir, &lin);
    let keys = l.keys.members();
    let e = Type::Named(TypeRef {
        path: Path::in_module("m", ["E"]),
        args: Vec::new(),
    });
    let s = l.member(member(&keys, "Bag#put(T)"), &[e]).unwrap();
    assert_eq!(s.params[1].repr.ty, "\"m\".E");
}

#[test]
fn keys_read_erased_and_by_their_literal() {
    let ir = parse(
        r#"
class Event {}
class MessageEvent extends Event {}
interface Record<V> {
  @js(index) at(key: str): V?;
}
interface SocketEvents {
  get message(): MessageEvent;
  get close(): Event;
}
interface Bag {
  get size(): f64;
  get label(): str;
  get inner(): Bag;
}
enum BagValue {
  F64(f64);
  Str(str);
  Bag(Bag);
}
class Target<M: Record<Event> = Record<Event>> {
  on<K in keyof M>(type: K, handler: fn(M[K] = Event));
}
class Store {
  read<K in keyof Bag>(key: K): Bag[K] = BagValue;
  deep<K in keyof Bag>(key: K): Bag[K]["size"] = Any;
  label(): Bag["inner"]["label"];
}
"#,
    );
    let lin = profile("all-linear");
    let l = Layouts::new(&ir, &lin);
    let keys = l.keys.members();
    let lit = |s: &str| Type::Lit(Literal::Str(s.into()));

    // Erased, a key is a string and an index the type it states.
    let on = member(&keys, "Target#on(K,fn(M[K]))");
    let s = l.member(on, &[]).unwrap();
    assert_eq!(s.params[1].repr.ty, "str");
    assert_eq!(s.params[2].repr.ty, "fn(Event)");
    let read = member(&keys, "Store#read(K)");
    assert_eq!(l.member(read, &[]).unwrap().results[0].repr.ty, "BagValue");
    let deep = member(&keys, "Store#deep(K)");
    assert_eq!(l.member(deep, &[]).unwrap().results[0].repr.ty, "Any");
    let label = member(&keys, "Store#label()");
    assert_eq!(l.member(label, &[]).unwrap().results[0].repr.ty, "str");

    // A mono variant's key has no wire value and picks its property.
    let s = l.member(on, &[ty("SocketEvents"), lit("message")]).unwrap();
    assert_eq!(
        s.params[1].repr.kind,
        Kind::Lit(Literal::Str("message".into()))
    );
    assert_eq!(s.params[2].repr.ty, "fn(MessageEvent)");
    assert_eq!(s.core().to_string(), "(externref, i32)");
    // A key left a value reads as the member does erased.
    let s = l.member(on, &[ty("SocketEvents"), Type::Str]).unwrap();
    assert_eq!(s.params[1].repr.ty, "str");
    assert_eq!(s.params[2].repr.ty, "fn(Event)");
    let s = l
        .member(on, &[ty("Record<Event>"), lit("anything")])
        .unwrap();
    assert_eq!(s.params[2].repr.ty, "fn(Event)");
    assert_eq!(
        l.member(read, &[lit("label")]).unwrap().results[0].repr.ty,
        "str"
    );
    assert_eq!(
        l.member(deep, &[lit("inner")]).unwrap().results[0].repr.ty,
        "f64"
    );
    assert_eq!(
        l.keys.member(
            &["Target"],
            true,
            on.member,
            &[ty("SocketEvents"), lit("message")],
            &on.cx
        ),
        r#"Target#on<SocketEvents,"message">(K,fn(M[K]))"#
    );
}

#[test]
fn associated_types_take_their_row() {
    let ir = parse(
        r#"
enum Unit { @js("day") Day; @js("hour") Hour; }
enum DateUnit { @js("day") Day; }
class Plural { new(); }
interface Options<U in (Unit, DateUnit)> {
  type P = match U { Unit => str, DateUnit => Plural };
  get p(): P;
}
"#,
    );
    let lin = profile("all-linear");
    let l = Layouts::new(&ir, &lin);
    let keys = l.keys.members();
    let k = member(&keys, "Options#get:p()");
    // Erased, the first row: the bound's union.
    assert_eq!(l.member(k, &[]).unwrap().results[0].repr.ty, "str");
    let date = Type::Named(TypeRef {
        path: Path::new(["DateUnit"]),
        args: Vec::new(),
    });
    let s = l.member(k, &[date]).unwrap();
    assert_eq!(s.results[0].repr.ty, "Plural");
}

#[test]
fn kotlin_erased_example() {
    let ir = parse("class Map<K, V> { set(key: K, value: V); get(key: K): V?; }");
    let gc = profile("all-gc");
    let l = Layouts::new(&ir, &gc);
    let cx = Context::default();
    assert_eq!(
        l.box_(&ty("(u32, bool)"), &cx).unwrap().core().to_string(),
        "(i32, i32) -> (externref)"
    );
    assert_eq!(
        l.unbox(&ty("(u32, bool)"), &cx).unwrap().core().to_string(),
        "(externref) -> (i32, i32)"
    );
    assert_eq!(sig(&ir, &gc, "Map#set(K,V)"), "(externref, anyref, anyref)");
    assert_eq!(
        sig(&ir, &gc, "Map#get(K)"),
        "(externref, anyref) -> (anyref)"
    );
}

#[test]
fn end_to_end_example() {
    let ir = parse(
        r#"
enum FetchError extends err {
  @js(instance = DOMException[name = "AbortError"]) Aborted(Str);
}
class Request {
  get url(): str;
}
class Response {
  new(body: str);
}
interface RequestInit {}
class Env {}
class ExecutionContext {}
@js(
  let c = AbortController.new(),
  args = (input, init? { signal = c.signal }),
  cancel = c.abort,
)
fetch(input: Request, init: RequestInit?): future<Response, FetchError>;
export namespace default {
  fetch(request: Request, env: Env, ctx: ExecutionContext): future<Response>;
}
"#,
    );
    let lin = profile("all-linear");
    let gc = profile("all-gc");
    assert_eq!(
        sig(&ir, &lin, "Request#get:url()"),
        "(externref) -> (i32, i32)"
    );
    assert_eq!(
        sig(&ir, &gc, "Request#get:url()"),
        "(externref) -> ((ref (array (mut i16))))"
    );
    assert_eq!(
        sig(&ir, &lin, "Response.new(str)"),
        "(i32, i32) -> (externref)"
    );
    assert_eq!(
        sig(&ir, &gc, "Response.new(str)"),
        "((ref (array (mut i16)))) -> (externref)"
    );
    for p in [&lin, &gc] {
        assert_eq!(
            sig(&ir, p, "fetch(Request,RequestInit?)"),
            "(externref, externref) -> (externref)"
        );
        assert_eq!(
            sig(&ir, p, "default.fetch(Request,Env,ExecutionContext)"),
            "(externref, externref, externref) -> (externref)"
        );
        let l = Layouts::new(&ir, p);
        let cx = Context::default();
        assert_eq!(
            l.future_get(&Type::named(["Response"]), &Path::new(["FetchError"]), &cx)
                .unwrap()
                .core()
                .to_string(),
            "(externref) -> (i32, externref)"
        );
        let e = l.future_error(&Path::new(["FetchError"]), &cx).unwrap();
        assert_eq!(e.core().to_string(), "(externref) -> (i32, externref)");
        let Kind::Enum { layout, .. } = &e.results[0].repr.kind else {
            panic!()
        };
        let arms: Vec<(&str, i64)> = layout
            .arms
            .iter()
            .map(|a| (a.name.as_str(), a.index))
            .collect();
        assert_eq!(arms, [("TypeError", 1), ("Error", -1), ("Aborted", 2)]);
    }
}

#[test]
fn protocol_operations() {
    let ir = parse("class C {}");
    let lin = profile("all-linear");
    let m64 = profile("all-linear\nmemory = 64");
    let gc = profile("all-gc");
    let op = |p: &Profile, m: Option<&str>, n: &str| {
        Layouts::new(&ir, p)
            .fixed_op(m, n)
            .map(|f| f.to_string())
            .unwrap_or_else(|| "none".into())
    };
    assert_eq!(
        op(&lin, None, "tw:realloc"),
        "(i32, i32, i32, i32) -> (i32)"
    );
    assert_eq!(
        op(&m64, None, "tw:realloc"),
        "(i64, i64, i64, i64) -> (i64)"
    );
    assert_eq!(op(&m64, None, "tw:free"), "(i64, i64, i64)");
    assert_eq!(op(&gc, None, "tw:realloc"), "none");
    assert_eq!(op(&m64, Some("tw:table"), "alloc"), "(i32) -> (i32)");
    assert_eq!(op(&m64, Some("tw:table"), "free"), "(i32, i32)");
    assert_eq!(op(&m64, None, "tw:table/alloc"), "none");
    assert_eq!(op(&lin, None, "tw:loop/tick"), "(i32, i32) -> (i32)");
    assert_eq!(op(&lin, None, "tw:loop/next_sleep"), "(i32) -> (i64)");
    assert_eq!(op(&lin, Some("tw:future"), "state"), "(externref) -> (i32)");
    assert_eq!(op(&lin, Some("tw:future"), "cancel"), "(externref)");
    assert_eq!(
        op(&lin, Some("tw:future"), "add_listener"),
        "(externref, i32)"
    );
    assert_eq!(
        op(&lin, Some("tw:future"), "remove_listener"),
        "(externref, i32)"
    );
    let host = profile("all-host");
    for (p, states, listen) in [
        (&lin, "(i32, i32) -> (i32, i32)", "(i32, i32, i32)"),
        (
            &gc,
            "((ref (array (mut externref)))) -> ((ref (array (mut i8))))",
            "((ref (array (mut externref))), i32)",
        ),
        (&host, "(externref) -> (externref)", "(externref, i32)"),
    ] {
        let l = Layouts::new(&ir, p);
        assert_eq!(l.future_states().unwrap().core().to_string(), states);
        assert_eq!(l.future_listener_list().unwrap().core().to_string(), listen);
    }
    assert_eq!(
        op(&lin, Some("tw:future"), "new"),
        "() -> (externref, externref)"
    );
    assert_eq!(op(&lin, Some("tw:instanceof"), "C"), "(externref) -> (i32)");
    assert_eq!(op(&lin, Some("tw:arr"), "len"), "(externref) -> (i32)");
    let l = Layouts::new(&ir, &lin);
    assert_eq!(
        l.terminated(),
        Global {
            ty: ValType::I32,
            mutable: false
        }
    );
    assert_eq!(
        Layouts::new(&ir, &m64).terminated(),
        Global {
            ty: ValType::I64,
            mutable: false
        }
    );
    assert_eq!(
        Layouts::new(&ir, &gc).terminated(),
        Global {
            ty: ValType::I32,
            mutable: true
        }
    );
    assert_eq!(l.handle_op().unwrap().to_string(), "(i32)");
    assert_eq!(
        Layouts::new(&ir, &gc).handle_op().unwrap().to_string(),
        "(anyref)"
    );
    assert_eq!(
        l.arr_get(&ty("str"), &Context::default())
            .unwrap()
            .core()
            .to_string(),
        "(externref, i32) -> (i32, i32)"
    );
    assert_eq!(
        l.future_resolve(&Type::Unit, &Context::default())
            .unwrap()
            .core()
            .to_string(),
        "(externref)"
    );
}

#[test]
fn invalid_layouts() {
    let ir = parse("enum Rec { A(arr<Rec>); }\nenum Bad { A = 0; }");
    let lin = profile("all-linear");
    let l = Layouts::new(&ir, &lin);
    let cx = Context::default();
    let err = |l: &Layouts, t: &str| l.repr(&ty(t), &cx, Flow::ToJs).unwrap_err().to_string();
    assert!(err(&l, "Rec").contains("recursive"));
    assert!(err(&l, "Bad").contains("isn't from 1"));
    assert!(err(&l, "bool[]").contains("typed-array"));
    assert!(err(&l, "Missing").contains("names nothing"));
    for p in ["all-linear", "all-gc", "all-host"] {
        let p = profile(p);
        let l = Layouts::new(&ir, &p);
        assert!(l
            .elem(&l.repr(&ty("*u8[]"), &cx, Flow::ToJs).unwrap())
            .is_err());
    }
}

/// A view is `(ptr, len)` into a memory when there is one, and otherwise
/// the `vec` carrier's `T[]` (§11).
#[test]
fn views_per_profile() {
    let ir = parse("");
    let views = ["*u8[]", "*mut u8[]", "*u8[]?", "*mut u8[]?", "*buffer"];
    let wire = |p: &str, t: &str| wire_of(&ir, &profile(p), t, Flow::ToJs);
    for t in views {
        assert_eq!(wire("all-linear", t), "(i32, i32)", "{t}");
        assert_eq!(wire("all-linear\nmemory = 64", t), "(i64, i64)", "{t}");
        // A memory beside GC sequences.
        assert_eq!(wire("all-gc\nmemory = 32", t), "(i32, i32)", "{t}");
        assert_eq!(wire("all-host", t), "(externref)", "{t}");
    }
    for t in ["*u8[]", "*mut u8[]", "*buffer"] {
        assert_eq!(wire("all-gc", t), "((ref (array (mut i8))))", "{t}");
    }
    for t in ["*u8[]?", "*mut u8[]?"] {
        assert_eq!(wire("all-gc", t), "((ref null (array (mut i8))))", "{t}");
    }
    let kind = |p: &str, t: &str| {
        let p = profile(p);
        let l = Layouts::new(&ir, &p);
        l.repr(&ty(t), &Context::default(), Flow::ToJs)
            .unwrap()
            .kind
    };
    assert_eq!(
        kind("all-linear", "*mut u8[]?"),
        Kind::View {
            elem: Scalar::U8,
            mutable: true,
            nullable: true,
            lend: Lend::Memory,
        }
    );
    // A view is a view under every profile, lent as the profile allows.
    for (t, mutable) in [("*u8[]", false), ("*mut u8[]", true), ("*buffer", false)] {
        for (p, lend) in [
            ("all-gc\nmemory = 32", Lend::Memory),
            ("all-gc", Lend::Gc),
            ("all-host", Lend::Host),
        ] {
            assert_eq!(
                kind(p, t),
                Kind::View {
                    elem: Scalar::U8,
                    mutable,
                    nullable: false,
                    lend,
                },
                "{p} {t}"
            );
        }
    }
    assert!(matches!(kind("all-host", "u8[]"), Kind::Vec { .. }));
}

// The golden rendering.

struct Example {
    /// The enclosing IR.md heading, which keeps the goldens stable when the
    /// spec's lines move.
    at: String,
    src: String,
}

fn examples() -> Vec<Example> {
    let spec =
        std::fs::read_to_string(FsPath::new(env!("CARGO_MANIFEST_DIR")).join("../IR.md")).unwrap();
    let mut out = Vec::new();
    let mut open: Option<Example> = None;
    let mut heading = String::new();
    for line in spec.lines() {
        let fence = line.trim_start().strip_prefix("```").map(str::trim);
        match (&mut open, fence) {
            (None, Some(info)) => {
                let mut words = info.split_whitespace();
                if words.next() == Some("ts") && !words.any(|w| w == "invalid") {
                    open = Some(Example {
                        at: heading.clone(),
                        src: String::new(),
                    });
                }
            }
            (None, None) if line.starts_with("## ") || line.starts_with("### ") => {
                heading = line.trim_start_matches('#').trim().to_string();
            }
            (Some(_), Some(_)) => out.push(open.take().unwrap()),
            (Some(e), None) => {
                e.src.push_str(line);
                e.src.push('\n');
            }
            (None, None) => {}
        }
    }
    out
}

/// Declares every class an example uses but leaves out, so the rest of it
/// lays out. A name used as an error type is declared as an enum.
fn complete(src: &str, p: &Profile) -> Ir {
    let mut added: Vec<(String, bool)> = Vec::new();
    loop {
        let mut full = src.to_string();
        for (name, is_enum) in &added {
            if *is_enum {
                full.push_str(&format!("enum {name} extends err {{}}\n"));
            } else {
                full.push_str(&format!("class {name} {{}}\n"));
            }
        }
        let ir = parse(&full);
        let l = Layouts::new(&ir, p);
        let mut errors: Vec<Error> = l
            .keys
            .members()
            .iter()
            .filter_map(|k| l.member(k, &[]).err())
            .collect();
        let mut declared = Vec::new();
        enums(&ir.items, &Context::default(), &mut declared);
        for (name, cx) in declared {
            if let Err(e) = l.repr(&Type::named([name]), &cx, Flow::ToLang) {
                errors.push(e);
            }
        }
        let mut changed = false;
        for e in errors {
            match e {
                Error::Unknown(name) if text_is_ident(&name) => {
                    added.push((name, false));
                    changed = true;
                    break;
                }
                Error::Invalid(m) => {
                    if let Some(a) = added
                        .iter_mut()
                        .find(|(n, is_enum)| !is_enum && m == format!("`{n}` isn't an enum"))
                    {
                        a.1 = true;
                        changed = true;
                        break;
                    }
                }
                _ => {}
            }
        }
        if !changed {
            return ir;
        }
    }
}

/// Every declared enum, with the context it's declared in.
fn enums<'a>(items: &'a [Decl], cx: &Context<'a>, out: &mut Vec<(&'a str, Context<'a>)>) {
    for d in items {
        match d {
            Decl::Enum(e) => out.push((&e.name, cx.clone())),
            Decl::Namespace(n) => {
                let mut inner = cx.clone();
                inner.namespace.push(&n.name);
                enums(&n.items, &inner, out);
            }
            Decl::Module(m) => {
                let inner = Context {
                    module: Some(&m.spec),
                    ..Context::default()
                };
                enums(&m.items, &inner, out);
            }
            _ => {}
        }
    }
}

fn text_is_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}

#[derive(Default)]
struct Seen {
    out: String,
    arrays: BTreeSet<String>,
    enums: BTreeSet<String>,
    fns: BTreeSet<String>,
    futures: BTreeSet<String>,
}

fn walk(l: &Layouts, r: &Repr, seen: &mut Seen) {
    match &r.kind {
        Kind::Array { elem, carrier, .. } => {
            walk(l, elem, seen);
            if seen.arrays.insert(r.ty.clone()) {
                let line = match carrier {
                    ts_gen_abi::profile::Carrier::Linear => {
                        let e = l.elem(elem).unwrap();
                        let fields: Vec<String> = e
                            .fields
                            .iter()
                            .map(|f| format!("{}@{}", field(&f.kind), f.offset))
                            .collect();
                        let refs: Vec<String> = e.refs.iter().map(ToString::to_string).collect();
                        format!(
                            "memory {} align {} [{}] table [{}]",
                            e.size,
                            e.align,
                            fields.join(" "),
                            refs.join(" ")
                        )
                    }
                    ts_gen_abi::profile::Carrier::Gc => {
                        format!("gc {}", l.gc_elem(elem).unwrap())
                    }
                    ts_gen_abi::profile::Carrier::Host => "host externref".into(),
                };
                let _ = writeln!(seen.out, "  elem {}: {line}", r.ty);
            }
        }
        Kind::Tuple { elems, .. } => elems.iter().for_each(|e| walk(l, e, seen)),
        Kind::Enum { layout, .. } => {
            for a in &layout.arms {
                a.payload.iter().for_each(|p| walk(l, p, seen));
            }
            if seen.enums.insert(layout.path.clone()) {
                let shape = match &layout.shape {
                    Shape::Index => "index".to_string(),
                    Shape::Carrier(c) => format!("carrier {}", c.name()),
                    Shape::Payload { slots } => {
                        let s: Vec<String> = slots.iter().map(ToString::to_string).collect();
                        format!("slots ({})", s.join(", "))
                    }
                };
                let arms: Vec<String> = layout
                    .arms
                    .iter()
                    .map(|a| {
                        if a.slots.is_empty() {
                            format!("{}={}", a.name, a.index)
                        } else {
                            let s: Vec<String> = a.slots.iter().map(ToString::to_string).collect();
                            format!("{}={}[{}]", a.name, a.index, s.join(","))
                        }
                    })
                    .collect();
                let _ = writeln!(
                    seen.out,
                    "  enum {}: {shape}; {}",
                    layout.path,
                    arms.join(" ")
                );
            }
        }
        Kind::Host { of, .. } => match of {
            Host::Box(inner) => walk(l, inner, seen),
            Host::Future { value, error } => {
                walk(l, value, seen);
                let e = Repr {
                    ty: error.path.clone(),
                    erased: None,
                    kind: Kind::Enum {
                        layout: error.clone(),
                        nullable: false,
                    },
                    js_null: false,
                };
                walk(l, &e, seen);
                if seen.futures.insert(r.ty.clone()) {
                    let _ = writeln!(
                        seen.out,
                        "  future {}: take {} error {}",
                        r.ty,
                        fmt_wire(&l.wire(value).unwrap()),
                        fmt_wire(&l.wire(&e).unwrap())
                    );
                }
            }
            _ => {}
        },
        Kind::Fn { sig, provided, .. } => {
            sig.params.iter().for_each(|p| walk(l, p, seen));
            walk(l, &sig.result, seen);
            let op = if provided.is_some() {
                "trampoline"
            } else {
                "call"
            };
            if seen.fns.insert(format!("{op} {}", r.fn_name())) {
                let s = l.fn_op(r).unwrap();
                let _ = writeln!(seen.out, "  {op} {}: {}", r.fn_name(), s.core());
            }
        }
        _ => {}
    }
}

fn fmt_wire(w: &[ValType]) -> String {
    let w: Vec<String> = w.iter().map(ToString::to_string).collect();
    format!("({})", w.join(", "))
}

fn field(k: &FieldKind) -> String {
    match k {
        FieldKind::Scalar(s) => s.name().into(),
        FieldKind::Present => "present".into(),
        FieldKind::Arm => "arm".into(),
        FieldKind::Slot(v) => format!("slot:{v}"),
        FieldKind::Ptr => "ptr".into(),
        FieldKind::Len => "len".into(),
        FieldKind::Base => "base".into(),
        FieldKind::Handle => "handle".into(),
    }
}

/// What the spec examples leave out: every type form, in both flows.
const FIXTURE: &str = r#"
class Event {}
class Request {}
export class Counter {
  new();
}
enum Method {
  @js("GET") Get;
  @js("POST") Post;
  Latest = .Post;
}
enum Flags: u8 {
  Read = 1;
  Write = 2;
}
enum Body {
  Text(str);
  Bytes(u8[]);
  Stream(Request);
}
enum Value {
  Num(f64);
  Flag(bool);
  Pair(u32, Request);
  @fallback Other(Any);
}
class Fixture<T> {
  scalars(a: bool, b: i8, c: u16, d: i53, e: u64, f: f16, g: f64): u32;
  nullables(a: bool?, b: u8?, c: i53?, d: u32?, e: f32?, f: Method?, g: Flags?, h: Body?): str?;
  sequences(a: u8[], b: *mut f32[], c: i64[]?, d: arr<u8>, e: arr<str>?, f: arr<Request>): arr<(u32, str)>;
  nested(a: arr<arr<(u32, str)>>, b: arr<Body>, c: arr<(Flags?, Method, f64?)>, d: arr<Counter>, e: arr<fn(Event)>, f: arr<Value>);
  boxes(a: Str, b: U32, c: Vec<u8>, d: Arr<str>, e: Tuple<str, u16>, f: Any?): Arr<Request>;
  callbacks(a: fn(Event, u32) -> str, b: fn(str?) -> Body throws err): fn(Request) -> u32;
  handles(a: Counter, b: Counter?): arr<Counter>;
  erased(a: T, b: T?, c: arr<T>): fn(T) -> T;
  undef(a: str?!): Request?!;
  view(a: *u8[], b: *mut f64[], c: *u8[]?, d: *mut f64[]?, e: *buffer);
}
export takeCallback(cb: fn(Event)): fn(u32) -> str;
"#;

fn render(p: &Profile) -> String {
    let mut out = String::new();
    let mut all = examples();
    all.push(Example {
        at: "fixture".into(),
        src: FIXTURE.into(),
    });
    for e in all {
        let ir = complete(&e.src, p);
        let l = Layouts::new(&ir, p);
        let _ = writeln!(out, "## {}", e.at);
        let mut seen = Seen::default();
        for k in l.keys.members() {
            let role = match &k.role {
                Role::Import(m) => format!("import {m}"),
                Role::Export => "export".into(),
            };
            match l.member(&k, &[]) {
                Ok(s) => {
                    let throws = s
                        .throws
                        .as_ref()
                        .map(|t| format!(" throws {}", t.path))
                        .unwrap_or_default();
                    let _ = writeln!(seen.out, "{role} {}: {}{throws}", k.key, s.core());
                    for pos in s.params.iter().chain(&s.results) {
                        walk(&l, &pos.repr, &mut seen);
                    }
                    if let Some(t) = &s.throws {
                        let e = Repr {
                            ty: t.path.clone(),
                            erased: None,
                            kind: Kind::Enum {
                                layout: t.clone(),
                                nullable: false,
                            },
                            js_null: false,
                        };
                        walk(&l, &e, &mut seen);
                    }
                }
                Err(err) => {
                    let _ = writeln!(seen.out, "{role} {}: error: {err}", k.key);
                }
            }
        }
        let mut declared = Vec::new();
        enums(&ir.items, &Context::default(), &mut declared);
        for (name, cx) in declared {
            match l.repr(&Type::named([name]), &cx, Flow::ToLang) {
                Ok(r) => {
                    let _ = writeln!(
                        seen.out,
                        "enum {}: {}",
                        r.ty,
                        fmt_wire(&l.wire(&r).unwrap())
                    );
                    walk(&l, &r, &mut seen);
                }
                Err(err) => {
                    let _ = writeln!(seen.out, "enum {name}: error: {err}");
                }
            }
        }
        out.push_str(&seen.out);
        out.push('\n');
    }
    out
}

#[test]
fn golden_spec_layouts() {
    let dir = FsPath::new(env!("CARGO_MANIFEST_DIR")).join("tests/layout");
    let bless = std::env::var_os("BLESS").is_some();
    let mut failures = Vec::new();
    for (name, src) in PROFILES {
        let p = profile(src);
        let mut got = format!("# profile: {}\n\n", src.replace('\n', ", "));
        got.push_str(&render(&p));
        let path = dir.join(format!("{name}.txt"));
        if bless {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, &got).unwrap();
            continue;
        }
        let want = std::fs::read_to_string(&path).unwrap_or_default();
        if want != got {
            failures.push(format!(
                "{} differs (rerun with BLESS=1 to update):\n{got}",
                path.display()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn unboxing_a_handle_or_function_recovers_the_handle() {
    let ir = parse("export class Counter { new(); }");
    let cx = Context::default();
    for (p, h) in [("all-linear", "i32"), ("all-gc", "anyref")] {
        let prof = profile(p);
        let l = Layouts::new(&ir, &prof);
        for t in ["Counter", "fn(u32)->str", "fn(u32)?"] {
            assert_eq!(
                l.unbox(&ty(t), &cx).unwrap().core().to_string(),
                format!("(externref) -> ({h})"),
                "{p} {t}"
            );
            assert_eq!(
                l.box_(&ty(t), &cx).unwrap().core().to_string(),
                format!("({h}) -> (externref)"),
                "{p} {t}"
            );
        }
    }
}

#[test]
fn a_buffer_crosses_as_its_bytes() {
    let ir = parse("");
    let p = Profile::all_linear();
    for flow in [Flow::ToJs, Flow::ToLang] {
        assert_eq!(
            wire_of(&ir, &p, "buffer", flow),
            wire_of(&ir, &p, "u8[]", flow)
        );
        assert_eq!(
            wire_of(&ir, &p, "buffer?", flow),
            wire_of(&ir, &p, "u8[]?", flow)
        );
    }
    assert_eq!(
        wire_of(&ir, &p, "*buffer", Flow::ToJs),
        wire_of(&ir, &p, "*u8[]", Flow::ToJs)
    );
}

/// `throws = status` (§15): an import's results lead with the `i32` status,
/// references nullable, and under `results = single` everything after it
/// spills.
#[test]
fn status_results() {
    let ir = parse("class C { f(): (u32, C); g(): C; }");
    let ft = |p: &str, key: &str| {
        let p = profile(p);
        let l = Layouts::new(&ir, &p);
        let keys = ts_gen_abi::key::Keys::new(&ir);
        let k = keys.members().into_iter().find(|k| k.key == key).unwrap();
        let core = l.status(&l.member(&k, &[]).unwrap().core());
        let lang = l.lang_core(&core).unwrap();
        let spill: Vec<String> = lang.spill.iter().map(|v| v.to_string()).collect();
        format!("{} [{}]", lang.ty, spill.join(", "))
    };
    let status = "all-host\nthrows = status";
    let single = "all-host\nthrows = status\nresults = single";
    assert_eq!(ft("all-host", "C#g()"), "(externref) -> (externref) []");
    assert_eq!(ft(status, "C#g()"), "(externref) -> (i32, externref) []");
    assert_eq!(
        ft(status, "C#f()"),
        "(externref) -> (i32, i32, externref) []"
    );
    assert_eq!(ft(single, "C#f()"), "(externref) -> (i32) [i32, externref]");
    assert!(ts_gen_abi::protocol::reports_status(
        ts_gen_abi::protocol::UNBOX,
        "u32"
    ));
    // An unchecked unbox still converts, which can run a `valueOf`.
    assert!(ts_gen_abi::protocol::reports_status(
        ts_gen_abi::protocol::UNBOX_UNCHECKED,
        "u32"
    ));
    assert!(ts_gen_abi::protocol::reports_status(
        ts_gen_abi::protocol::ARR,
        "len"
    ));
    assert!(!ts_gen_abi::protocol::reports_status(
        ts_gen_abi::protocol::BOX,
        "u32"
    ));
    assert!(ts_gen_abi::protocol::reports_status(
        ts_gen_abi::protocol::FUTURE,
        "get<u32>"
    ));
    assert!(!ts_gen_abi::protocol::reports_status(
        ts_gen_abi::protocol::FUTURE,
        "state"
    ));
}

/// A lib's members and the inside of its declarations are laid out against
/// the lib's own declarations (§5), under an IR that declares their names
/// too: std's `enum Kind` in `Date#kind()`, not the IR's `class Kind`.
#[test]
fn a_libs_layouts_are_the_libs() {
    let lib = parse(
        "ir 1;\nlib std;\n\nenum Kind { @js(\"a\") A; @js(\"b\") B; }\n\n\
         enum Pick { K(Kind); S(str); }\n\ntype Kinds = arr<Kind>;\n\n\
         class Date {\n  kind(): Kind;\n  of(k: Kind?): Date;\n  all(): Kinds;\n  pick(): Pick;\n}\n",
    );
    let ir = parse(
        "ir 1;\nwith std;\n\nclass Kind {}\n\nclass Date {}\n\ntype Kinds = f64;\n\n\
         f(k: Kind): Kind;\n\ng(p: Pick): Kinds;\n",
    );
    let p = profile("all-linear");
    let alone = Layouts::new(&lib, &p);
    let alone: Vec<(String, String)> = alone
        .keys
        .members()
        .iter()
        .map(|k| {
            (
                k.key.clone(),
                alone.member(k, &[]).unwrap().core().to_string(),
            )
        })
        .collect();
    let l = Layouts::with_libs(&ir, &[&lib], &p);
    let with: Vec<(String, String)> = l
        .keys
        .lib_members()
        .iter()
        .map(|k| (k.key.clone(), l.member(k, &[]).unwrap().core().to_string()))
        .collect();
    assert_eq!(with, alone);
    let of = |key: &str| {
        let (_, sig) = with.iter().find(|(k, _)| k == key).unwrap();
        sig.as_str()
    };
    assert_eq!(of("Date#kind()"), "(externref) -> (i32)");
    assert_eq!(of("Date#of(Kind?)"), "(externref, i32) -> (externref)");
    // The IR's own paths name the IR's declarations, and a lib's enum the
    // IR names keeps the lib's payload: `K(Kind)` is an `i32`.
    let keys = l.keys.members();
    let own = |key: &str| l.member(member(&keys, key), &[]).unwrap();
    assert_eq!(
        own("f(Kind)").core().to_string(),
        "(externref) -> (externref)"
    );
    let g = own("g(Pick)");
    let Kind::Enum { layout, .. } = &g.params[0].repr.kind else {
        panic!("{:?}", g.params[0].repr.kind)
    };
    assert!(
        matches!(&layout.arms[0].payload[0].kind, Kind::Enum { layout, .. } if layout.path == "Kind"),
        "{:?}",
        layout.arms[0].payload[0].kind
    );
    assert_eq!(g.results[0].repr.ty, "f64");
}
