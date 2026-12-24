//! The enum the producer declares for a TypeScript union's arms (IR.md
//! §8): its arms and its names.
//!
//! A parameter of an enum (IR.md §7): an import's parameter of a payload
//! enum whose arms each derive a key of their own has a variant key per
//! arm, making the same JS call.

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
fn variants() {
    let ir = parse(&format!(
        "{ENUMS}class C {{\n  f(a: Id, n: u32, b: Id?): u32;\n  set v(x: Body);\n}}\n"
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
fn a_parameter_of_a_payload_enum_derives_a_variant_per_value_arm() {
    let ir = parse(
        "class Stream {}
enum BodyInit { Str(str); Bytes(u8[]); Stream(Stream); }
enum Reason { Str(str); Stream(Stream); }
enum Like { Stream(Stream); Str(str); }
enum Other { Like(Like); F64(f64); }
enum Open { @js(\"a\") A; @js(\"b\") B; @fallback Other(Str); }
class R {
  new(body: BodyInit?);
  static error(reason: Reason): R;
  until(other: Other);
  open(x: Open);
  maybe(x: Like?);
  both(x: Like?!);
  each(x: Like, ...more: arr<str>);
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
    // A literal arm derives none: it's written through the enum, and so
    // is an open set of literals, whose one value is its fallback's.
    assert_eq!(all("R#open(Open)"), Vec::<String>::new());
    // The parameter's empties are each variant's.
    assert_eq!(all("R#maybe(Like?)"), ["R#maybe(Stream?)", "R#maybe(str?)"]);
    assert_eq!(all("R#both(Like?!)"), ["R#both(Stream?!)", "R#both(str?!)"]);
    // A rest parameter is each variant's, as it is the member's.
    assert_eq!(
        all("R#each(Like,...arr<str>)"),
        ["R#each(Stream,...arr<str>)", "R#each(str,...arr<str>)"]
    );
    assert_eq!(
        errors(&text::print(&ir)["ir 1;\n".len()..]),
        Vec::<String>::new()
    );
}

/// A parameter derives its variants by its type alone: one of a
/// literal-only enum, of no enum, or of an export, which comes from JS,
/// has none.
#[test]
fn only_an_import_s_parameter_of_a_payload_enum_derives_variants() {
    let src = "enum M { @js(\"a\") A; @js(\"b\") B; }\nenum Id { Name(str); Num(u32); }\nclass C { f(x: str); g(x: M); h(x: arr<Id>); }\nexport class E { f(x: Id); }";
    assert_eq!(errors(src), Vec::<String>::new());
    let ir = parse(src);
    let keys = Keys::new(&ir);
    for k in keys.members() {
        assert_eq!(union::variants(&keys, &k), Vec::new(), "{}", k.key);
    }
}

#[test]
fn a_declared_arm_variant_makes_the_same_call() {
    let es = errors(
        "enum Id { Name(str); Num(u32); }\nclass C {\n  f(x: Id);\n  @js(name = \"g\") f(x: str);\n}",
    );
    let want = "`C#f(str)` is an arm variant of `C#f(Id)`, but a different JS call";
    assert!(es.iter().any(|e| e.contains(want)), "{es:?}");
    // A real overload making the same call is a valid stand-in.
    assert_eq!(
        errors("enum Id { Name(str); Num(u32); }\nclass C {\n  f(x: Id);\n  f(y: str);\n}"),
        Vec::<String>::new()
    );
    // An object constructor's call is its fill, whatever its parameters'
    // names.
    let ctors = |real: &str| {
        errors(&format!(
            "enum Id {{ Name(str); Num(u32); }}\ninterface I {{\n  @js(object = {{ id = x }}) new(x: Id);\n  @js(object = {{ {real} = y }}) new(y: str);\n  get id(): Id;\n  get was(): Id;\n}}"
        ))
    };
    assert_eq!(ctors("id"), Vec::<String>::new());
    let es = ctors("was");
    let want = "`I.new(str)` is an arm variant of `I.new(Id)`, but a different JS call";
    assert!(es.iter().any(|e| e.contains(want)), "{es:?}");
}

/// Arms that would derive the same variant derive none: the parameter
/// takes its enum alone.
#[test]
fn arms_of_one_key_derive_no_variant() {
    let cases = [
        "enum P { A(str); B(str); }\nclass C { f(x: P); }",
        "enum P { A(str, u32); B(str, u32); }\nclass C { f(x: P); }",
        // A base's arms are the enum's too.
        "enum Id { Name(str); Num(u32); }\nenum P extends Id { Text(str); }\nclass C { f(x: P?); }",
        // One class, however each arm's enum names it.
        "namespace ns {\n  class K {}\n  enum Q { A(K); }\n}\nenum P extends ns.Q { B(ns.K); }\nclass C { set v(x: P); }",
        "enum P { A(Any); @fallback Other(Any); }\nclass C { f(x: P); }",
        // A key spells an alias as its type, and a `?` once.
        "type Text = str;\nenum P { A(Text); B(str); }\nclass C { f(x: P); }",
        "type Pair<T> = (T, u32);\nenum P { A(Pair<str>); B(str, u32); }\nclass C { f(x: P); }",
        "enum P { A(str); B(str?); }\nclass C { f(x: P?); }",
        // A `buffer` arm also derives each class it's one of.
        "class ArrayBuffer {}\nenum P { A(buffer); B(ArrayBuffer); }\nclass C { f(x: P); }",
    ];
    for src in cases {
        assert_eq!(errors(src), Vec::<String>::new(), "{src}");
        let ir = parse(src);
        let keys = Keys::new(&ir);
        let k = keys.members().into_iter().find(|k| k.key.contains("C#"));
        assert_eq!(union::variants(&keys, &k.unwrap()), Vec::new(), "{src}");
    }
    // The same two arms under a parameter that isn't optional.
    assert_eq!(
        errors("enum P { A(str); B(str?); }\nclass C { f(x: P); }"),
        Vec::<String>::new()
    );
    // Writing an enum tells nothing apart, so arms of one arm test are
    // valid: two numbers, two interfaces, a type and its box, a nested
    // enum beside one of its arms' types.
    for src in [
        "enum N { A(u8); B(f64); }\nclass C { f(x: N); }",
        "enum O { A(Ia); B(Ib); }\ninterface Ia {}\ninterface Ib {}\nclass C { f(x: O); }",
        "enum S { A(str); B(Str); }\nclass C { f(x: S); }",
        "class K<T> {}\nenum G { A(K<Str>); B(K<F64>); }\nclass C { f(x: G); }",
        &format!(
            "{ENUMS}enum W {{ Id(Id); Text(str); @fallback Other(Any); }}\nclass C {{ f(x: W); }}"
        ),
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
         @js(instance = Shape[area]) interface Solid extends Shape {}\n\
         @js(instance = Solid[area = 4, volume, area]) interface Cube extends Solid {}\n\
         @js(instance = Square[sides] | [body, bodyUsed]) interface Sided {}\n\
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
    // A property with no literal is tested for being there, which one
    // `===` a literal is.
    assert_eq!(spell("Solid").unwrap(), "Shape[area]");
    assert_eq!(spell("Cube").unwrap(), "Shape[area = 4, volume]");
    assert_eq!(
        spell("Sided").unwrap(),
        "Shape[sides = 4] | [body, bodyUsed]"
    );
    // A path is read where the declaration that writes it is.
    assert_eq!(spell("ns.Inner").unwrap(), "ns.Shape");
    let preds = [InstancePred {
        of: Some(Path::new(["A"])),
        props: Vec::new(),
    }];
    assert_eq!(instance::alts(&symbols, &preds, &cx), None);
}

/// A test implies another that every value passing it passes: a subclass
/// its class, and a test of more properties one of fewer.
#[test]
fn a_test_implies_the_tests_it_narrows() {
    use ts_gen_abi::instance;
    use ts_gen_abi::resolve::{Context, Symbols};
    let ir = parse(
        "class Shape {}\nclass Round extends Shape {}\ninterface Plain {}\n\
         @js(instance = Shape[area]) interface Solid extends Shape {}\n\
         @js(instance = Solid[volume]) interface Cube extends Solid {}\n\
         @js(instance = Shape[area = 4]) interface Four extends Shape {}\n\
         @js(instance = Round[area]) interface Ball extends Round {}\n\
         @js(instance = [area]) interface Sized {}\n\
         @js(instance = [area] | [volume]) interface Either {}",
    );
    let symbols = Symbols::new(&ir);
    let cx = Context::default();
    let alts = |name: &str| instance::of_arm(&symbols, &Path::new([name]), &cx);
    let implies =
        |a: &str, b: &str| instance::implies(&symbols, &alts(a).unwrap(), &alts(b).unwrap());
    // An interface with no `instance` is tested as any object.
    assert_eq!(alts("Plain"), None);
    for (narrow, wide) in [
        ("Round", "Shape"),
        // The presence of a property narrows the class, and each one more
        // the test before it.
        ("Solid", "Shape"),
        ("Cube", "Solid"),
        ("Cube", "Shape"),
        // A property `===` a literal is there.
        ("Four", "Solid"),
        ("Ball", "Solid"),
        ("Solid", "Sized"),
        ("Sized", "Either"),
        ("Cube", "Either"),
    ] {
        assert!(implies(narrow, wide), "{narrow} is a {wide}");
        assert!(!implies(wide, narrow), "{wide} is no {narrow}");
        assert!(implies(narrow, narrow), "{narrow}");
    }
    for (a, b) in [("Round", "Solid"), ("Four", "Cube"), ("Ball", "Four")] {
        assert!(!implies(a, b) && !implies(b, a), "{a} and {b}");
    }
}

/// A property of a kind is there, and one `===` a literal is of the
/// literal's kind. Two kinds, or a literal and a kind it isn't of, are no
/// one value's.
#[test]
fn a_kind_is_implied_by_what_is_of_it() {
    use ts_gen_abi::instance;
    use ts_gen_abi::resolve::{Context, Symbols};
    let ir = parse(
        "class Shape {}\nclass Round extends Shape {}\n\
         namespace ns { class Shape {}\n@js(instance = [at: Shape]) interface Inner {} }\n\
         @js(instance = [p]) interface There {}\n\
         @js(instance = [p: str]) interface Text {}\n\
         @js(instance = [p = \"a\"]) interface A {}\n\
         @js(instance = [p: f64]) interface Num {}\n\
         @js(instance = [p = 1]) interface One {}\n\
         @js(instance = [p = 0.5]) interface Half {}\n\
         @js(instance = [p: bool]) interface Flag {}\n\
         @js(instance = [p = true]) interface On {}\n\
         @js(instance = [p: bigint]) interface Big {}\n\
         @js(instance = [p: arr]) interface List {}\n\
         @js(instance = [p: Shape]) interface Shaped {}\n\
         @js(instance = [p: Round]) interface Rounded {}\n\
         @js(instance = [p = null]) interface Null {}\n\
         @js(instance = Text[p = \"a\", p]) interface Told {}\n\
         @js(instance = There[p: arr]) interface Added {}\n\
         @js(instance = Text[p = 1] | Num[p: bool] | List[p: str] | [q]) interface Never {}\n\
         @js(instance = List[p: Shape]) interface Listed {}\n\
         @js(instance = Shaped[p: Round]) interface Narrowed {}\n\
         @js(instance = Rounded[p: Shape]) interface Same {}\n\
         @js(instance = [p: TypeError]) interface Global {}",
    );
    assert_eq!(
        errors(&text::print(&ir)["ir 1;".len()..]),
        Vec::<String>::new()
    );
    let symbols = Symbols::new(&ir);
    let cx = Context::default();
    let alts = |name: &str| instance::of_arm(&symbols, &Path::new(name.split('.')), &cx).unwrap();
    let spell = |name: &str| instance::spell(&alts(name));
    let implies = |a: &str, b: &str| instance::implies(&symbols, &alts(a), &alts(b));
    for (narrow, wide) in [
        ("Text", "There"),
        ("List", "There"),
        ("Shaped", "There"),
        // A literal is of its kind, a number of either sort an `f64`.
        ("A", "Text"),
        ("One", "Num"),
        ("Half", "Num"),
        ("On", "Flag"),
        // A subclass's instance is its class's.
        ("Rounded", "Shaped"),
    ] {
        assert!(implies(narrow, wide), "{narrow} is a {wide}");
        assert!(!implies(wide, narrow), "{wide} is no {narrow}");
        assert!(implies(narrow, narrow), "{narrow}");
    }
    let kinds = ["Text", "Num", "Flag", "Big", "List", "Shaped"];
    for (i, a) in kinds.iter().enumerate() {
        for b in &kinds[i + 1..] {
            assert!(!implies(a, b) && !implies(b, a), "{a} and {b}");
        }
    }
    // A literal is of no other kind, and `null` of none.
    for (a, b) in [
        ("A", "Num"),
        ("One", "Text"),
        ("On", "Num"),
        ("Null", "Text"),
    ] {
        assert!(!implies(a, b) && !implies(b, a), "{a} and {b}");
    }
    // A test added to another states the property once: the narrower of
    // what both ask of it.
    assert_eq!(spell("Told"), "[p = \"a\"]");
    assert_eq!(spell("Added"), "[p: arr]");
    assert_eq!(spell("Narrowed"), "[p: Round]");
    assert_eq!(spell("Same"), "[p: Round]");
    assert_eq!(spell("Listed"), "[p: arr, p: Shape]");
    assert_eq!(spell("Global"), "[p: TypeError]");
    // A kind's class is read where the test is written.
    assert_eq!(spell("ns.Inner"), "[at: ns.Shape]");
    // An alternative that asks a property to be two things passes no
    // value, so only its others are the test's.
    assert_eq!(
        spell("Never"),
        "[p: str, p = 1] | [p: f64, p: bool] | [p: arr, p: str] | [q]"
    );
    let q = [instance::Alt {
        head: None,
        props: vec![("q".into(), Holds::There)],
    }];
    assert!(instance::implies(&symbols, &alts("Never"), &q));
    // A test of kinds alone is of any object, as one of properties
    // being there is.
    assert!(instance::open(&alts("Text")) && instance::open(&alts("Listed")));
    assert!(!instance::open(&alts("A")));
    // What a warning says of a value.
    let says = |name: &str| instance::describe(&alts(name)[0]);
    assert_eq!(says("List"), "its `p` is an array");
    assert_eq!(says("Text"), "its `p` is a string");
    assert_eq!(says("Num"), "its `p` is a number");
    assert_eq!(says("Flag"), "its `p` is a boolean");
    assert_eq!(says("Big"), "its `p` is a bigint");
    assert_eq!(says("Shaped"), "its `p` is a `Shape`");
    assert_eq!(says("There"), "it passes `[p]`");
}

/// The values of an arm with a test of its own are still its payload's:
/// those of each class and interface that one extends.
#[test]
fn an_arm_with_a_test_holds_what_its_payload_does() {
    use ts_gen_abi::instance;
    use ts_gen_abi::resolve::{Context, Symbols};
    let ir = parse(
        "class Shape {}\ninterface Plain {}\n\
         @js(instance = [volume]) interface Cube extends Shape {}\n\
         @js(instance = [kind = \"a\"] | [kind = \"b\"]) interface Tagged {}",
    );
    let symbols = Symbols::new(&ir);
    let cx = Context::default();
    let held = |test: &str, payload: &str| {
        let src = format!("ir 1;\nenum E {{ @js(instance = {test}) A({payload}); }}");
        let e = text::parse(&src).unwrap();
        let Decl::Enum(e) = &e.items[0] else { panic!() };
        let preds = e.arms[0].meta.attrs.js.instance().unwrap();
        let own = instance::alts(&symbols, preds, &cx).unwrap();
        instance::spell(&instance::held_in(&symbols, &own, &e.arms[0].payload, &cx))
    };
    assert_eq!(held("Cube[lid: arr]", "Cube"), "Shape[volume, lid: arr]");
    assert_eq!(held("[lid: arr]", "Cube"), "Shape[lid: arr, volume]");
    // Each alternative with the one of the payload's it is.
    assert_eq!(
        held("Tagged[content: arr]", "Tagged"),
        "[kind = \"a\", content: arr] | [kind = \"b\", content: arr]"
    );
    // A payload with no test of its own, or that is no class, adds none.
    assert_eq!(held("[lid: arr]", "Plain"), "[lid: arr]");
    assert_eq!(held("TypeError", "Str"), "TypeError");
    assert_eq!(held("[code = 1]", "Cube, Plain"), "[code = 1]");
}

/// A value of an interface is one of each class and interface it extends,
/// which its own test needn't say.
#[test]
fn an_interface_holds_what_it_extends_does() {
    use ts_gen_abi::instance;
    use ts_gen_abi::resolve::{Context, Symbols};
    let ir = parse(
        "class Shape {}\nclass Round extends Shape {}\ninterface Plain {}\n\
         interface Solid extends Shape {}\n\
         @js(instance = [volume]) interface Cube extends Solid {}\n\
         @js(instance = Cube[lid]) interface Box extends Cube {}\n\
         @js(instance = [kind = \"a\"]) interface Tagged extends Plain {}\n\
         @js(instance = Shape[sides = 4]) interface Square extends Round {}\n\
         interface Both extends Solid, Tagged {}\n\
         @js(instance = [a] | [b]) interface Either extends Shape, Tagged {}\n\
         namespace ns { class Shape {}\ninterface Inner extends Shape {} }",
    );
    let symbols = Symbols::new(&ir);
    let cx = Context::default();
    let held = |name: &str| {
        instance::held(&symbols, &Path::new(name.split('.')), &cx)
            .map(|alts| instance::spell(&alts))
    };
    assert_eq!(held("Shape").unwrap(), "Shape");
    // An interface with no test is any object, and the class's still.
    assert_eq!(held("Plain"), None);
    assert_eq!(held("Solid").unwrap(), "Shape");
    assert_eq!(held("ns.Inner").unwrap(), "ns.Shape");
    // Its own test is of the properties, and names no class.
    assert_eq!(held("Cube").unwrap(), "Shape[volume]");
    assert_eq!(held("Box").unwrap(), "Shape[volume, lid]");
    assert_eq!(held("Tagged").unwrap(), "[kind = \"a\"]");
    // The narrower class of the two.
    assert_eq!(held("Square").unwrap(), "Round[sides = 4]");
    assert_eq!(held("Both").unwrap(), "Shape[kind = \"a\"]");
    assert_eq!(
        held("Either").unwrap(),
        "Shape[a, kind = \"a\"] | Shape[b, kind = \"a\"]"
    );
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
class Reader extends Stream {{}}
interface Held extends Stream {{}}
interface Kept extends Held {{}}
interface Read extends Reader {{}}
enum Shadowed {{ Stream(Stream); Held(Held); }}
enum Through {{ Reader(Reader); Stream(Stream); Kept(Kept); Text(str); Obj(Ia); }}
enum Narrower {{ Reader(Reader); Held(Held); }}
enum Wider {{ @js(instance = Stream | [kind = \"a\"]) Any(Ia); Read(Read); }}
enum Under {{ Held(Held); Stream(Stream); }}
@js(instance = [body]) interface Bodied extends Stream {{}}
@js(instance = [body]) interface Again extends Stream {{}}
enum Present {{ Bodied(Bodied); Stream(Stream); Held(Held); }}
enum Twice {{ Bodied(Bodied); Again(Again); }}
enum Late {{ Stream(Stream); Bodied(Bodied); }}
@js(instance = [x, y]) interface Xy extends Stream {{}}
@js(instance = [y, x]) interface Yx extends Stream {{}}
@js(instance = [x = 1, y]) interface X1y extends Stream {{}}
@js(instance = Stream[body]) interface Headed {{}}
enum Permuted {{ Xy(Xy); Text(str); Yx(Yx); X1y(X1y); Stream(Stream); }}
enum Either {{ Headed(Headed); Bodied(Bodied); Again(Again); }}
enum Kinds {{ @js(instance = Ta[content: arr]) A(Ta); C(Tc); @js(instance = [kind = \"a\", content: arr]) Own(Ib); }}
enum OfClass {{ @js(instance = Bodied[body: str]) Bodied(Bodied); Stream(Stream); Held(Held); }}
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
    // An interface is tested as any object, and one that extends a class
    // holds that class's instances alone: an arm that tests for the class
    // takes them all, whichever of the two is first.
    assert_eq!(sets("Shadowed"), ["`Stream`: Stream Held"]);
    assert_eq!(sets("Under"), ["an object: Held Stream"]);
    // Through the interfaces between, into the first arm that takes them.
    assert_eq!(
        sets("Through"),
        ["`Stream`: Stream Kept", "an object: Kept Obj"]
    );
    assert_eq!(sets("Wider"), ["`Stream | [kind = \"a\"]`: Any Read"]);
    // A subclass's arm takes only some of them.
    assert_eq!(sets("Narrower"), Vec::<String>::new());
    // One tested by a property it adds is told from its class, and one
    // that adds none still isn't.
    assert_eq!(sets("Present"), ["`Stream`: Stream Held"]);
    assert_eq!(sets("Twice"), ["`[body]`: Bodied Again"]);
    // It has a test of its own, which an order reads it by.
    assert_eq!(sets("Late"), Vec::<String>::new());
    // Two tests are one where each passes every value of the other's
    // arm, however they're written: in another order, or one naming the
    // class the other's interface extends. A narrower test is its own.
    assert_eq!(sets("Permuted"), ["`[x, y]`: Xy Yx"]);
    assert_eq!(sets("Either"), ["`Stream[body]`: Headed Bodied Again"]);
    // A test that asks a property to be of a kind is another test, and
    // the same as one that asks it too.
    assert_eq!(sets("Kinds"), ["`[kind = \"a\", content: arr]`: A Own"]);
    // An arm's own test leaves its values those of the class its
    // interface extends: it is told from the class as the interface is.
    assert_eq!(sets("OfClass"), ["`Stream`: Stream Held"]);
}

/// An arm tested ahead of another takes each alternative of the other's
/// test that passes its own, and the other reads only the rest.
#[test]
fn shadowed() {
    use ts_gen_abi::enums;
    use ts_gen_abi::resolve::{Context, Symbols};
    let ir = parse(&format!(
        "{ENUMS}interface Plain {{}}
@js(instance = [role = \"user\"]) interface Easy {{}}
@js(instance = [role = \"user\"] | [role = \"assistant\"]) interface Message {{}}
@js(instance = [role = \"assistant\"]) interface Reply {{}}
@js(instance = [role = \"user\", kind = 1] | [role = \"tool\"]) interface Kinded {{}}
@js(instance = Stream[open = true] | [role = \"user\"] | [x, y]) interface Mixed {{}}
@js(instance = [body, bodyUsed]) interface Body extends Stream {{}}
@js(instance = [x]) interface X {{}}
@js(instance = [x, y]) interface Xy {{}}
interface Mid extends Stream {{}}
@js(instance = [kind = \"far\"]) interface Far extends Mid {{}}
enum Reached {{ Stream(Stream); Far(Far); }}
enum Listed {{ Far(Far); Stream(Stream); }}
enum Roles {{ Easy(Easy); Message(Message); }}
enum Unordered {{ Message(Message); Easy(Easy); }}
enum Both {{ Easy(Easy); Reply(Reply); Message(Message); }}
enum Narrowed {{ Easy(Easy); Kinded(Kinded); }}
enum Some {{ Stream(Stream); Xy(Xy); Easy(Easy); Mixed(Mixed); }}
enum Own {{ Easy(Easy); @js(instance = [role = \"user\"] | [role = \"system\"]) Either(Plain); }}
enum Silent {{ Body(Body); Stream(Stream); Xy(Xy); X(X); Reply(Reply); Easy(Easy); Text(str); Plain(Plain); }}
enum Same {{ Easy(Easy); @js(instance = [role = \"user\"]) Again(Plain); }}
enum Told {{ @js(instance = Easy[content: arr]) Easy(Easy); Message(Message); }}
enum Other {{ @js(instance = Easy[content: arr]) Easy(Easy); @js(instance = Message[content: str]) Message(Message); }}
enum Still {{ @js(instance = Easy[content: arr]) Easy(Easy); @js(instance = Message[content: arr]) Message(Message); }}
enum Literal {{ @js(instance = Easy[content: str]) Easy(Easy); @js(instance = Message[content = \"hi\"]) Message(Message); }}
enum Classed {{ @js(instance = Far[at: Stream]) Far(Far); Stream(Stream); }}
enum Unclassed {{ Stream(Stream); @js(instance = Far[at: Stream]) Far(Far); }}
"
    ));
    let symbols = Symbols::new(&ir);
    let found = |name: &str| {
        let e = enums::resolve(&symbols, &Path::new([name]), &Context::default()).unwrap();
        let flat = enums::flatten(&symbols, e).unwrap();
        union::shadowed(&symbols, &flat)
            .into_iter()
            .map(|(arm, by, alt)| {
                let name = |i: usize| &*flat.arms[i].arm.name;
                let alt = ts_gen_abi::instance::spell(&[alt]);
                format!("{} `{alt}` reads as {}", name(arm), name(by))
            })
            .collect::<Vec<_>>()
    };
    // The values of one alternative are the earlier arm's, and those of
    // the other still read as the arm.
    assert_eq!(
        found("Roles"),
        ["Message `[role = \"user\"]` reads as Easy"]
    );
    // In the order the arms are tested, as declared: the other way
    // round the narrower arm is never read, which a producer's order
    // avoids.
    assert_eq!(
        found("Unordered"),
        ["Easy `[role = \"user\"]` reads as Message"]
    );
    // Each alternative by the arm that takes it, though none is left.
    assert_eq!(
        found("Both"),
        [
            "Message `[role = \"user\"]` reads as Easy",
            "Message `[role = \"assistant\"]` reads as Reply"
        ]
    );
    // An alternative that tests for more is still the wider test's.
    assert_eq!(
        found("Narrowed"),
        ["Kinded `[role = \"user\", kind = 1]` reads as Easy"]
    );
    // One that names a class or tests for a property being there too, by
    // the first arm that takes it.
    assert_eq!(
        found("Some"),
        [
            "Mixed `Stream[open = true]` reads as Stream",
            "Mixed `[role = \"user\"]` reads as Easy",
            "Mixed `[x, y]` reads as Xy"
        ]
    );
    // An arm's own `instance` is its test.
    assert_eq!(found("Own"), ["Either `[role = \"user\"]` reads as Easy"]);
    // Not where the later test doesn't describe the values the earlier
    // takes: a narrower test ahead of a wider one, a class or an object
    // after an interface told from it, and tests that share no value.
    assert_eq!(found("Silent"), Vec::<String>::new());
    // Arms of one test are `indistinct`'s to report.
    assert_eq!(found("Same"), Vec::<String>::new());
    // An interface's values are those of a class it extends, whatever
    // its test names: after the class's arm none of them reads as it.
    assert_eq!(found("Reached"), ["Far `[kind = \"far\"]` reads as Stream"]);
    assert_eq!(found("Listed"), Vec::<String>::new());
    // An earlier arm whose own test asks a property to be of a kind
    // takes only those values, so the later arm's alternative isn't
    // taken whole: its test asks no such thing, or another kind.
    assert_eq!(found("Told"), Vec::<String>::new());
    assert_eq!(found("Other"), Vec::<String>::new());
    // It is where its own test asks for that kind too, or for a literal
    // of it.
    assert_eq!(
        found("Still"),
        ["Message `[role = \"user\", content: arr]` reads as Easy"]
    );
    assert_eq!(
        found("Literal"),
        ["Message `[role = \"user\", content = \"hi\"]` reads as Easy"]
    );
    // An arm with a test of its own still holds what its payload's
    // interface extends, so the class's arm ahead of it takes it.
    assert_eq!(found("Classed"), Vec::<String>::new());
    assert_eq!(
        found("Unclassed"),
        ["Far `[kind = \"far\", at: Stream]` reads as Stream"]
    );
}

#[test]
fn buffer_variants() {
    let ir = parse(
        "class ArrayBuffer {}\ninterface ArrayBufferView {}\nenum Data { Text(str); Buffer(buffer); }\nclass C {\n  put(k: str, v: buffer?): u32;\n  send(d: Data): u32;\n  view(v: *buffer);\n}\n",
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
        // Number literals alone are each an arm, whatever their size.
        (
            "200 | 404 | -1",
            "enum N200OrN404OrNegOne { 200; 404; -1; }",
        ),
        // A lone digit is its word, a string's as a number's, and two of
        // one name are told apart.
        ("0 | 4294967295", "enum ZeroOrN4294967295 { 0; 4294967295; }"),
        ("-16 | 4294967295", "enum Neg16OrN4294967295 { -16; 4294967295; }"),
        ("0.5 | -0.25 | 1e21", "enum N0Dot5OrNeg0Dot25OrN1E21 { 0.5; -0.25; 1e21; }"),
        // An `F64` that ends number literals is every other number.
        (
            "200 | 404 | F64",
            "enum N200OrN404 { 200; 404; @fallback Other(F64); }",
        ),
        ("0.5 | F64", "enum N0Dot5OrF64 { 0.5; @fallback Other(F64); }"),
        (
            r#"1 | "lo" | f64 | Str"#,
            r#"enum OneOrLoOrF64 { 1; @js("lo") Lo; F64(f64); @fallback Other(Str); }"#,
        ),
        (
            r#""lo" | 1 | Str | f64"#,
            r#"enum LoOrOneOrStrOrF64 { @js("lo") Lo; 1; Str(Str); F64(f64); }"#,
        ),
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
            r#"enum AutoOrZeroOrN16OrNegOneOrFalse { @js("auto") Auto; 0; 16; -1; @js(false) False; }"#,
        ),
        ("true | 1", "enum TrueOrOne { @js(true) True; 1; }"),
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
    assert!(symbols_of("0.5 | Blob").contains(literal));
    assert!(symbols_of(r#""a" | 1 | Str"#).contains(literal));
    assert!(symbols_of("true | f64").contains(literal));
    assert!(symbols_of("Code | 500").contains(literal));
    assert_eq!(
        union::decl(&[Type::Str]).unwrap_err(),
        "a union has at least two arms, or is one literal"
    );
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
        ("404", "404"),
        ("7", "7"),
        ("\"7\"", "Seven"),
        ("\"2d\"", "N2d"),
        ("-1", "-1"),
        ("-16", "-16"),
        ("0.5", "0.5"),
        ("Map<str, f64>", "Map"),
        ("str | Blob", "StrOrBlob"),
        ("M[\"a\"]", "M"),
    ];
    for (src, want) in cases {
        assert_eq!(naming::arm_name(&ty(src)), want, "for {src}");
    }
    // A number names its arm, and an identifier has its word.
    let words = [
        ("404", "N404"),
        ("7", "Seven"),
        ("-1", "NegOne"),
        ("-16", "Neg16"),
        ("0.5", "N0Dot5"),
        ("arr<404>", "N404Array"),
    ];
    for (src, want) in words {
        assert_eq!(naming::arm_word(&ty(src)), want, "for {src}");
    }
    assert_eq!(naming::union_name(["Str", "Blob"]), "StrOrBlob");
}

/// A literal of several words, or a name in capitals, has each word in
/// upper camel case in a name it is a part of. One word alone is an arm's
/// name as written.
#[test]
fn an_arm_keeps_its_words_boundaries() {
    let cases = [
        ("\"NOT_FOUND\"", "NotFound", "NotFound"),
        ("\"BGRA\"", "BGRA", "Bgra"),
        ("\"UTF-8\"", "Utf8", "Utf8"),
        ("\"x-UA-compatible\"", "XUaCompatible", "XUaCompatible"),
        ("\"deflate-raw\"", "DeflateRaw", "DeflateRaw"),
        ("\"\"", "Empty", "Empty"),
        ("URL", "URL", "Url"),
        ("arr<URL>", "UrlArray", "UrlArray"),
        ("HTMLElement", "HTMLElement", "HTMLElement"),
        ("URL | Blob", "UrlOrBlob", "UrlOrBlob"),
    ];
    for (src, name, word) in cases {
        assert_eq!(naming::arm_name(&ty(src)), name, "for {src}");
        assert_eq!(naming::arm_word(&ty(src)), word, "for {src}");
    }
    let e = union::decl(&[ty("\"BGRA\""), ty("\"NOT_FOUND\""), ty("URL")]).unwrap();
    assert_eq!(e.name, "BgraOrNotFoundOrUrl");
    let arms: Vec<&str> = e.arms.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(arms, ["BGRA", "NotFound", "URL"]);
}

/// The arms of one enum are kept apart by their words, which is all a
/// generator that recases them reads: the first of its words keeps its
/// name, and each later one keeps its spelling before the next number. An
/// arm of a number is that number.
#[test]
fn arms_of_the_same_words_are_numbered() {
    let arms = |src: &[&str]| -> Vec<String> {
        let arms: Vec<Type> = src.iter().map(|s| ty(s)).collect();
        let e = union::decl(&arms).unwrap();
        e.arms.into_iter().map(|a| a.name).collect()
    };
    assert_eq!(
        arms(&["\"GET\"", "\"get\"", "\"Get\"", "\"g-e-t\""]),
        ["GET", "Get2", "Get3", "GET4"]
    );
    assert_eq!(
        arms(&["\"utf8\"", "\"UTF8\"", "\"utf-8\"", "\"UTF-8\""]),
        ["Utf8", "UTF82", "Utf83", "Utf84"]
    );
    // A number another arm's words have is passed over.
    assert_eq!(
        arms(&["\"get2\"", "\"GET\"", "\"get\""]),
        ["Get2", "GET", "Get3"]
    );
    assert_eq!(
        arms(&["\"GET\"", "\"get\"", "\"get2\""]),
        ["GET", "Get2", "Get22"]
    );
    assert_eq!(arms(&["URL", "Url", "str"]), ["URL", "Url2", "Str"]);
    assert_eq!(
        arms(&["404", "\"404\"", "-1", "1", "\"-1\"", "\"one\""]),
        ["404", "N404", "-1", "1", "One", "One2"]
    );
    // The words an enum's name has of its arms are apart the same way.
    let e = union::decl(&[ty("\"GET\""), ty("\"get\""), ty("URL"), ty("Url")]).unwrap();
    assert_eq!(e.name, "GetOrGet2OrUrlOrUrl2");
}

/// An alias is the type it names, so a parameter of an alias of an enum
/// derives the enum's variants.
#[test]
fn a_parameter_of_an_alias_of_an_enum_derives_its_variants() {
    let src = "enum AB { A(str); B(f64); }\ntype Al = AB;\ntype Opt = AB?;\nclass C { f(x: Al); g(x: Al?); h(x: Opt); }";
    assert_eq!(errors(src), Vec::<String>::new());
    let ir = parse(src);
    let keys = Keys::new(&ir);
    let all = |key: &str| {
        let k = keys.members().into_iter().find(|k| k.key == key).unwrap();
        let variants = union::variants(&keys, &k);
        variants.into_iter().map(|(k, _)| k).collect::<Vec<_>>()
    };
    assert_eq!(all("C#f(AB)"), ["C#f(str)", "C#f(f64)"]);
    assert_eq!(all("C#g(AB?)"), ["C#g(str?)", "C#g(f64?)"]);
    assert_eq!(all("C#h(AB?)"), ["C#h(str?)", "C#h(f64?)"]);
}

/// A rest parameter's call spreads it, which a list's doesn't, whether or
/// not a template says so.
#[test]
fn a_rest_parameter_makes_another_call() {
    let ir = text::parse(
        "ir 1;\n\nf(xs: arr<str>);\nf(...xs: arr<str>);\n@js(args = (...ys))\nf(...ys: arr<str>);\n",
    )
    .unwrap();
    let ms: Vec<&Member> = (ir.items.iter())
        .filter_map(|d| match d {
            Decl::Member(m) => Some(m),
            _ => None,
        })
        .collect();
    assert!(!union::same_call(ms[0], ms[1]));
    assert!(union::same_call(ms[1], ms[2]));
}

/// A struct payload is tested as an interface with no `instance` is: as
/// any object (§4). So an enum of structs reads as the same enum of plain
/// interfaces does.
#[test]
fn a_struct_arm_is_tested_as_any_object() {
    use ts_gen_abi::enums;
    use ts_gen_abi::layout::Layouts;
    use ts_gen_abi::profile::Profile;
    use ts_gen_abi::resolve::{Context, Symbols};
    let enums_of = "interface Plain {}
enum Apart { Text(str); Obj(Pa); Stream(Stream); Pair((Pa, u8)); Many(arr<Pa>); Num(f64); }
enum Two { A(Pa); Text(str); B(Pb); }
enum Mixed { A(Pa); Plain(Plain); }
enum Base { Old(Pa); Num(f64); }
enum Child extends Base { New(Pb); }
enum Late { Stream(Stream); A(Pa); }
enum Tested { @js(instance = [x]) A(Pa); @js(instance = [y]) B(Pb); C(Plain); }
enum Same { @js(instance = [x]) A(Pa); @js(instance = [x]) B(Pb); }
enum Fields { A(Pa, Pb); B(Pb); }
";
    let structs = parse(&format!(
        "{ENUMS}struct Pa {{ x: f64; }}\nstruct Pb {{ y: str?; }}\n{enums_of}"
    ));
    let interfaces = parse(&format!(
        "{ENUMS}interface Pa {{}}\ninterface Pb {{}}\n{enums_of}"
    ));
    assert_eq!(
        errors(&format!(
            "{ENUMS}struct Pa {{ x: f64; }}\nstruct Pb {{ y: str?; }}\n{enums_of}"
        )),
        errors(&format!(
            "{ENUMS}interface Pa {{}}\ninterface Pb {{}}\n{enums_of}"
        ))
    );
    let read = |ir: &Ir, name: &str| {
        let symbols = Symbols::new(ir);
        let e = enums::resolve(&symbols, &Path::new([name]), &Context::default()).unwrap();
        let flat = enums::flatten(&symbols, e).unwrap();
        let sets: Vec<String> = union::indistinct(&symbols, &flat)
            .into_iter()
            .map(|(test, arms)| {
                let names: Vec<&str> = arms.iter().map(|&i| &*flat.arms[i].arm.name).collect();
                format!("{test}: {}", names.join(" "))
            })
            .collect();
        let shadowed: Vec<(usize, usize)> = union::shadowed(&symbols, &flat)
            .into_iter()
            .map(|(a, b, _)| (a, b))
            .collect();
        let p = Profile::parse("all-linear").unwrap();
        let order = Layouts::new(ir, &p)
            .enum_of(
                &Path::new([name]),
                &Context::default(),
                ts_gen_abi::layout::Flow::ToLang,
            )
            .unwrap()
            .tests
            .clone();
        (sets, shadowed, format!("{order:?}"))
    };
    for name in [
        "Apart", "Two", "Mixed", "Child", "Late", "Tested", "Same", "Fields",
    ] {
        assert_eq!(read(&structs, name), read(&interfaces, name), "{name}");
    }
    let sets = |name: &str| read(&structs, name).0;
    assert_eq!(sets("Apart"), Vec::<String>::new());
    assert_eq!(sets("Two"), ["an object: A B"]);
    assert_eq!(sets("Mixed"), ["an object: A Plain"]);
    assert_eq!(sets("Child"), ["an object: New Old"]);
    assert_eq!(sets("Late"), Vec::<String>::new());
    assert_eq!(sets("Tested"), Vec::<String>::new());
    assert_eq!(sets("Same"), ["`[x]`: A B"]);
    // It has no kind for an `instance` to ask a property to be of, and
    // holds no class's instances.
    let symbols = Symbols::new(&structs);
    let cx = Context::default();
    assert!(union::kind(&symbols, &Type::named(["Pa"]), &cx).is_none());
    assert_eq!(
        ts_gen_abi::instance::held(&symbols, &Path::new(["Pa"]), &cx),
        None
    );
    assert_eq!(
        ts_gen_abi::instance::of_arm(&symbols, &Path::new(["Pa"]), &cx),
        None
    );
    // An arm's variant takes the struct, by its path.
    let ir =
        parse("struct Pa { x: f64; }\nenum Either { A(Pa); Text(str); }\nf(e: Either, n: u8);");
    let keys = Keys::new(&ir);
    let f = keys.members().into_iter().next().unwrap();
    let variants: Vec<String> = (union::variants(&keys, &f).into_iter())
        .map(|(k, _)| k)
        .collect();
    assert_eq!(variants, ["f(Pa,u8)", "f(str,u8)"]);
}
