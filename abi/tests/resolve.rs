//! What a type path names (IR.md §3, §4, §5): lexical, rooted and
//! module-based lookup, type parameters and associated types in scope,
//! libs, the paths and types that read from any context, aliases unfolded,
//! empties and union arms read through them, recursion, and JS names.

use std::collections::HashMap;

use ts_gen_abi::ir::*;
use ts_gen_abi::resolve::{libs_for, Context, Location, Symbols, Target, TypeDecl};
use ts_gen_abi::text;

fn parse(src: &str) -> Ir {
    let src = format!("ir 1;\n{src}");
    text::parse(&src).unwrap_or_else(|e| panic!("{e}\n{src}"))
}

fn ty(src: &str) -> Type {
    text::parse_type(src).unwrap_or_else(|e| panic!("{e}\n{src}"))
}

fn path(src: &str) -> Path {
    match ty(src) {
        Type::Named(r) if r.args.is_empty() => r.path,
        t => panic!("{src} is no path: {t:?}"),
    }
}

fn type_ref(src: &str) -> TypeRef {
    match ty(src) {
        Type::Named(r) => r,
        t => panic!("{src} is no reference: {t:?}"),
    }
}

fn show(t: &Type) -> String {
    text::print_type(t)
}

fn loc(module: Option<&str>, segments: &[&str]) -> Location {
    Location {
        module: module.map(Into::into),
        path: segments.iter().map(|s| s.to_string()).collect(),
    }
}

fn at<'a>(module: Option<&'a str>, namespace: &[&'a str]) -> Context<'a> {
    Context {
        module,
        namespace: namespace.to_vec(),
        ..Context::default()
    }
}

fn in_lib(lib: usize) -> Context<'static> {
    Context {
        lib: Some(lib),
        ..Context::default()
    }
}

fn top() -> Context<'static> {
    Context::default()
}

fn class<'a>(ir: &'a Ir, name: &str) -> &'a Class {
    ir.items
        .iter()
        .find_map(|d| match d {
            Decl::Class(c) if c.name == name => Some(c),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no class {name}"))
}

/// What `src` names in `cx`: the kind of declaration and the path naming
/// it from anywhere.
fn names(s: &Symbols<'_>, src: &str, cx: &Context<'_>) -> String {
    match s.resolve(&path(src), cx) {
        None => "nothing".into(),
        Some(Target::TypeParam) => "type parameter".into(),
        Some(Target::Assoc) => "associated type".into(),
        Some(Target::Err) => "built-in err".into(),
        Some(Target::Decl(loc, decl)) => {
            let kind = match decl {
                TypeDecl::Class(c) if c.kind == ClassKind::Interface => "interface",
                TypeDecl::Class(_) => "class",
                TypeDecl::Enum(_) => "enum",
                TypeDecl::Alias(_) => "type",
                TypeDecl::Struct(_) => "struct",
            };
            format!("{kind} {}", text::print_path(&loc.absolute()))
        }
    }
}

/// The IR that declares what `src` names in `cx`.
fn declared_by<'a>(s: &Symbols<'a>, src: &str, cx: &Context<'_>) -> &'a str {
    match s.lib_of(&path(src), cx) {
        Some(lib) => s.lib_name(lib).unwrap(),
        None if s.resolve_decl(&path(src), cx).is_some() => "the IR",
        None => "nothing",
    }
}

const NESTED: &str = "class X {}
class Y {}
namespace A {
  class X {}
  namespace B {
    class X {}
    class Z {}
  }
  namespace C {}
  namespace D {
    class Q {}
  }
}
namespace D {
  class W {}
}
";

#[test]
fn a_lexical_path_looks_outwards_through_the_namespaces() {
    let ir = parse(NESTED);
    let s = Symbols::new(&ir);

    assert_eq!(names(&s, "X", &top()), "class .X");
    assert_eq!(names(&s, "A.X", &top()), "class .A.X");
    assert_eq!(names(&s, "A.B.X", &top()), "class .A.B.X");
    assert_eq!(names(&s, "Z", &top()), "nothing");
    assert_eq!(names(&s, "B.X", &top()), "nothing");

    let a = at(None, &["A"]);
    assert_eq!(names(&s, "X", &a), "class .A.X");
    assert_eq!(names(&s, "Y", &a), "class .Y");
    assert_eq!(names(&s, "B.X", &a), "class .A.B.X");
    assert_eq!(names(&s, "B.Z", &a), "class .A.B.Z");
    assert_eq!(names(&s, "Z", &a), "nothing");

    let b = at(None, &["A", "B"]);
    assert_eq!(names(&s, "X", &b), "class .A.B.X");
    assert_eq!(names(&s, "Z", &b), "class .A.B.Z");
    assert_eq!(names(&s, "Y", &b), "class .Y");
    assert_eq!(names(&s, "A.X", &b), "class .A.X");
    assert_eq!(names(&s, "B.X", &b), "class .A.B.X");

    // A namespace that declares nothing of the name hides nothing.
    let c = at(None, &["A", "C"]);
    assert_eq!(names(&s, "X", &c), "class .A.X");
    assert_eq!(names(&s, "B.Z", &c), "class .A.B.Z");
}

#[test]
fn a_qualified_path_is_looked_up_whole() {
    let ir = parse(NESTED);
    let s = Symbols::new(&ir);
    // The nearer `D` has no `W`, so the outer `D.W` is named: a nearer
    // namespace shadows an outer one only for what it declares.
    let a = at(None, &["A"]);
    assert_eq!(names(&s, "D.Q", &a), "class .A.D.Q");
    assert_eq!(names(&s, "D.W", &a), "class .D.W");
    // A namespace itself is no type.
    assert_eq!(names(&s, "A", &top()), "nothing");
    assert_eq!(names(&s, "D", &a), "nothing");
}

#[test]
fn the_first_declaration_at_a_location_is_the_one_named() {
    let ir = parse("class X {}\ninterface X {}\nnamespace N { enum X { A; } }");
    let s = Symbols::new(&ir);
    assert_eq!(names(&s, "X", &top()), "class .X");
    assert_eq!(names(&s, "N.X", &top()), "enum .N.X");
}

const MODULES: &str = r#"class Thing {}
class Only {}
namespace N {
  class G {}
}
module "x" {
  class Thing {}
  class Local {}
  namespace N {
    class Thing {}
    class Deep {}
  }
}
module "node:fs" {
  class Stats {}
}
"#;

#[test]
fn a_module_block_comes_before_the_globals() {
    let ir = parse(MODULES);
    let s = Symbols::new(&ir);
    assert!(s.is_module("x"));
    assert!(s.is_module("node:fs"));
    assert!(!s.is_module("y"));

    assert_eq!(names(&s, "Thing", &top()), "class .Thing");
    assert_eq!(names(&s, "Local", &top()), "nothing");
    assert_eq!(names(&s, "Stats", &top()), "nothing");

    let x = at(Some("x"), &[]);
    assert_eq!(names(&s, "Thing", &x), "class \"x\".Thing");
    assert_eq!(names(&s, "Local", &x), "class \"x\".Local");
    assert_eq!(names(&s, "Only", &x), "class .Only");
    assert_eq!(names(&s, "N.Deep", &x), "class \"x\".N.Deep");
    assert_eq!(names(&s, "N.G", &x), "class .N.G");
    assert_eq!(names(&s, "Stats", &x), "nothing");

    let n = at(Some("x"), &["N"]);
    assert_eq!(names(&s, "Thing", &n), "class \"x\".N.Thing");
    assert_eq!(names(&s, "Deep", &n), "class \"x\".N.Deep");
    assert_eq!(names(&s, "Local", &n), "class \"x\".Local");
    assert_eq!(names(&s, "Only", &n), "class .Only");
    // The globals are looked up at the top level alone: the module's
    // namespace `N` isn't the global `N`.
    assert_eq!(names(&s, "G", &n), "nothing");
    assert_eq!(names(&s, "N.G", &n), "class .N.G");

    // A module no block declares has the globals alone.
    assert_eq!(names(&s, "Thing", &at(Some("y"), &[])), "class .Thing");
}

#[test]
fn rooted_and_module_paths_read_the_same_from_anywhere() {
    let ir = parse(MODULES);
    let s = Symbols::new(&ir);
    assert_eq!(path(".Request"), Path::rooted(["Request"]));
    assert_eq!(
        path("\"node:fs\".Stats"),
        Path::in_module("node:fs", ["Stats"])
    );

    for cx in [
        top(),
        at(None, &["N"]),
        at(Some("x"), &[]),
        at(Some("x"), &["N"]),
        at(Some("node:fs"), &[]),
    ] {
        assert_eq!(names(&s, ".Thing", &cx), "class .Thing");
        assert_eq!(names(&s, ".N.G", &cx), "class .N.G");
        assert_eq!(names(&s, "\"x\".Thing", &cx), "class \"x\".Thing");
        assert_eq!(names(&s, "\"x\".N.Thing", &cx), "class \"x\".N.Thing");
        assert_eq!(
            names(&s, "\"node:fs\".Stats", &cx),
            "class \"node:fs\".Stats"
        );
        // Neither looks anywhere else: a rooted path names no module's
        // declaration, and a module's no global.
        assert_eq!(names(&s, ".Local", &cx), "nothing");
        assert_eq!(names(&s, ".Deep", &cx), "nothing");
        assert_eq!(names(&s, "\"x\".Only", &cx), "nothing");
        assert_eq!(names(&s, "\"x\".Deep", &cx), "nothing");
        assert_eq!(names(&s, "\"y\".Thing", &cx), "nothing");
    }
}

const SCOPED: &str = "class T {}
class P {}
class A {}
class B {}
class PA {}
class PB {}
namespace T2 {
  class X {}
}
class Box<T> {
  map<U, P>(f: fn(T) -> U): Box<U>;
}
interface I<U in (A, B)> {
  type P = match U { A => PA, B => PB };
  get p(): P;
  pick<P>(p: P): P;
}
";

#[test]
fn a_type_parameter_shadows_a_declaration() {
    let ir = parse(SCOPED);
    let s = Symbols::new(&ir);
    let b = class(&ir, "Box");
    assert_eq!(names(&s, "T", &top()), "class .T");

    let cx = top().with_tparams(&b.tparams);
    assert_eq!(cx.tparams, ["T"]);
    assert_eq!(cx.bounds.len(), 1);
    assert_eq!(names(&s, "T", &cx), "type parameter");
    assert_eq!(names(&s, "P", &cx), "class .P");
    // Only the one-segment lexical path is the parameter.
    assert_eq!(names(&s, ".T", &cx), "class .T");
    let t2 = [TypeParam {
        name: "T2".into(),
        bound: None,
        default: None,
    }];
    assert_eq!(names(&s, "T2", &top().with_tparams(&t2)), "type parameter");
    assert_eq!(names(&s, "T2.X", &top().with_tparams(&t2)), "class .T2.X");

    // A member's parameters are added to the class's.
    let m = cx.with_tparams(&b.members[0].tparams);
    assert_eq!(m.tparams, ["T", "U", "P"]);
    assert_eq!(names(&s, "T", &m), "type parameter");
    assert_eq!(names(&s, "P", &m), "type parameter");
    // The class's context is unchanged.
    assert_eq!(names(&s, "P", &cx), "class .P");

    // A type parameter is no declaration.
    let t = path("T");
    assert!(s.resolve_decl(&t, &cx).is_none());
    assert!(s.inside(&t, &cx).is_none());
    assert_eq!(s.lib_of(&t, &cx), None);
    assert_eq!(s.absolute_path(&t, &cx), t);
    assert_eq!(s.resolve_decl(&t, &top()).unwrap().0, loc(None, &["T"]));
}

#[test]
fn an_associated_type_shadows_a_declaration() {
    let ir = parse(SCOPED);
    let s = Symbols::new(&ir);
    let i = class(&ir, "I");
    let cx = top().with_class(i);
    assert_eq!(cx.tparams, ["U"]);
    assert_eq!(names(&s, "U", &cx), "type parameter");
    assert_eq!(names(&s, "P", &cx), "associated type");
    assert_eq!(names(&s, ".P", &cx), "class .P");
    assert_eq!(names(&s, "PA", &cx), "class .PA");

    let assoc = cx.assoc(&path("P")).unwrap();
    assert_eq!(assoc.name, "P");
    assert_eq!(assoc.param, "U");
    assert_eq!(assoc.rows.len(), 2);
    assert!(cx.assoc(&path(".P")).is_none());
    assert!(cx.assoc(&path("U")).is_none());
    assert!(cx.assoc(&path("PA")).is_none());
    assert!(top().assoc(&path("P")).is_none());

    // An associated type is no declaration either.
    assert!(s.resolve_decl(&path("P"), &cx).is_none());
    assert_eq!(s.absolute_path(&path("P"), &cx), path("P"));

    // A member's type parameter of the same name comes first.
    let pick = i.members.iter().find(|m| !m.tparams.is_empty()).unwrap();
    let m = cx.with_tparams(&pick.tparams);
    assert_eq!(names(&s, "P", &m), "type parameter");
    assert!(m.assoc(&path("P")).is_none());

    // Another class's context has its own associated types, not these.
    let other = cx.with_class(class(&ir, "Box"));
    assert_eq!(other.tparams, ["U", "T"]);
    assert_eq!(names(&s, "P", &other), "class .P");
}

#[test]
fn err_is_built_in_unless_declared() {
    let ir = parse("class C {}\nnamespace N { class D {} }");
    let s = Symbols::new(&ir);
    assert!(matches!(s.resolve(&Path::err(), &top()), Some(Target::Err)));
    assert_eq!(names(&s, "err", &at(None, &["N"])), "built-in err");
    assert_eq!(names(&s, "err", &at(Some("m"), &[])), "built-in err");
    // The built-in is no declaration, and only the bare name is it.
    assert!(s.resolve_decl(&Path::err(), &top()).is_none());
    assert!(s.inside(&Path::err(), &top()).is_none());
    assert_eq!(s.absolute_path(&Path::err(), &top()), Path::err());
    assert_eq!(names(&s, ".err", &top()), "nothing");
    assert_eq!(names(&s, "N.err", &top()), "nothing");
    assert!(s.resolve(&Path::never(), &top()).is_none());

    let e = [TypeParam {
        name: "err".into(),
        bound: None,
        default: None,
    }];
    assert_eq!(names(&s, "err", &top().with_tparams(&e)), "type parameter");

    let ir = parse("enum err { @fallback E(Str); }\nnamespace N { class err {} }");
    let s = Symbols::new(&ir);
    assert_eq!(names(&s, "err", &top()), "enum .err");
    assert_eq!(names(&s, ".err", &top()), "enum .err");
    assert_eq!(names(&s, "err", &at(None, &["N"])), "class .N.err");
}

const STD: &str = "ir 1;
lib std;
class Date {
  getTime(): f64;
}
class Error {}
type Stamp = Date;
type Stamps = arr<Stamp>;
namespace Intl {
  class Collator {}
  type Dates = arr<Date>;
}
";

const DOM: &str = "ir 1;
lib dom;
with std;
with missing;
class Error {}
class Node {}
type Failure = Error;
type When = Date;
";

const USER: &str = "ir 1;
with std;
with dom;
class Date {}
interface Event {
  get t(): Date;
}
namespace Intl {
  class Mine {}
}
";

fn libs() -> (Ir, Ir, Ir) {
    let read = |src: &str| text::parse(src).unwrap_or_else(|e| panic!("{e}\n{src}"));
    (read(USER), read(STD), read(DOM))
}

#[test]
fn the_libs_of_an_ir_are_those_its_with_names() {
    let (ir, std, dom) = libs();
    let supplied = [dom.clone(), std.clone()];
    let found = libs_for(&ir, &supplied).unwrap();
    let found: Vec<_> = found.iter().map(|l| l.lib.as_deref().unwrap()).collect();
    assert_eq!(found, ["std", "dom"]);
    assert_eq!(libs_for(&ir, &supplied[1..]).unwrap_err(), ["dom"]);
    assert_eq!(libs_for(&dom, &supplied).unwrap_err(), ["missing"]);
    assert!(libs_for(&std, &[]).unwrap().is_empty());
}

#[test]
fn the_ir_shadows_a_lib_for_its_own_paths_alone() {
    let (ir, std, dom) = libs();
    let s = Symbols::with_libs(&ir, &[&std, &dom]);
    assert_eq!(s.lib_name(0), Some("std"));
    assert_eq!(s.lib_name(1), Some("dom"));
    assert_eq!(s.lib_name(2), None);

    // The IR's own, then each lib's in order.
    assert_eq!(declared_by(&s, "Date", &top()), "the IR");
    assert_eq!(declared_by(&s, "Event", &top()), "the IR");
    assert_eq!(declared_by(&s, "Error", &top()), "std");
    assert_eq!(declared_by(&s, "Node", &top()), "dom");
    assert_eq!(declared_by(&s, "Intl.Mine", &top()), "the IR");
    assert_eq!(declared_by(&s, "Intl.Collator", &top()), "std");
    assert_eq!(declared_by(&s, "Collator", &at(None, &["Intl"])), "std");
    assert_eq!(declared_by(&s, "Nope", &top()), "nothing");

    // A lib's paths name its own, then those of the libs its `with`
    // names, and never the IR's.
    assert_eq!(declared_by(&s, "Date", &in_lib(0)), "std");
    assert_eq!(declared_by(&s, "Event", &in_lib(0)), "nothing");
    assert_eq!(declared_by(&s, "Intl.Mine", &in_lib(0)), "nothing");
    assert_eq!(declared_by(&s, "Node", &in_lib(0)), "nothing");
    assert_eq!(declared_by(&s, "Error", &in_lib(0)), "std");
    assert_eq!(declared_by(&s, "Error", &in_lib(1)), "dom");
    assert_eq!(declared_by(&s, "Date", &in_lib(1)), "std");
    assert_eq!(declared_by(&s, "Event", &in_lib(1)), "nothing");
    // A rooted path too.
    assert_eq!(declared_by(&s, ".Date", &top()), "the IR");
    assert_eq!(declared_by(&s, ".Date", &in_lib(1)), "std");
    assert_eq!(declared_by(&s, ".Event", &in_lib(0)), "nothing");

    // The declaration found is that IR's.
    let date = |cx: &Context<'_>| match s.resolve_decl(&path("Date"), cx) {
        Some((_, TypeDecl::Class(c))) => c.members.len(),
        _ => panic!("Date is a class"),
    };
    assert_eq!(date(&top()), 0);
    assert_eq!(date(&in_lib(0)), 1);
}

#[test]
fn a_lib_declaration_reads_in_its_lib() {
    let (ir, std, dom) = libs();
    let s = Symbols::with_libs(&ir, &[&std, &dom]);

    let inside = s.inside(&path("Stamp"), &top()).unwrap();
    assert_eq!(inside.lib, Some(0));
    assert_eq!(inside.module, None);
    assert!(inside.namespace.is_empty());
    assert_eq!(declared_by(&s, "Date", &inside), "std");

    let inside = s.inside(&path("Intl.Dates"), &top()).unwrap();
    assert_eq!(inside.lib, Some(0));
    assert_eq!(inside.namespace, ["Intl"]);
    assert_eq!(declared_by(&s, "Collator", &inside), "std");
    assert_eq!(declared_by(&s, "Mine", &inside), "nothing");

    let inside = s.inside(&path("When"), &top()).unwrap();
    assert_eq!(inside.lib, Some(1));
    assert_eq!(declared_by(&s, "Date", &inside), "std");
    assert_eq!(declared_by(&s, "Error", &inside), "dom");

    // The IR's own reads in the IR.
    let inside = s.inside(&path("Intl.Mine"), &top()).unwrap();
    assert_eq!(inside.lib, None);
    assert_eq!(inside.namespace, ["Intl"]);
    assert_eq!(declared_by(&s, "Date", &inside), "the IR");
    assert!(s.inside(&path("Nope"), &top()).is_none());
}

#[test]
fn a_shared_location_is_pinned_to_its_lib() {
    let (ir, std, dom) = libs();
    let s = Symbols::with_libs(&ir, &[&std, &dom]);
    let lib = |n: usize, name: &str| Path {
        base: Base::Lib(n, None),
        segments: vec![name.to_string()],
    };

    // Only one IR declares these.
    assert_eq!(s.absolute_path(&path("Node"), &top()), path(".Node"));
    assert_eq!(s.absolute_path(&path("Stamp"), &top()), path(".Stamp"));
    assert_eq!(s.absolute_path(&path("Stamp"), &in_lib(0)), path(".Stamp"));
    assert_eq!(
        s.absolute_path(&path("Collator"), &at(None, &["Intl"])),
        path(".Intl.Collator")
    );

    // The IR's own is never pinned; a lib's that another declares is.
    assert_eq!(s.absolute_path(&path("Date"), &top()), path(".Date"));
    assert_eq!(s.absolute_path(&path("Date"), &in_lib(0)), lib(0, "Date"));
    assert_eq!(s.absolute_path(&path("Date"), &in_lib(1)), lib(0, "Date"));
    assert_eq!(s.absolute_path(&path("Error"), &top()), lib(0, "Error"));
    assert_eq!(s.absolute_path(&path("Error"), &in_lib(0)), lib(0, "Error"));
    assert_eq!(s.absolute_path(&path("Error"), &in_lib(1)), lib(1, "Error"));

    // A pinned path names its lib's declaration from any context, and
    // prints as the rooted path it stands for.
    for cx in [top(), in_lib(0), in_lib(1), at(Some("m"), &["Intl"])] {
        assert_eq!(declared_by_path(&s, &lib(0, "Date"), &cx), Some(0));
        assert_eq!(declared_by_path(&s, &lib(0, "Error"), &cx), Some(0));
        assert_eq!(declared_by_path(&s, &lib(1, "Error"), &cx), Some(1));
        assert!(s.resolve(&lib(1, "Date"), &cx).is_none());
        assert!(s.resolve(&lib(7, "Date"), &cx).is_none());
    }
    assert_eq!(text::print_path(&lib(0, "Date")), ".Date");

    // An alias of a lib unfolds to what the lib names.
    let named = |path: Path| Type::Named(TypeRef { path, args: vec![] });
    let (alias, t) = s.unfold(&type_ref("Stamp"), &top()).unwrap();
    assert_eq!(alias, path(".Stamp"));
    assert_eq!(t, named(lib(0, "Date")));
    let (_, t) = s.unfold(&type_ref("Failure"), &top()).unwrap();
    assert_eq!(t, named(lib(1, "Error")));
    assert_eq!(s.head(&ty("When"), &top()), named(lib(0, "Date")));
    assert_eq!(show(&s.head(&ty("Stamps"), &top())), "arr<.Stamp>");
}

fn declared_by_path(s: &Symbols<'_>, path: &Path, cx: &Context<'_>) -> Option<usize> {
    s.resolve_decl(path, cx).expect("a declaration");
    s.lib_of(path, cx)
}

const PLACES: &str = r#"class X {}
class Box<T> {}
namespace A {
  class X {}
  class Y {}
  namespace B {
    class X {}
  }
}
module "m" {
  class X {}
  namespace A {
    class Z {}
  }
}
"#;

#[test]
fn an_absolute_path_names_the_same_declaration_from_anywhere() {
    let ir = parse(PLACES);
    let s = Symbols::new(&ir);
    let shadow = class(&ir, "Box");
    let x = [TypeParam {
        name: "X".into(),
        bound: None,
        default: None,
    }];
    let contexts = [
        top(),
        at(None, &["A"]),
        at(None, &["A", "B"]),
        at(Some("m"), &[]),
        at(Some("m"), &["A"]),
        top().with_class(shadow),
        at(None, &["A"]).with_tparams(&x),
    ];
    let paths = ["X", "Y", "A.X", "A.Y", "B.X", "A.Z", "Z", ".X", "\"m\".X"];
    let mut resolved = 0;
    for cx in &contexts {
        for p in paths {
            let p = path(p);
            let Some((at, _)) = s.resolve_decl(&p, cx) else {
                assert_eq!(s.absolute_path(&p, cx), p);
                continue;
            };
            resolved += 1;
            let absolute = s.absolute_path(&p, cx);
            assert_eq!(absolute, at.absolute());
            for other in &contexts {
                let (found, _) = s.resolve_decl(&absolute, other).unwrap();
                assert_eq!(found, at, "{absolute:?} from {other:?}");
            }
        }
    }
    assert_eq!(resolved, 43);

    let abs = |p: &str, cx: &Context<'_>| text::print_path(&s.absolute_path(&path(p), cx));
    assert_eq!(abs("X", &top()), ".X");
    assert_eq!(abs("X", &contexts[1]), ".A.X");
    assert_eq!(abs("X", &contexts[2]), ".A.B.X");
    assert_eq!(abs("Y", &contexts[2]), ".A.Y");
    assert_eq!(abs("X", &contexts[3]), "\"m\".X");
    assert_eq!(abs("Z", &contexts[4]), "\"m\".A.Z");
    assert_eq!(abs("Y", &contexts[4]), "Y");
    assert_eq!(abs("A.Y", &contexts[4]), ".A.Y");
    // A type parameter in scope, and a name nothing declares, stay.
    assert_eq!(abs("X", &contexts[6]), "X");
    assert_eq!(abs("Nope.X", &top()), "Nope.X");
}

#[test]
fn a_location_gives_its_context_and_its_path() {
    let nested = loc(Some("m"), &["A", "Z"]);
    let cx = nested.context();
    assert_eq!(cx.module, Some("m"));
    assert_eq!(cx.namespace, ["A"]);
    assert!(cx.tparams.is_empty() && cx.assoc.is_empty() && cx.lib.is_none());
    assert_eq!(nested.absolute(), path("\"m\".A.Z"));

    let global = loc(None, &["X"]);
    assert_eq!(global.context().module, None);
    assert!(global.context().namespace.is_empty());
    assert_eq!(global.absolute(), path(".X"));
}

#[test]
fn an_absolute_type_reads_from_anywhere() {
    let ir = parse(PLACES);
    let s = Symbols::new(&ir);
    let tu = [
        TypeParam {
            name: "T".into(),
            bound: None,
            default: None,
        },
        TypeParam {
            name: "U".into(),
            bound: None,
            default: None,
        },
    ];
    let cx = at(None, &["A"]).with_tparams(&tu);
    let subst = HashMap::from([("T", ty("arr<X>"))]);
    let abs = |src: &str| show(&s.absolute(&ty(src), &cx, &subst));

    assert_eq!(abs("X"), ".A.X");
    assert_eq!(abs("B.X?"), ".A.B.X?");
    assert_eq!(abs("Box<Y>[]"), ".Box<.A.Y>[]");
    assert_eq!(abs("(X, \"m\".X, .X)"), "(.A.X, \"m\".X, .X)");
    assert_eq!(abs("X | Y | str"), ".A.X | .A.Y | str");
    assert_eq!(
        abs("fn(arr<X>, ...arr<Y>) -> future<Y, X> throws X"),
        "fn(arr<.A.X>, ...arr<.A.Y>) -> future<.A.Y, .A.X> throws .A.X"
    );
    assert_eq!(abs("future<X>"), "future<.A.X>");
    // A parameter the substitution maps is replaced by its type as given;
    // any other stays, and so does a name nothing declares.
    assert_eq!(abs("fn(T) -> U"), "fn(arr<X>) -> U");
    assert_eq!(abs("Box<T>"), ".Box<arr<X>>");
    assert_eq!(abs("Nope<X>"), "Nope<.A.X>");
    assert_eq!(abs("f64"), "f64");
}

const ALIASES: &str = "class Event {}
class Box<T> {}
type Handler = fn(Event);
type Again = Handler;
type Pair<A, B = str> = (A, B);
type Same<A, B = A> = (A, B);
type Tree = fn(arr<Tree>) -> Tree?;
type A = B;
type B = A;
namespace Ns {
  class Inner {}
  type Wrap<T> = arr<T>;
  type Inners = Wrap<Inner>;
  type Boxed<T = Inner> = Box<T>;
  type Pick<T, U = Wrap<T>> = (U, Inner);
}
";

#[test]
fn an_alias_unfolds_once_to_a_type_that_reads_where_it_is_named() {
    let ir = parse(ALIASES);
    let s = Symbols::new(&ir);
    let unfold = |src: &str, cx: &Context<'_>| {
        let (alias, t) = s.unfold(&type_ref(src), cx)?;
        Some(format!("{} = {}", text::print_path(&alias), show(&t)))
    };
    let top = top();

    assert_eq!(unfold("Handler", &top).unwrap(), ".Handler = fn(.Event)");
    assert_eq!(unfold("Again", &top).unwrap(), ".Again = .Handler");
    assert_eq!(unfold("Event", &top), None);
    assert_eq!(unfold("Nope", &top), None);
    assert_eq!(unfold("err", &top), None);

    // Arguments, then defaults, then `Any`.
    assert_eq!(
        unfold("Pair<f64, bool>", &top).unwrap(),
        ".Pair = (f64, bool)"
    );
    assert_eq!(unfold("Pair<f64>", &top).unwrap(), ".Pair = (f64, str)");
    assert_eq!(unfold("Pair", &top).unwrap(), ".Pair = (Any, str)");
    assert_eq!(
        unfold("Pair<f64, bool, str>", &top).unwrap(),
        ".Pair = (f64, bool)"
    );
    // A default names an earlier parameter's argument.
    assert_eq!(unfold("Same<f64>", &top).unwrap(), ".Same = (f64, f64)");
    assert_eq!(
        unfold("Same<f64, str>", &top).unwrap(),
        ".Same = (f64, str)"
    );
    assert_eq!(unfold("Same", &top).unwrap(), ".Same = (Any, Any)");

    // The alias's own type is made absolute where it's declared.
    assert_eq!(
        unfold("Ns.Inners", &top).unwrap(),
        ".Ns.Inners = .Ns.Wrap<.Ns.Inner>"
    );
    assert_eq!(
        unfold("Ns.Boxed", &top).unwrap(),
        ".Ns.Boxed = .Box<.Ns.Inner>"
    );
    assert_eq!(
        unfold("Ns.Pick<f64>", &top).unwrap(),
        ".Ns.Pick = (.Ns.Wrap<f64>, .Ns.Inner)"
    );
    // An argument stays as it's written, in the context of the reference.
    let ns = at(None, &["Ns"]);
    assert_eq!(unfold("Wrap<Inner>", &ns).unwrap(), ".Ns.Wrap = arr<Inner>");
    assert_eq!(
        unfold("Pick<Inner>", &ns).unwrap(),
        ".Ns.Pick = (.Ns.Wrap<Inner>, .Ns.Inner)"
    );

    // A reference back into the alias stays a reference.
    assert_eq!(
        unfold("Tree", &top).unwrap(),
        ".Tree = fn(arr<.Tree>) -> .Tree?"
    );
}

#[test]
fn a_head_is_unfolded_until_it_is_no_alias() {
    let ir = parse(ALIASES);
    let s = Symbols::new(&ir);
    let head = |src: &str, cx: &Context<'_>| show(&s.head(&ty(src), cx));
    let top = top();

    assert_eq!(head("Again", &top), "fn(.Event)");
    assert_eq!(head("Ns.Inners", &top), "arr<.Ns.Inner>");
    assert_eq!(head("Inners", &at(None, &["Ns"])), "arr<.Ns.Inner>");
    assert_eq!(head("Ns.Boxed", &top), ".Box<.Ns.Inner>");
    assert_eq!(head("Ns.Pick<f64>", &top), "(.Ns.Wrap<f64>, .Ns.Inner)");
    // Only the head: what's inside, and under an empty, stays.
    assert_eq!(head("arr<Again>", &top), "arr<Again>");
    assert_eq!(head("Again?", &top), "Again?");
    assert_eq!(head("Event", &top), "Event");
    assert_eq!(head("f64", &top), "f64");
    // Aliases that never reach a type constructor aren't valid, and end.
    assert_eq!(head("A", &top), ".A");
}

const EMPTIES: &str = r#"class Foo {}
class Bar {}
type M = Foo?;
type N = Foo!;
type Both = Foo?!;
type MM = M;
type FooBar = Foo | Bar;
type Maybe = Foo | Bar?;
type Nulls = Foo! | Bar;
type Lits = "a" | "b";
type More = Lits | "c" | "a";
type LitOrNot = "a" | "b"?;
type R = "a" | R2;
type R2 = "b" | R;
"#;

#[test]
fn empties_read_from_the_outside_in_through_aliases() {
    let ir = parse(EMPTIES);
    let s = Symbols::new(&ir);
    let empties = |src: &str| {
        let (t, undefined, null) = s.empties(&ty(src), &top());
        let marks = match (undefined, null) {
            (true, true) => "?!",
            (true, false) => "?",
            (false, true) => "!",
            (false, false) => "",
        };
        format!("{}{marks}", show(&t))
    };

    assert_eq!(empties("Foo"), "Foo");
    assert_eq!(empties("Foo?"), "Foo?");
    assert_eq!(empties("Foo!"), "Foo!");
    assert_eq!(empties("Foo?!"), "Foo?!");
    assert_eq!(empties("M"), ".Foo?");
    assert_eq!(empties("MM"), ".Foo?");
    assert_eq!(empties("N"), ".Foo!");
    assert_eq!(empties("Both"), ".Foo?!");
    // A `!` over a `?` is both; a `!` under a `?` is gone.
    assert_eq!(empties("M!"), ".Foo?!");
    assert_eq!(empties("MM!"), ".Foo?!");
    assert_eq!(empties("N?"), ".Foo?");
    assert_eq!(empties("N!"), ".Foo!");
    assert_eq!(empties("Both?"), ".Foo?");
    // What isn't an empty at the head stays.
    assert_eq!(empties("arr<M>"), "arr<M>");

    // A union has its arms' empties, and is then its arms without them.
    assert_eq!(empties("Foo | Bar"), "Foo | Bar");
    assert_eq!(empties("Foo | Bar?"), "Foo | Bar?");
    assert_eq!(empties("Foo! | Bar"), "Foo | Bar!");
    assert_eq!(empties("Foo! | Bar?"), "Foo | Bar?");
    assert_eq!(empties("Foo | Bar?!"), "Foo | Bar?!");
    assert_eq!(empties("M | Bar"), ".Foo | Bar?");
    assert_eq!(empties("(Foo | Bar?)!"), "Foo | Bar?!");
    assert_eq!(empties("(Foo! | Bar)?"), "Foo | Bar?");
    // An alias of a union stays as written when the union has none.
    assert_eq!(empties("FooBar"), "FooBar");
    assert_eq!(empties("FooBar?"), "FooBar?");
    assert_eq!(empties("Maybe"), ".Foo | .Bar?");
    assert_eq!(empties("Nulls"), ".Foo | .Bar!");
    assert_eq!(empties("Nulls?"), ".Foo | .Bar?");
    assert_eq!(empties("LitOrNot"), "\"a\" | \"b\"?");
}

#[test]
fn a_union_reads_as_its_arms() {
    let ir = parse(EMPTIES);
    let s = Symbols::new(&ir);
    let union = |src: &str| {
        let Type::Union(arms) = ty(src) else {
            panic!("{src} is no union")
        };
        let (arms, undefined, null) = s.union(&arms, &top());
        let arms: Vec<String> = arms.iter().map(show).collect();
        let marks = match (undefined, null) {
            (true, true) => "?!",
            (true, false) => "?",
            (false, true) => "!",
            (false, false) => "",
        };
        format!("[{}]{marks}", arms.join(", "))
    };

    assert_eq!(union("Foo | Bar"), "[Foo, Bar]");
    // An arm's empties are the union's: `?!` if an arm has it, else `?`,
    // else `!`.
    assert_eq!(union("Foo | Bar?"), "[Foo, Bar]?");
    assert_eq!(union("Foo! | Bar"), "[Foo, Bar]!");
    assert_eq!(union("Foo! | Bar?"), "[Foo, Bar]?");
    assert_eq!(union("Foo?! | Bar"), "[Foo, Bar]?!");
    assert_eq!(union("M | N"), "[.Foo, .Foo]?");
    assert_eq!(union("Both | Bar"), "[.Foo, Bar]?!");

    // A union of string literals is its literals in its place, each
    // listed once, where it's first.
    assert_eq!(union("Lits | \"c\""), "[\"a\", \"b\", \"c\"]");
    assert_eq!(union("\"c\" | Lits | \"a\""), "[\"c\", \"a\", \"b\"]");
    assert_eq!(union("More | \"d\""), "[\"a\", \"b\", \"c\", \"d\"]");
    assert_eq!(
        union("(\"a\" | \"b\") | \"b\" | Foo"),
        "[\"a\", \"b\", Foo]"
    );
    assert_eq!(union("LitOrNot | Foo"), "[\"a\", \"b\", Foo]?");
    assert_eq!(union("\"a\" | \"a\" | 1 | 1"), "[\"a\", 1]");
    // Only literals are listed once.
    assert_eq!(union("Foo | Foo"), "[Foo, Foo]");

    // Any other union is one arm: as written through an alias, and as its
    // arms read where it's written in place.
    assert_eq!(union("FooBar | \"a\""), "[FooBar, \"a\"]");
    assert_eq!(union("(Foo | Bar) | \"a\""), "[Foo | Bar, \"a\"]");
    assert_eq!(
        union("(Foo | Lits) | \"a\""),
        "[Foo | \"a\" | \"b\", \"a\"]"
    );
    assert_eq!(union("Maybe | \"a\""), "[.Foo | .Bar, \"a\"]?");

    // A union alias that reaches itself is an arm there, and no union.
    assert_eq!(union("R | \"c\""), "[R, \"c\"]");
    assert_eq!(union("\"a\" | R2"), "[\"a\", R2]");
}

const RECURSION: &str = "class C {}
type Flat = arr<f64>;
type Tree = fn(arr<Tree>) -> Tree?;
type Next<T> = fn(Next<T>, T);
type Flip<A, B> = fn(Flip<B, A>);
type Grow<T> = fn(Grow<arr<T>>);
type Id<X> = X;
type Same<T> = fn(Same<Id<T>>);
type Swap<T, U> = fn(Swap<U, arr<T>>);
type Fix<T> = fn(Fix<arr<f64>>);
type Ping = fn(Pong);
type Pong = fn(Ping);
type Up<T> = fn(Down<arr<T>>);
type Down<T> = fn(Up<T>);
type Dflt<T, U = arr<T>> = fn(Dflt<U>);
type Use = Grow<f64>;
namespace Ns {
  type Grow<T> = fn(Grow<T?>);
  type Wide<T> = fn(Wide<(T, T)>);
}
";

#[test]
fn an_alias_is_recursive_when_it_reaches_itself() {
    let ir = parse(RECURSION);
    let s = Symbols::new(&ir);
    let recursive = |name: &str| s.recursive(&loc(None, &[name]));
    for name in [
        "Tree", "Next", "Flip", "Grow", "Same", "Swap", "Fix", "Ping", "Pong", "Up", "Down", "Dflt",
    ] {
        assert!(recursive(name), "{name}");
    }
    for name in ["Flat", "Id", "Use", "C", "Nope"] {
        assert!(!recursive(name), "{name}");
    }
    assert!(s.recursive(&loc(None, &["Ns", "Grow"])));
    assert!(!s.recursive(&loc(Some("m"), &["Tree"])));
}

#[test]
fn a_recursion_grows_when_a_parameter_feeds_itself_nested() {
    let ir = parse(RECURSION);
    let s = Symbols::new(&ir);
    let grows = |name: &str| s.grows(&loc(None, &[name]));
    for name in ["Grow", "Swap", "Up", "Down", "Dflt"] {
        assert!(grows(name), "{name}");
    }
    for name in [
        "Tree", "Next", "Flip", "Same", "Fix", "Ping", "Pong", "Flat", "Id", "Use", "C", "Nope",
    ] {
        assert!(!grows(name), "{name}");
    }
    // An argument that is the parameter under an empty isn't nested.
    assert!(!s.grows(&loc(None, &["Ns", "Grow"])));
    assert!(s.grows(&loc(None, &["Ns", "Wide"])));
    // Asking again answers the same.
    assert!(grows("Up") && grows("Down") && !grows("Flip"));
}

#[test]
fn a_reference_to_a_growing_alias_reads_erased() {
    let ir = parse(RECURSION);
    let s = Symbols::new(&ir);
    let grown = |src: &str, cx: &Context<'_>| s.grown(&type_ref(src), cx).map(Type::Named);
    let top = top();

    assert_eq!(grown("Grow<f64>", &top), Some(ty("Grow<Any>")));
    assert_eq!(grown("Grow<arr<C>>", &top), Some(ty("Grow<Any>")));
    assert_eq!(grown("Grow", &top), Some(ty("Grow<Any>")));
    assert_eq!(grown(".Grow<f64>", &top), Some(ty(".Grow<Any>")));
    assert_eq!(grown("Swap<f64, str>", &top), Some(ty("Swap<Any, Any>")));
    assert_eq!(grown("Dflt<f64>", &top), Some(ty("Dflt<Any, Any>")));
    // One written so already, and any other reference, is left.
    assert_eq!(grown("Grow<Any>", &top), None);
    assert_eq!(grown("Swap<Any, Any>", &top), None);
    assert_eq!(grown("Next<f64>", &top), None);
    assert_eq!(grown("Flip<f64, str>", &top), None);
    assert_eq!(grown("Use", &top), None);
    assert_eq!(grown("C", &top), None);
    assert_eq!(grown("Nope<f64>", &top), None);
    // The alias is the one the path names where it's written.
    let ns = at(None, &["Ns"]);
    assert_eq!(grown("Grow<f64>", &ns), None);
    assert_eq!(grown(".Grow<f64>", &ns), Some(ty(".Grow<Any>")));
    assert_eq!(grown("Wide<f64>", &ns), Some(ty("Wide<Any>")));
}

const RENAMED: &str = r#"@js(name = "Real") class Escaped {}
class Plain {}
@js(name = "NS") namespace Ns_ {
  class A {}
  @js(name = "Inner") namespace In_ {
    @js(name = "B") enum B_ { X; }
  }
}
namespace Ns_ {
  @js(name = "T") type T_ = A;
}
namespace Late {
  class L {}
}
@js(name = "LATE") namespace Late {}
@js(name = "First") namespace Twice {}
@js(name = "Second") namespace Twice {
  class C {}
}
module "m" {
  @js(name = "X") class X_ {}
  @js(name = "N") namespace Ns_ {
    class D {}
  }
}
"#;

#[test]
fn a_js_path_has_each_segments_js_name() {
    let ir = parse(RENAMED);
    let s = Symbols::new(&ir);
    let js = |module: Option<&str>, path: &[&str]| {
        let path: Vec<String> = path.iter().map(|s| s.to_string()).collect();
        s.js_path(module, &path).join(".")
    };

    assert_eq!(js(None, &["Escaped"]), "Real");
    assert_eq!(js(None, &["Plain"]), "Plain");
    assert_eq!(js(None, &["Ns_"]), "NS");
    assert_eq!(js(None, &["Ns_", "A"]), "NS.A");
    assert_eq!(js(None, &["Ns_", "In_", "B_"]), "NS.Inner.B");
    // A namespace declared in parts is renamed by any of them, the first
    // that renames it.
    assert_eq!(js(None, &["Ns_", "T_"]), "NS.T");
    assert_eq!(js(None, &["Late", "L"]), "LATE.L");
    assert_eq!(js(None, &["Twice", "C"]), "First.C");
    // A module's names are its own.
    assert_eq!(js(Some("m"), &["X_"]), "X");
    assert_eq!(js(Some("m"), &["Ns_", "D"]), "N.D");
    assert_eq!(js(None, &["X_"]), "X_");
    assert_eq!(js(Some("m"), &["Escaped"]), "Escaped");
    // A path nothing declares keeps its names, under those that are.
    assert_eq!(js(None, &["Ns_", "Nope", "B_"]), "NS.Nope.B_");
    assert_eq!(js(None, &[]), "");
}

#[test]
fn a_js_name_is_its_own_irs() {
    let read = |src: &str| text::parse(src).unwrap_or_else(|e| panic!("{e}\n{src}"));
    let lib = read(
        "ir 1;\nlib std;\n@js(name = \"D\") class Date {}\n@js(name = \"E\") class Error {}\n\
         @js(name = \"INTL\") namespace Intl { @js(name = \"C\") class Collator {} }\n\
         @js(name = \"TEMPORAL\") namespace Temporal { class Now {} }\n",
    );
    let ir = read(
        "ir 1;\nwith std;\nclass Date {}\nnamespace Intl { class Mine {} }\n\
         @js(name = \"Mine\") namespace Temporal { class Own {} }\n",
    );
    let s = Symbols::with_libs(&ir, &[&lib]);
    let js = |path: &[&str], lib: Option<usize>| {
        let path: Vec<String> = path.iter().map(|s| s.to_string()).collect();
        s.js_path_in(None, &path, lib).join(".")
    };

    // The first IR to declare a type names it.
    assert_eq!(js(&["Date"], None), "Date");
    assert_eq!(js(&["Date"], Some(0)), "D");
    assert_eq!(js(&["Error"], None), "E");
    // A namespace is every IR's that declares a part of it: the first
    // that renames it names it.
    assert_eq!(js(&["Intl", "Mine"], None), "INTL.Mine");
    assert_eq!(js(&["Intl", "Collator"], None), "INTL.C");
    assert_eq!(js(&["Temporal", "Now"], None), "Mine.Now");
    assert_eq!(js(&["Temporal", "Now"], Some(0)), "TEMPORAL.Now");
    assert_eq!(js(&["Temporal", "Own"], Some(0)), "TEMPORAL.Own");
}

/// A struct is a type of its scope, named as a class or an enum is, and
/// an alias of one unfolds to its path.
#[test]
fn a_struct_is_named_where_it_is_declared() {
    let ir = parse(
        "struct Point { x: f64; }
type P = Point;
namespace geo {
  struct Point { lat: f64; }
  struct Line { from: Point; to: .Point; }
  type Ends = (Point, P);
}
module \"m\" {
  struct Point { z: f64; }
}",
    );
    let s = Symbols::new(&ir);
    assert_eq!(names(&s, "Point", &top()), "struct .Point");
    assert_eq!(names(&s, "geo.Point", &top()), "struct .geo.Point");
    assert_eq!(names(&s, "geo.Line", &top()), "struct .geo.Line");
    assert_eq!(names(&s, "P", &top()), "type .P");
    // A field is no declaration, and a struct no scope.
    assert_eq!(names(&s, "Point.x", &top()), "nothing");
    let geo = at(None, &["geo"]);
    assert_eq!(names(&s, "Point", &geo), "struct .geo.Point");
    assert_eq!(names(&s, ".Point", &geo), "struct .Point");
    let m = at(Some("m"), &[]);
    assert_eq!(names(&s, "Point", &m), "struct \"m\".Point");
    assert_eq!(names(&s, ".Point", &m), "struct .Point");
    assert_eq!(declared_by(&s, "Point", &top()), "the IR");

    // Its fields are read in its own scope.
    let inside = s.inside(&path("geo.Line"), &top()).unwrap();
    assert_eq!(names(&s, "Point", &inside), "struct .geo.Point");
    let head = |src: &str, cx: &Context<'_>| text::print_type(&s.head(&ty(src), cx));
    assert_eq!(head("P", &top()), ".Point");
    assert_eq!(head("P", &geo), ".Point");
    assert_eq!(head("geo.Ends", &top()), "(.geo.Point, .P)");
}
