//! Unions (IR.md §8): a union reads as the enum the producer declares for
//! its arms, with that enum's names, indices, tests, layout and lowered
//! JSON.
//!
//! `union` parameters (IR.md §7): the flag round-trips, validation keeps
//! it to payload enums on import parameters whose arms each derive a key
//! of their own, and each arm derives a variant key making the same JS
//! call.

use ts_gen_abi::enums;
use ts_gen_abi::ir::*;
use ts_gen_abi::json::{self, Json};
use ts_gen_abi::key::Keys;
use ts_gen_abi::layout::{EnumLayout, Flow, Kind, Layouts, Origin, Repr, Shape};
use ts_gen_abi::naming;
use ts_gen_abi::profile::Profile;
use ts_gen_abi::resolve::{Context, Symbols};
use ts_gen_abi::text;
use ts_gen_abi::union;
use ts_gen_abi::validate;

fn parse(src: &str) -> Ir {
    let src = format!("ir 1;\n{src}");
    text::parse(&src).unwrap_or_else(|e| panic!("{e}\n{src}"))
}

fn errors(src: &str) -> Vec<String> {
    match validate::validate(&parse(src)) {
        Ok(()) => Vec::new(),
        Err(es) => es.iter().map(|e| e.to_string()).collect(),
    }
}

const ENUMS: &str = "class Stream {}
enum Body { Text(str); Num(f64); Stream(Stream); }
enum Id { Name(str); Num(u32); }
";

#[test]
fn round_trips() {
    let src = format!(
        "ir 1;\n{ENUMS}class C {{\n  f(a: union Body, b: union Id?, c: union Id!, d: union Id?!, union: str): u32;\n}}\n"
    );
    let ir = text::parse(&src).unwrap();
    let m = match &ir.items[3] {
        Decl::Class(c) => &c.members[0],
        _ => unreachable!(),
    };
    let flags: Vec<bool> = m.params.iter().map(|p| p.union).collect();
    assert_eq!(flags, [true, true, true, true, false]);
    let printed = text::print(&ir);
    assert!(
        printed.contains(
            "f(a: union Body, b: union Id?, c: union Id!, d: union Id?!, union: str): u32;"
        ),
        "{printed}"
    );
    assert_eq!(text::print(&text::parse(&printed).unwrap()), printed);
}

#[test]
fn variants() {
    let ir = parse(&format!(
        "{ENUMS}class C {{\n  f(a: union Id, n: u32, b: union Id?): u32;\n  set v(x: union Body);\n}}\n"
    ));
    let keys = Keys::new(&ir);
    let all = |name: &str| {
        let k = keys
            .members()
            .into_iter()
            .find(|k| k.key.contains(name))
            .unwrap();
        union::variants(&keys, &k)
            .into_iter()
            .map(|(k, _)| k)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        all("#f("),
        [
            "C#f(str,u32,Id?)",
            "C#f(u32,u32,Id?)",
            "C#f(Id,u32,str?)",
            "C#f(str,u32,str?)",
            "C#f(u32,u32,str?)",
            "C#f(Id,u32,u32?)",
            "C#f(str,u32,u32?)",
            "C#f(u32,u32,u32?)",
        ]
    );
    assert_eq!(
        all("set:v"),
        ["C#set:v(str)", "C#set:v(f64)", "C#set:v(Stream)"]
    );
}

#[test]
fn a_union_derives_a_variant_per_value_arm() {
    let ir = parse(
        "class Stream {}
type BodyInit = str | u8[] | Stream;
type Like = Stream | str;
type Open = \"a\" | \"b\" | Str;
type M = Stream?;
class R {
  new(body: union BodyInit?);
  static error(reason: union str | Stream): R;
  until(other: union Like | f64);
  open(x: union Open);
  maybe(x: union M | str);
  both(x: union (M | str)!);
}
",
    );
    let keys = Keys::new(&ir);
    let all = |key: &str| {
        let k = keys.members().into_iter().find(|k| k.key == key);
        let k = k.unwrap_or_else(|| panic!("no member {key}"));
        union::variants(&keys, &k)
            .into_iter()
            .map(|(k, _)| k)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        all("R.new((str|u8[]|Stream)?)"),
        ["R.new(str?)", "R.new(u8[]?)", "R.new(Stream?)"]
    );
    assert_eq!(
        all("R.error(str|Stream)"),
        ["R.error(str)", "R.error(Stream)"]
    );
    // A nested union is the one type it is, whole.
    assert_eq!(
        all("R#until((Stream|str)|f64)"),
        ["R#until(Stream|str)", "R#until(f64)"]
    );
    // A literal arm derives none: it's written through the union.
    assert_eq!(all("R#open(\"a\"|\"b\"|Str)"), ["R#open(Str)"]);
    // The union's empties are each variant's, an arm's among them.
    assert_eq!(
        all("R#maybe((Stream|str)?)"),
        ["R#maybe(Stream?)", "R#maybe(str?)"]
    );
    assert_eq!(
        all("R#both((Stream|str)?!)"),
        ["R#both(Stream?!)", "R#both(str?!)"]
    );
    assert_eq!(
        errors(&text::print(&ir)["ir 1;\n".len()..]),
        Vec::<String>::new()
    );
}

#[test]
fn invalid() {
    let cases = [
        (
            "class C { f(x: union str); }",
            "`x`: `union` takes a union with a value arm, or a payload enum",
        ),
        (
            "class C { f(x: union \"a\" | \"b\"); }",
            "`x`: a union of literals alone is passed as a value",
        ),
        (
            "type L = \"a\" | \"b\";\nclass C { f(x: union L?); }",
            "`x`: a union of literals alone is passed as a value",
        ),
        (
            "class C { f(x: union 200 | 404); }",
            "`x`: a union of literals alone is passed as a value",
        ),
        (
            "enum M { A; B; }\nclass C { f(x: union M); }",
            "`M` has no payload arm; a literal-only enum is passed as a value",
        ),
        (
            "enum Id { Name(str); Num(u32); }\nexport class C { f(x: union Id); }",
            "`union` applies to an import's parameter; `x` comes from JS",
        ),
        (
            "enum Id { Name(str); Num(u32); }\nclass C {\n  f(x: union Id);\n  @js(name = \"g\") f(x: str);\n}",
            "`C#f(str)` is an arm variant of `C#f(Id)`'s `union`, but a different JS call",
        ),
    ];
    for (src, want) in cases {
        let es = errors(src);
        assert!(es.iter().any(|e| e.contains(want)), "{src}\n{es:?}");
    }
    // A real overload making the same call is a valid stand-in.
    assert_eq!(
        errors("enum Id { Name(str); Num(u32); }\nclass C {\n  f(x: union Id);\n  f(y: str);\n}"),
        Vec::<String>::new()
    );
    // An object constructor's call is its fill, whatever its parameters'
    // names.
    let ctors = |real: &str| {
        errors(&format!(
            "enum Id {{ Name(str); Num(u32); }}\ninterface I {{\n  @js(object = {{ id = x }}) new(x: union Id);\n  @js(object = {{ {real} = y }}) new(y: str);\n  get id(): Id;\n  get was(): Id;\n}}"
        ))
    };
    assert_eq!(ctors("id"), Vec::<String>::new());
    let es = ctors("was");
    let want = "`I.new(str)` is an arm variant of `I.new(Id)`'s `union`, but a different JS call";
    assert!(es.iter().any(|e| e.contains(want)), "{es:?}");
}

#[test]
fn arms_derive_distinct_keys() {
    let cases = [
        (
            "enum P { A(str); B(str); }\nclass C { f(x: union P); }",
            "`x`: `P`'s arms `A` and `B` both derive `str`",
        ),
        (
            "enum P { A(str, u32); B(str, u32); }\nclass C { f(x: union P); }",
            "`P`'s arms `A` and `B` both derive `(str,u32)`",
        ),
        // A base's arms are the enum's too.
        (
            "enum Id { Name(str); Num(u32); }\nenum P extends Id { Text(str); }\nclass C { f(x: union P?); }",
            "`P`'s arms `Name` and `Text` both derive `str?`",
        ),
        // One class, however each arm's enum names it.
        (
            "namespace ns {\n  class K {}\n  enum Q { A(K); }\n}\nenum P extends ns.Q { B(ns.K); }\nclass C { set v(x: union P); }",
            "`P`'s arms `A` and `B` both derive `ns.K`",
        ),
        (
            "enum P { A(Any); @fallback Other(Any); }\nclass C { f(x: union P); }",
            "`P`'s arms `A` and `Other` both derive `Any`",
        ),
        // A key spells an alias as its type, and a `?` once.
        (
            "type Text = str;\nenum P { A(Text); B(str); }\nclass C { f(x: union P); }",
            "`P`'s arms `A` and `B` both derive `str`",
        ),
        (
            "type Pair<T> = (T, u32);\nenum P { A(Pair<str>); B(str, u32); }\nclass C { f(x: union P); }",
            "`P`'s arms `A` and `B` both derive `(str,u32)`",
        ),
        (
            "enum P { A(str); B(str?); }\nclass C { f(x: union P?); }",
            "`x`: `P`'s arms `A` and `B` both derive `str?`",
        ),
        // A `buffer` arm also derives each class it's one of.
        (
            "class ArrayBuffer {}\nenum P { A(buffer); B(ArrayBuffer); }\nclass C { f(x: union P); }",
            "`x`: `P`'s arms `A` and `B` both derive `ArrayBuffer`",
        ),
        // A union's arms, as an enum's.
        (
            "type Text = str;\nclass C { f(x: union (str | Text)?); }",
            "`x`: `(str|str)?`'s arms `Str` and `Text` both derive `str?`",
        ),
        (
            "class ArrayBuffer {}\nclass C { f(x: union buffer | ArrayBuffer); }",
            "`x`: `buffer|ArrayBuffer`'s arms `Buffer` and `ArrayBuffer` both derive `ArrayBuffer`",
        ),
        (
            "class C { f(x: union \"a\" | Str | Str); }",
            "`x`: `\"a\"|Str|Str`'s arms `Str` and `Other` both derive `Str`",
        ),
    ];
    for (src, want) in cases {
        let es = errors(src);
        assert!(es.iter().any(|e| e.contains(want)), "{src}\n{es:?}");
    }
    // The same two arms under a parameter that isn't optional.
    assert_eq!(
        errors("enum P { A(str); B(str?); }\nclass C { f(x: union P); }"),
        Vec::<String>::new()
    );
    // Writing an enum tells nothing apart, so arms of one arm test are
    // valid: two numbers, two interfaces, a type and its box, a nested
    // enum beside one of its arms' types.
    for src in [
        "enum N { A(u8); B(f64); }\nclass C { f(x: union N); }",
        "enum O { A(Ia); B(Ib); }\ninterface Ia {}\ninterface Ib {}\nclass C { f(x: union O); }",
        "enum S { A(str); B(Str); }\nclass C { f(x: union S); }",
        "class K<T> {}\nenum G { A(K<Str>); B(K<F64>); }\nclass C { f(x: union G); }",
        &format!("{ENUMS}enum W {{ Id(Id); Text(str); @fallback Other(Any); }}\nclass C {{ f(x: union W); }}"),
    ] {
        assert_eq!(errors(src), Vec::<String>::new(), "{src}");
    }
}

#[test]
fn an_instance_reads_through_the_declarations_it_names() {
    use ts_gen_abi::instance;
    use ts_gen_abi::resolve::{Context, Symbols};
    let ir = parse(
        "class Shape {}\ninterface Plain {}\n\
         @js(instance = Shape[sides = 4]) interface Square extends Shape {}\n\
         @js(instance = Square[color = \"red\", sides = 4]) interface Red extends Square {}\n\
         @js(instance = [kind = \"fail\"] | [kind = \"fatal\"]) interface Fail {}\n\
         @js(instance = Fail[code = 1] | Red | TypeError | Plain[x = true]) interface Mixed {}\n\
         @js(instance = Tagged[tag = true]) class Tagged {}\n\
         @js(instance = B) interface A {}\n@js(instance = A) interface B {}\n\
         namespace ns { class Shape {}\n@js(instance = Shape) interface Inner {} }",
    );
    let symbols = Symbols::new(&ir);
    let cx = Context::default();
    let spell = |name: &str| {
        instance::of_type(&symbols, &Path::new(name.split('.')), &cx)
            .map(|alts| instance::spell(&alts))
    };
    assert_eq!(spell("Shape"), None);
    assert_eq!(spell("Plain"), None);
    assert_eq!(spell("Red").unwrap(), "Shape[sides = 4, color = \"red\"]");
    // Properties are tested with each alternative of the test they're
    // added to. An interface with no test is a JS global, as `TypeError` is.
    assert_eq!(
        spell("Mixed").unwrap(),
        "[kind = \"fail\", code = 1] | [kind = \"fatal\", code = 1] | Shape[sides = 4, color = \"red\"] | TypeError | Plain[x = true]"
    );
    assert_eq!(spell("Tagged").unwrap(), "Tagged[tag = true]");
    // A path is read where the declaration that writes it is.
    assert_eq!(spell("ns.Inner").unwrap(), "ns.Shape");
    let preds = [InstancePred {
        of: Some(Path::new(["A"])),
        props: Vec::new(),
    }];
    assert_eq!(instance::alts(&symbols, &preds, &cx), None);
}

#[test]
fn indistinct() {
    use ts_gen_abi::enums;
    use ts_gen_abi::resolve::{Context, Symbols};
    let ir = parse(&format!(
        "{ENUMS}interface Ia {{}}\ninterface Ib {{}}\ninterface Ic {{}}
enum Apart {{ Text(str); Obj(Ia); Stream(Stream); Many(arr<Ia>); }}
enum Three {{ A(Ia); Text(str); B(Ib); Name(Str); C(Ic); }}
enum Base {{ Old(Ia); Num(f64); }}
enum Child extends Base {{ New(Ib); }}
enum Loose {{ Id(Id); Flag(bool); @fallback Other(bool); }}
enum Tuples {{ Pair((str, f64)); Triple((str, f64, bool)); Swap((f64, str)); Many(arr<str>); Fields(str, bool); }}
enum Hidden {{ Many(arr<str>); Pair((str, f64)); }}
enum Shown {{ Pair((str, f64)); Many(arr<str>); }}
@js(instance = [kind = \"a\"]) interface Ta {{}}
@js(instance = [kind = \"b\"]) interface Tb {{}}
@js(instance = Ta) interface Tc {{}}
enum Tagged {{ A(Ta); B(Tb); Plain(Ia); @js(instance = Stream[kind = \"a\"]) S(Ia); Stream(Stream); }}
enum Same {{ A(Ta); C(Tc); @js(instance = [kind = \"a\"]) Own(Ib); }}
"
    ));
    let symbols = Symbols::new(&ir);
    let sets = |name: &str| {
        let e = enums::resolve(&symbols, &Path::new([name]), &Context::default()).unwrap();
        let flat = enums::flatten(&symbols, e).unwrap();
        union::indistinct(&symbols, &flat)
            .into_iter()
            .map(|(test, arms)| {
                let names: Vec<&str> = arms.iter().map(|&i| &*flat.arms[i].arm.name).collect();
                format!("{test}: {}", names.join(" "))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(sets("Apart"), Vec::<String>::new());
    // Every arm with a test, in the order the bridge runs them.
    assert_eq!(sets("Three"), ["an object: A B C", "`string`: Text Name"]);
    // A child's arms are tested before its bases'.
    assert_eq!(sets("Child"), ["an object: New Old"]);
    // Fallbacks and nested enums aren't compared.
    assert_eq!(sets("Loose"), Vec::<String>::new());
    // A tuple's test is also its length.
    assert_eq!(
        sets("Tuples"),
        ["an array of 2: Pair Swap Fields", "an array: Many Fields"]
    );
    // An array's test passes every tuple, so one tested first hides them.
    assert_eq!(sets("Hidden"), ["an array: Many Pair"]);
    assert_eq!(sets("Shown"), Vec::<String>::new());
    // An `instance`, the arm's own or its type's, is told apart as it's
    // written out.
    assert_eq!(sets("Tagged"), Vec::<String>::new());
    assert_eq!(sets("Same"), ["`[kind = \"a\"]`: A C Own"]);
}

#[test]
fn buffer_variants() {
    let ir = parse(
        "class ArrayBuffer {}\ninterface ArrayBufferView {}\nenum Data { Text(str); Buffer(buffer); }\nclass C {\n  put(k: str, v: buffer?): u32;\n  send(d: union Data): u32;\n  view(v: *buffer);\n}\n",
    );
    let keys = Keys::new(&ir);
    let all = |name: &str| {
        let k = keys
            .members()
            .into_iter()
            .find(|k| k.key.contains(name))
            .unwrap();
        union::variants(&keys, &k)
            .into_iter()
            .map(|(k, _)| k)
            .collect::<Vec<_>>()
    };
    // A `buffer` is also written as either class it's one of.
    assert_eq!(
        all("#put("),
        ["C#put(str,ArrayBuffer?)", "C#put(str,ArrayBufferView?)"]
    );
    assert_eq!(
        all("#send("),
        [
            "C#send(str)",
            "C#send(buffer)",
            "C#send(ArrayBuffer)",
            "C#send(ArrayBufferView)"
        ]
    );
    assert_eq!(all("#view("), Vec::<String>::new());
    assert!(validate::validate(&ir).is_ok());
    assert_eq!(
        errors("class Box<T> {}\nf(b: Box<buffer>);"),
        ["3:3: `buffer` has no box, so it isn't a type argument"]
    );
}

fn ty(src: &str) -> Type {
    text::parse_type(src).unwrap_or_else(|e| panic!("{e}: {src}"))
}

/// The enum `src`, a union, reads as, printed as a declaration.
fn reads_as(decls: &str, src: &str) -> String {
    let ir = parse(decls);
    let symbols = Symbols::new(&ir);
    let Type::Union(arms) = ty(src) else { panic!() };
    let (arms, _, _) = symbols.union(&arms, &Context::default());
    let decl = union::decl(&arms).unwrap_or_else(|e| panic!("{src}: {e}"));
    let printed = text::print(&Ir {
        items: vec![Decl::Enum(decl)],
        ..parse("")
    });
    let body = printed.strip_prefix("ir 1;\n\n").unwrap();
    body.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn a_union_reads_as_the_enum_of_its_arms() {
    let decls = "class Blob {}\nclass Stream {}\ntype Body = str | Blob;\ntype Base = \"a\" | \"b\";\ntype Code = 200 | 404;\n";
    let cases = [
        (
            "str | Blob | Stream",
            "enum StrOrBlobOrStream { Str(str); Blob(Blob); Stream(Stream); }",
        ),
        (
            r#""start" | "end""#,
            r#"enum StartOrEnd { @js("start") Start; @js("end") End; }"#,
        ),
        (
            r#""until-found" | "2d" | """#,
            r#"enum UntilFoundOrV2dOrEmpty { @js("until-found") UntilFound; @js("2d") V2d; @js("") Empty; }"#,
        ),
        // A literal of symbols alone spells them, and two of one spelling
        // are told apart.
        (
            r#""+" | "<=" | "(" | ")" | f64"#,
            r#"enum PlusOrLtEqOrEmptyOrEmpty2OrF64 { @js("+") Plus; @js("<=") LtEq; @js("(") Empty; @js(")") Empty2; F64(f64); }"#,
        ),
        // Integer literals alone are their number, on the narrowest carrier.
        (
            "200 | 404 | -1",
            "enum V200OrV404OrNeg1: i32 { V200 = 200; V404 = 404; Neg1 = -1; }",
        ),
        ("0 | 4294967295", "enum V0OrV4294967295: u32 { V0 = 0; V4294967295 = 4294967295; }"),
        ("-1 | 4294967295", "enum Neg1OrV4294967295: i64 { Neg1 = -1; V4294967295 = 4294967295; }"),
        // A `Str` that ends string literals is every other string.
        (
            r#""fast" | "slow" | Str"#,
            r#"enum FastOrSlow { @js("fast") Fast; @js("slow") Slow; @fallback Other(Str); }"#,
        ),
        (
            r#""lo" | "hi" | f64 | Str"#,
            r#"enum LoOrHiOrF64 { @js("lo") Lo; @js("hi") Hi; F64(f64); @fallback Other(Str); }"#,
        ),
        (
            r#""other" | Str"#,
            r#"enum OtherOrStr { @js("other") Other; @fallback Other2(Str); }"#,
        ),
        // Any other `Str` or `str` is an arm of its own.
        (
            r#""fast" | "slow" | str"#,
            r#"enum FastOrSlowOrStr { @js("fast") Fast; @js("slow") Slow; Str(str); }"#,
        ),
        ("Blob | Str", "enum BlobOrStr { Blob(Blob); Str(Str); }"),
        (
            r#""fast" | Str | Blob"#,
            r#"enum FastOrStrOrBlob { @js("fast") Fast; Str(Str); Blob(Blob); }"#,
        ),
        // Names: a type by its word, two of one told apart.
        (
            "u8[] | arr<str> | arr<f64> | arr<f64> | (str, f64) | fn(str) | future<str>",
            "enum U8VecOrStrArrayOrF64ArrayOrF64Array2OrTupleOrFnOrFuture { U8Vec(u8[]); StrArray(arr<str>); F64Array(arr<f64>); F64Array2(arr<f64>); Tuple((str, f64)); Fn(fn(str)); Future(future<str>); }",
        ),
        // A union that is an arm nests, named for its alias or its arms.
        (
            "Body | f64 | (Blob | Stream) | Code",
            "enum BodyOrF64OrBlobOrStreamOrCode { Body(Body); F64(f64); BlobOrStream(Blob | Stream); Code(Code); }",
        ),
        // One of string literals alone lists them in its place.
        (
            r#"Base | "c" | Blob"#,
            r#"enum AOrBOrCOrBlob { @js("a") A; @js("b") B; @js("c") C; Blob(Blob); }"#,
        ),
    ];
    for (src, want) in cases {
        assert_eq!(reads_as(decls, src), want, "for {src}");
    }
}

#[test]
fn arms_that_make_no_enum() {
    let symbols_of = |src: &str| {
        let ir = parse("type Code = 200 | 404;");
        let Type::Union(arms) = ty(src) else { panic!() };
        let (arms, _, _) = Symbols::new(&ir).union(&arms, &Context::default());
        union::decl(&arms).unwrap_err()
    };
    let literal = "is an arm only of integer literals alone";
    assert!(symbols_of("404 | str").contains(literal));
    assert!(symbols_of(r#""a" | 1"#).contains(literal));
    assert!(symbols_of("true | false").contains(literal));
    assert!(symbols_of("Code | 500").contains(literal));
    assert_eq!(symbols_of(r#""a" | "a""#), "a union has at least two arms");
}

#[test]
fn arm_names() {
    let cases = [
        ("str", "Str"),
        ("Str", "Str"),
        ("f64", "F64"),
        ("U8", "U8"),
        ("bool", "Bool"),
        ("buffer", "Buffer"),
        ("bigint", "BigInt"),
        ("Any", "Any"),
        ("u8[]", "U8Vec"),
        ("arr<arr<str>>", "StrArrayArray"),
        ("ns.Blob", "Blob"),
        ("\"node:buffer\".Buffer", "Buffer"),
        ("\"content-type\"", "ContentType"),
        ("\"*\"", "Star"),
        ("\"$_\"", "DollarUnderscore"),
        ("\" \"", "Empty"),
        ("404", "V404"),
        ("-1", "Neg1"),
        ("Map<str, f64>", "Map"),
        ("str | Blob", "StrOrBlob"),
        ("M[\"a\"]", "M"),
    ];
    for (src, want) in cases {
        assert_eq!(naming::arm_name(&ty(src)), want, "for {src}");
    }
    assert_eq!(naming::union_name(["Str", "Blob"]), "StrOrBlob");
}

const PROFILES: &[&str] = &[
    "all-linear",
    "all-linear\nmemory = 64",
    "all-gc",
    "all-gc\nstr = host\nmemory = 32",
    "all-host",
    "all-linear\nmemory = 64\nvec = gc\nstr = gc+wtf16\nhandles = gc",
];

/// `e` without what names it: its spelling and where it's from, and
/// those of each enum its arms hold.
fn unnamed(e: &EnumLayout) -> EnumLayout {
    let mut e = e.clone();
    (e.path, e.origin, e.lib) = (String::new(), Origin::Err, None);
    for a in &mut e.arms {
        for p in &mut a.payload {
            if let Kind::Enum { layout, nullable } = &p.kind {
                (p.ty, p.erased) = (String::new(), None);
                p.kind = Kind::Enum {
                    layout: unnamed(layout).into(),
                    nullable: *nullable,
                };
            }
        }
    }
    e
}

fn enum_of(r: &Repr) -> &EnumLayout {
    match &r.kind {
        Kind::Enum { layout, .. } => layout,
        k => panic!("{}: {k:?}", r.ty),
    }
}

fn at<'j>(j: &'j Json, key: &str) -> &'j Json {
    match j {
        Json::Obj(fields) => fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
            .unwrap_or(&Json::Null),
        _ => &Json::Null,
    }
}

/// The enum the producer declares today and the same union written
/// anonymously have one layout, one wire, one test order and one
/// lowered JSON, under every profile and each way.
#[track_caller]
fn same_enum(decls: &str, declared: &str, anonymous: &str) {
    let ir = parse(decls);
    let cx = Context::default();
    for p in PROFILES {
        let profile = Profile::parse(p).unwrap();
        let l = Layouts::new(&ir, &profile);
        for flow in [Flow::ToJs, Flow::ToLang] {
            for empty in ["", "?", "!", "?!"] {
                let what = format!("{declared}{empty} as {anonymous} under {p:?}");
                let d = l
                    .repr(&ty(&format!("{declared}{empty}")), &cx, flow)
                    .unwrap();
                let u = l
                    .repr(&ty(&format!("({anonymous}){empty}")), &cx, flow)
                    .unwrap_or_else(|e| panic!("{what}: {e}"));
                assert_eq!(l.wire(&d).unwrap(), l.wire(&u).unwrap(), "{what}");
                if empty == "?!" {
                    continue;
                }
                let (de, ue) = (enum_of(&d), enum_of(&u));
                let mut de = unnamed(de);
                // A union's arms are all its own: it has no bases to test
                // after them.
                if de.own_tier == 0 {
                    de.own_tier = de.arms.len();
                }
                assert_eq!(de, unnamed(ue), "{what}");
                assert!(matches!(ue.origin, Origin::Union { .. }));
                let nested = ue
                    .arms
                    .iter()
                    .flat_map(|a| &a.payload)
                    .any(|p| matches!(p.kind, Kind::Enum { .. }));
                if !nested {
                    let (dj, uj) = (json::repr(&l, &d), json::repr(&l, &u));
                    let (dj, uj) = (at(&dj, "enum"), at(&uj, "enum"));
                    assert_eq!(at(dj, "shape"), at(uj, "shape"), "{what}");
                    assert_eq!(at(dj, "arms"), at(uj, "arms"), "{what}");
                    assert_eq!(at(uj, "origin"), &Json::Str("union".into()));
                }
            }
        }
    }
}

const SHAPES: &str = r#"
class Blob {}
class Stream {}
class ArrayBuffer {}
interface ArrayBufferView {}
class Zoned {}
class Day {}
interface ZonedFields {}
interface DayFields {}
type ZonedLike = Zoned | ZonedFields | str;
type DayLike = Day | Zoned | DayFields | str;
type Code = 200 | 404 | -1;
namespace declared {
  enum Body { Str(str); Blob(Blob); Stream(Stream); }
  enum AlignWhere { @js("start") Start; @js("end") End; }
  enum Code: i32 { V200 = 200; V404 = 404; Neg1 = -1; }
  enum Big: u32 { V0 = 0; V4294967295 = 4294967295; }
  enum Mode { @js("fast") Fast; @js("slow") Slow; @fallback Other(Str); }
  enum TierKind { @js("lo") Lo; @js("hi") Hi; F64(f64); @fallback Other(Str); }
  enum ExcludeToneOff { @js("soft") Soft; @js("loud") Loud; Bool(bool); }
  enum ExcludeTintV0 { @js("warm") Warm; @js("cool") Cool; Bool(bool); @fallback Other(Str); }
  enum ValueKind2 { Blob(Blob); Buffer(buffer); Str(str); }
  enum BufferSource { ArrayBuffer(ArrayBuffer); ArrayBufferView(ArrayBufferView); }
  enum OperandKind { Str(str); F64(f64); Bool(bool); }
  enum Seqs { U8Vec(u8[]); StrArray(arr<str>); Tuple((str, f64)); Fn(fn(str) -> f64); Future(future<str>); Any(Any); }
  enum ZonedLike { Zoned(Zoned); ZonedFields(ZonedFields); Str(str); }
  enum DayLike { Day(Day); Zoned(Zoned); DayFields(DayFields); Str(str); }
  enum ZonedLikeOrDayLike { ZonedLike(ZonedLike); DayLike(DayLike); }
  enum ZonedOrZonedFieldsOrStrOrDayOrZonedOrDayFieldsOrStr {
    ZonedOrZonedFieldsOrStr(ZonedLike);
    DayOrZonedOrDayFieldsOrStr(DayLike);
  }
  enum CodeOrStr { Code(Code); Str(str); }
  enum V200OrV404OrNeg1OrStr { V200OrV404OrNeg1(Code); Str(str); }
}
"#;

#[test]
fn a_union_lays_out_as_the_declared_enum() {
    for (declared, anonymous) in [
        ("Body", "str | Blob | Stream"),
        ("AlignWhere", r#""start" | "end""#),
        ("Code", "200 | 404 | -1"),
        ("Big", "0 | 4294967295"),
        ("Mode", r#""fast" | "slow" | Str"#),
        ("TierKind", r#""lo" | "hi" | f64 | Str"#),
        ("ExcludeToneOff", r#""soft" | "loud" | bool"#),
        ("ExcludeTintV0", r#""warm" | "cool" | bool | Str"#),
        ("ValueKind2", "Blob | buffer | str"),
        ("BufferSource", "ArrayBuffer | ArrayBufferView"),
        ("OperandKind", "str | f64 | bool"),
        (
            "Seqs",
            "u8[] | arr<str> | (str, f64) | (fn(str) -> f64) | future<str> | Any",
        ),
        ("ZonedLikeOrDayLike", "ZonedLike | DayLike"),
        (
            "ZonedOrZonedFieldsOrStrOrDayOrZonedOrDayFieldsOrStr",
            "(Zoned | ZonedFields | str) | (Day | Zoned | DayFields | str)",
        ),
        ("CodeOrStr", "Code | str"),
        ("V200OrV404OrNeg1OrStr", "(200 | 404 | -1) | str"),
    ] {
        same_enum(SHAPES, &format!("declared.{declared}"), anonymous);
    }
}

/// A literal type alone reads as its base type where it's erased (§13);
/// a union's literal arm is an arm.
#[test]
fn a_member_takes_a_union_as_the_declared_enum() {
    let ir = parse(&format!(
        "{SHAPES}
f(a: declared.AlignWhere, b: declared.Mode?, c: declared.Code, d: arr<declared.ExcludeToneOff>): declared.TierKind;
g(a: \"start\" | \"end\", b: (\"fast\" | \"slow\" | Str)?, c: 200 | 404 | -1, d: arr<\"soft\" | \"loud\" | bool>): \"lo\" | \"hi\" | f64 | Str;
"
    ));
    for p in PROFILES {
        let profile = Profile::parse(p).unwrap();
        let l = Layouts::new(&ir, &profile);
        let keys = l.keys.members();
        let core = |name: &str| {
            let k = keys.iter().find(|k| k.key.starts_with(name)).unwrap();
            l.member(k, &[]).unwrap().core().to_string()
        };
        assert_eq!(core("f("), core("g("), "under {p:?}");
    }
    let symbols = Symbols::new(&ir);
    let cx = Context::default();
    let keyed = |src: &str| ts_gen_abi::keyed::is_keyed(&symbols, &ty(src), &cx);
    assert!(keyed("\"start\""));
    assert!(keyed("arr<\"start\">"));
    assert!(!keyed("\"start\" | \"end\""));
    assert!(!keyed("(\"start\" | \"end\") | f64"));
    assert!(keyed("arr<\"start\"> | f64"));
}

#[test]
fn a_union_tests_its_arms_as_the_declared_enum() {
    let ir = parse(SHAPES);
    let symbols = Symbols::new(&ir);
    let cx = Context::default();
    for (declared, anonymous) in [
        ("ValueKind2", "Blob | buffer | str"),
        ("ZonedLikeOrDayLike", "ZonedLike | DayLike"),
        (
            "Seqs",
            "u8[] | arr<str> | (str, f64) | (fn(str) -> f64) | future<str> | Any",
        ),
        ("TierKind", r#""lo" | "hi" | f64 | Str"#),
    ] {
        let e = enums::resolve(&symbols, &Path::new(["declared", declared]), &cx).unwrap();
        let d = enums::flatten(&symbols, e).unwrap();
        let Type::Union(arms) = ty(anonymous) else {
            panic!()
        };
        let (arms, _, _) = symbols.union(&arms, &cx);
        let decl = union::decl(&arms).unwrap();
        let u = enums::flatten_union(&symbols, &decl, &cx).unwrap();
        let named = |f: &enums::Flat<'_>| -> Vec<(String, i64, u8)> {
            f.discrimination
                .iter()
                .map(|&i| (f.arms[i].arm.name.clone(), f.arms[i].value, f.ranks[i]))
                .collect()
        };
        assert_eq!(named(&d), named(&u), "{declared} as {anonymous}");
        assert_eq!(d.own_tier, u.own_tier);
        assert_eq!(d.shape, u.shape);
    }
}

#[test]
fn a_union_of_literal_aliases_lists_them_in_order() {
    let decls = r#"
enum DateUnit { @js("year") Year; @js("month") Month; @js("day") Day; }
enum TimeUnit { @js("hour") Hour = 4; @js("minute") Minute; @js("second") Second; }
enum DateUnitOrTimeUnit extends DateUnit, TimeUnit {}
type Date = "year" | "month" | "day";
type Time = "hour" | "minute" | "second";
"#;
    same_enum(decls, "DateUnitOrTimeUnit", "Date | Time");
    same_enum(decls, "DateUnit", "Date");
}

#[test]
fn an_arms_empties_are_the_unions() {
    let ir = parse("class Foo {}\ntype M = Foo?;\nenum FooOrStr { Foo(Foo); Str(str); }");
    let profile = Profile::parse("all-linear").unwrap();
    let l = Layouts::new(&ir, &profile);
    let cx = Context::default();
    let d = l.repr(&ty("FooOrStr?"), &cx, Flow::ToLang).unwrap();
    for src in ["M | str", "(Foo | str)?", "(M | str)?"] {
        let u = l.repr(&ty(src), &cx, Flow::ToLang).unwrap();
        assert_eq!(u.ty, "(Foo|str)?", "{src}");
        assert_eq!(unnamed(enum_of(&d)), unnamed(enum_of(&u)), "{src}");
        assert!(matches!(u.kind, Kind::Enum { nullable: true, .. }), "{src}");
        assert_eq!(l.wire(&d).unwrap(), l.wire(&u).unwrap(), "{src}");
    }
    assert_eq!(
        l.repr(&ty("(\"start\" | \"end\")?"), &cx, Flow::ToLang)
            .and_then(|r| l.wire(&r))
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn an_erased_arm_is_tested_last() {
    let ir = parse("class C<T> {\n  f(x: T | arr<f64>, y: OneOf<T>);\n}\nclass T {}\ntype OneOf<T> = T | arr<f64>;\ng(x: T | arr<f64>, y: OneOf<str>);");
    let profile = Profile::parse("all-gc").unwrap();
    let l = Layouts::new(&ir, &profile);
    let keys = l.keys.members();
    let param = |key: &str, i: usize| {
        let k = keys.iter().find(|k| k.key == key).unwrap();
        l.repr(&k.member.params[i].ty, &k.cx, Flow::ToLang).unwrap()
    };
    let erased = param("C#f(T|arr<f64>,T|arr<f64>)", 0);
    let e = enum_of(&erased);
    assert_eq!(erased.erased.as_deref(), Some("Any|arr<f64>"));
    assert_eq!(
        e.origin,
        Origin::Union {
            params: vec!["T".into()]
        }
    );
    assert!(matches!(e.arms[0].payload[0].kind, Kind::Erased { .. }));
    let tested: Vec<&str> = e.tests.iter().map(|i| e.arms[*i].name.as_str()).collect();
    assert_eq!(tested, ["F64Array", "T"]);
    assert_eq!(enum_of(&param("C#f(T|arr<f64>,T|arr<f64>)", 1)), e);
    // The same spelling over a class is another enum.
    let class = param("g(T|arr<f64>,str|arr<f64>)", 0);
    assert_eq!(enum_of(&class).path, e.path);
    assert_ne!(enum_of(&class).id(), e.id());
    assert_eq!(e.id(), "T|arr<f64> over T");
    assert_eq!(
        enum_of(&param("g(T|arr<f64>,str|arr<f64>)", 1)).path,
        "str|arr<f64>"
    );
    assert!(matches!(enum_of(&class).shape, Shape::Payload { .. }));
}

#[test]
fn a_union_lowers_with_its_name_and_its_box() {
    let ir =
        parse("class Blob {}\nenum Body { Str(str); Blob(Blob); }\nf(a: str | Blob, b: Body);");
    let profile = Profile::parse("all-linear").unwrap();
    let j = json::lower(&ir, &profile);
    let Json::Arr(members) = at(&j, "members") else {
        panic!()
    };
    let Json::Arr(params) = at(at(&members[0], "sig"), "params") else {
        panic!("{}", members[0].pretty())
    };
    let (u, d) = (at(&params[0], "repr"), at(&params[1], "repr"));
    assert_eq!(at(at(u, "enum"), "path"), &Json::Str("str|Blob".into()));
    assert_eq!(at(at(u, "enum"), "name"), &Json::Str("StrOrBlob".into()));
    assert_eq!(at(at(d, "enum"), "name"), &Json::Null);
    // The box is the one the declared enum's entry has, under the
    // union's name.
    let Json::Arr(decls) = at(&j, "decls") else {
        panic!()
    };
    let body = decls
        .iter()
        .find(|d| at(d, "path") == &Json::Str("Body".into()))
        .unwrap();
    let renamed = |j: &Json| j.pretty().replace("str|Blob", "Body");
    for op in ["box", "unbox"] {
        assert_ne!(at(u, op), &Json::Null);
        assert_eq!(renamed(at(u, op)), at(body, op).pretty(), "{op}");
    }
}

/// The `i`th parameter of the member whose key starts with `key`, in the lowered JSON.
fn lowered_param(src: &str, key: &str, i: usize) -> Json {
    let ir = parse(src);
    let j = json::lower(&ir, &Profile::parse("all-host").unwrap());
    let Json::Arr(members) = at(&j, "members") else {
        panic!()
    };
    let m = members
        .iter()
        .find(|m| matches!(at(m, "key"), Json::Str(k) if k.starts_with(key)))
        .unwrap_or_else(|| panic!("no {key}"));
    let Json::Arr(params) = at(at(m, "sig"), "params") else {
        panic!("{}", m.pretty())
    };
    at(&params[i], "repr").clone()
}

#[test]
fn a_union_is_named_by_none_of_its_arms() {
    let u = lowered_param("f(unit: \"minute\" | Str);", "f(", 0);
    let e = at(&u, "enum");
    let Json::Arr(arms) = at(e, "arms") else {
        panic!()
    };
    let arms: Vec<&Json> = arms.iter().map(|a| at(a, "name")).collect();
    assert_eq!(
        arms,
        [&Json::Str("Minute".into()), &Json::Str("Other".into())]
    );
    assert_eq!(at(e, "name"), &Json::Str("MinuteOrStr".into()));
}

/// A generic alias as its own argument spells as the alias under its own
/// expansion (§3), and written out where the union's name is read back.
#[test]
fn a_unions_layouts_each_way_go_by_its_path() {
    let src = "class Incoming<H> {}\nclass Init {}\n\
        type Props<H = Any> = Incoming<H> | Init;\n\
        type Info<H = Any, P = Props<H>> = Req<H, P> | fn();\n\
        class Req<H = Any, P = Props<H>> {\n  new(input: Info<Props>);\n}";
    let u = lowered_param(src, "Req.new(", 0);
    let path = at(at(&u, "enum"), "path");
    assert_eq!(
        path,
        &Json::Str("Req<Incoming<Any>|Init,Incoming<Props>|Init>|fn()".into())
    );
    for way in ["layout", "boxed"] {
        assert_eq!(at(at(&u, way), "path"), path, "{way}");
    }
}
