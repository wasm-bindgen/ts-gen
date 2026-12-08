//! `union` parameters (IR.md §7): the flag round-trips, validation keeps
//! it to payload enums on import parameters whose arms each derive a key
//! of their own, and each arm derives a variant key making the same JS
//! call.

use ts_gen_abi::ir::*;
use ts_gen_abi::key::Keys;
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
fn invalid() {
    let cases = [
        ("class C { f(x: union str); }", "`x`: `union` takes a payload enum"),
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
