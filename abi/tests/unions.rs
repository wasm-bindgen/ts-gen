//! The enum the producer declares for a TypeScript union's arms (IR.md
//! §8): its arms and its names.
//!
//! `union` parameters (IR.md §7): the flag round-trips, validation keeps
//! it to payload enums on import parameters whose arms each derive a key
//! of their own, and each arm derives a variant key making the same JS
//! call.

use ts_gen_abi::ir::*;
use ts_gen_abi::key::Keys;
use ts_gen_abi::naming;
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
fn a_union_parameter_derives_a_variant_per_value_arm() {
    let ir = parse(
        "class Stream {}
enum BodyInit { Str(str); Bytes(u8[]); Stream(Stream); }
enum Reason { Str(str); Stream(Stream); }
enum Like { Stream(Stream); Str(str); }
enum Other { Like(Like); F64(f64); }
enum Open { @js(\"a\") A; @js(\"b\") B; @fallback Other(Str); }
class R {
  new(body: union BodyInit?);
  static error(reason: union Reason): R;
  until(other: union Other);
  open(x: union Open);
  maybe(x: union Like?);
  both(x: union Like?!);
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
        all("R.new(BodyInit?)"),
        ["R.new(str?)", "R.new(u8[]?)", "R.new(Stream?)"]
    );
    assert_eq!(all("R.error(Reason)"), ["R.error(str)", "R.error(Stream)"]);
    // An enum that is an arm is the one type it is, whole.
    assert_eq!(all("R#until(Other)"), ["R#until(Like)", "R#until(f64)"]);
    // A literal arm derives none: it's written through the enum.
    assert_eq!(all("R#open(Open)"), ["R#open(Str)"]);
    // The parameter's empties are each variant's.
    assert_eq!(all("R#maybe(Like?)"), ["R#maybe(Stream?)", "R#maybe(str?)"]);
    assert_eq!(all("R#both(Like?!)"), ["R#both(Stream?!)", "R#both(str?!)"]);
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
            "`x`: `union` takes a payload enum",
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
            r#"enum UntilFoundOrN2dOrEmpty { @js("until-found") UntilFound; @js("2d") N2d; @js("") Empty; }"#,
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
            "enum N200OrN404OrNegOne: i32 { N200 = 200; N404 = 404; NegOne = -1; }",
        ),
        // A lone digit is its word, a string's as a number's, and two of
        // one name are told apart.
        ("0 | 4294967295", "enum ZeroOrN4294967295: u32 { Zero = 0; N4294967295 = 4294967295; }"),
        ("-16 | 4294967295", "enum Neg16OrN4294967295: i64 { Neg16 = -16; N4294967295 = 4294967295; }"),
        (
            r#""0" | "9" | "10""#,
            r#"enum ZeroOrNineOrN10 { @js("0") Zero; @js("9") Nine; @js("10") N10; }"#,
        ),
        // Literals of more than one kind are each an arm, a number named
        // as a carrier enum's is.
        (
            r#"true | "x" | "y""#,
            r#"enum TrueOrXOrY { @js(true) True; @js("x") X; @js("y") Y; }"#,
        ),
        (
            r#""auto" | 0 | 16 | -1 | false"#,
            r#"enum AutoOrZeroOrN16OrNegOneOrFalse { @js("auto") Auto; @js(0) Zero; @js(16) N16; @js(-1) NegOne; @js(false) False; }"#,
        ),
        ("true | 1", "enum TrueOrOne { @js(true) True; @js(1) One; }"),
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
    let literal = "is an arm only among literals alone";
    assert!(symbols_of("404 | str").contains(literal));
    assert!(symbols_of(r#""a" | 1 | Str"#).contains(literal));
    assert!(symbols_of("true | f64").contains(literal));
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
        ("404", "N404"),
        ("7", "Seven"),
        ("\"7\"", "Seven"),
        ("\"2d\"", "N2d"),
        ("-1", "NegOne"),
        ("-16", "Neg16"),
        ("Map<str, f64>", "Map"),
        ("str | Blob", "StrOrBlob"),
        ("M[\"a\"]", "M"),
    ];
    for (src, want) in cases {
        assert_eq!(naming::arm_name(&ty(src)), want, "for {src}");
    }
    assert_eq!(naming::union_name(["Str", "Blob"]), "StrOrBlob");
}
