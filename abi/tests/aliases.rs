//! Type aliases (IR.md §3): keys spell through them but for a back-edge,
//! validation keeps recursion behind a type constructor, and layouts
//! reach a function back-edge lazily.

use ts_gen_abi::ir::*;
use ts_gen_abi::key::Keys;
use ts_gen_abi::layout::{Flow, Kind, Layouts, ValType};
use ts_gen_abi::profile::Profile;
use ts_gen_abi::resolve::{Context, Location};
use ts_gen_abi::text;
use ts_gen_abi::validate;

fn parse(src: &str) -> Ir {
    let src = format!("ir 1;\n{src}");
    text::parse(&src).unwrap_or_else(|e| panic!("{e}\n{src}"))
}

fn keys(src: &str) -> Vec<String> {
    let ir = parse(src);
    let keys = Keys::new(&ir);
    keys.members().into_iter().map(|k| k.key).collect()
}

fn errors(src: &str) -> Vec<String> {
    let ir = parse(src);
    match validate::validate(&ir) {
        Ok(()) => Vec::new(),
        Err(es) => es.iter().map(|e| e.to_string()).collect(),
    }
}

const SRC: &str = r#"class Event {}
type Handler = fn(Event);
type Pair<A, B = str> = (A, B);
type Next<T> = fn(Next<T>, T);
type Tree = fn(arr<Tree>) -> Tree?;
namespace Ns {
  class Inner {}
  type Wrap<T> = arr<T>;
  type Inners = Wrap<Inner>;
}
module "m" {
  class Thing {}
  type Things = arr<Thing>;
  export { Thing, Things };
}
on(h: Handler);
pair(p: Pair<f64>, q: Pair<f64, Event>);
next(n: Next<f64>);
tree(t: Tree);
inners(i: Ns.Inners, w: Ns.Wrap<Ns.Inner>);
things(t: "m".Things);
"#;

#[test]
fn aliases_round_trip() {
    let ir = parse(SRC);
    assert_eq!(parse(text::print(&ir).trim_start_matches("ir 1;\n")), ir);
    assert!(text::print(&ir).contains("type Pair<A, B = str> = (A, B);"));
    assert_eq!(errors(SRC), Vec::<String>::new());
}

#[test]
fn keys_spell_the_expansion() {
    assert_eq!(
        keys(SRC),
        [
            "on(fn(Event))",
            "pair((f64,str),(f64,Event))",
            "next(fn(Next<f64>,f64))",
            "tree(fn(arr<Tree>)->Tree?)",
            "inners(arr<Ns.Inner>,arr<Ns.Inner>)",
            "things(arr<\"m\".Thing>)",
        ]
    );
}

#[test]
fn a_back_edge_lays_out_afresh() {
    let ir = parse(SRC);
    let p = Profile::parse("all-gc").unwrap();
    let l = Layouts::new(&ir, &p);
    let t = Type::named(["Next"]);
    let t = Type::Named(TypeRef {
        args: vec![Type::Scalar(Scalar::F64)],
        ..match t {
            Type::Named(r) => r,
            _ => unreachable!(),
        }
    });
    let r = l.repr(&t, &Context::default(), Flow::ToLang).unwrap();
    assert_eq!(r.ty, "fn(Next<f64>,f64)");
    let Kind::Fn { sig, .. } = &r.kind else {
        panic!("{r:?}")
    };
    let back = &sig.params[0];
    assert_eq!(back.ty, "fn(Next<f64>,f64)");
    assert!(matches!(
        back.kind,
        Kind::Rec {
            flow: Flow::ToJs,
            ..
        }
    ));
    let again = l.rec(back).unwrap();
    assert!(matches!(
        again.kind,
        Kind::Fn {
            provided: Some(_),
            ..
        }
    ));
    assert_eq!(l.wire(back).unwrap(), l.wire(&again).unwrap());
}

/// The function types the last member's first parameter reaches through
/// its first parameter's back-edges. `"recs"` and the bridge list them
/// all, so they have to end.
fn reached(src: &str) -> Vec<String> {
    let ir = parse(src);
    assert_eq!(errors(src), Vec::<String>::new(), "{src}");
    let p = Profile::parse("all-gc").unwrap();
    let l = Layouts::new(&ir, &p);
    let Some(Decl::Member(m)) = ir.items.last() else {
        panic!("{src}")
    };
    let cx = Context::default();
    let mut r = l.repr(&m.params[0].ty, &cx, Flow::ToLang).unwrap();
    let mut seen = Vec::new();
    while !seen.contains(&r.ty) {
        assert!(seen.len() < 8, "{src}: no end to {seen:?}");
        seen.push(r.ty.clone());
        let Kind::Fn { sig, .. } = &r.kind else {
            panic!("{r:?}")
        };
        r = l.rec(&sig.params[0]).unwrap();
    }
    seen
}

#[test]
fn back_edges_reach_finitely_many_types() {
    let next = reached("type Next<T> = fn(Next<T>, T);\nnext(n: Next<f64>);");
    assert_eq!(next, ["fn(Next<f64>,f64)"]);
    let flip = reached("type Flip<A, B> = fn(Flip<B, A>);\nflip(f: Flip<str, f64>);");
    assert_eq!(flip, ["fn(Flip<f64,str>)", "fn(Flip<str,f64>)"]);
    let grow = reached("type Grow<T> = fn(Grow<arr<T>>);\ngrow(g: Grow<str>);");
    assert_eq!(grow, ["fn(Grow<Any>)"]);
    let ab = reached("type A<T> = fn(B<arr<T>>);\ntype B<T> = fn(A<T>);\nab(a: A<str>);");
    assert_eq!(ab, ["fn(fn(A<Any>))", "fn(fn(B<Any>))"]);
    let feed = reached("type Feed<T> = fn(Feed<arr<T>>, T);\nfeed(f: Feed<str>);");
    assert_eq!(feed, ["fn(Feed<Any>,str)", "fn(Feed<Any>,Any)"]);
}

/// The aliases whose recursion grows (§3).
fn grows(src: &str) -> Vec<String> {
    let ir = parse(src);
    assert_eq!(errors(src), Vec::<String>::new(), "{src}");
    let keys = Keys::new(&ir);
    let aliases = ir.items.iter().filter_map(|d| match d {
        Decl::Alias(a) => Some(a.name.clone()),
        _ => None,
    });
    let grows = |name: &String| {
        keys.symbols.grows(&Location {
            module: None,
            path: vec![name.clone()],
        })
    };
    aliases.filter(grows).collect()
}

#[test]
fn a_recursion_cycles_or_grows() {
    let none = Vec::<String>::new();
    // The rows of §3.
    assert_eq!(grows("type Flip<A, B> = fn(Flip<B, A>);"), none);
    assert_eq!(grows("type Grow<T> = fn(Grow<arr<T>>);"), ["Grow"]);
    assert_eq!(
        grows("type Id<X> = X;\ntype Same<T> = fn(Same<Id<T>>);"),
        none
    );
    assert_eq!(grows("type Swap<T, U> = fn(Swap<U, arr<T>>);"), ["Swap"]);
    assert_eq!(grows("type Fix<T> = fn(Fix<arr<f64>>);"), none);
    // An empty isn't another type, and an alias in an argument reads as
    // its type: one that nests, and one that drops its argument.
    assert_eq!(grows("type Opt<T> = fn(Opt<T?>, Opt<T!>);"), none);
    assert_eq!(
        grows("type Box<X> = arr<X>;\ntype G<T> = fn(G<Box<T>>);"),
        ["G"]
    );
    assert_eq!(
        grows("type K<X> = f64;\ntype C<T> = fn(C<K<arr<T>>>);"),
        none
    );
    // Each kind of type an argument nests a parameter in.
    for arg in ["(T, f64)", "fn(T)", "fn() -> T", "Arr<T>", "G<T>", "C<T>"] {
        let src = format!("class C<T> {{}}\ntype G<T> = fn(G<{arg}>);");
        assert_eq!(grows(&src), ["G"], "{src}");
    }
    // A default is an argument too.
    assert_eq!(grows("type D<T, U = arr<T>> = fn(D<U>);"), ["D"]);
    assert_eq!(grows("type D<T, U = arr<f64>> = fn(D<U>);"), none);
    // A chain of feeds through several aliases, with one nested.
    assert_eq!(
        grows("type A<T> = fn(B<arr<T>>);\ntype B<T> = fn(A<T>);"),
        ["A", "B"]
    );
    assert_eq!(
        grows("type A<T> = fn(B<T>);\ntype B<U> = fn(A<U>, A<arr<f64>>);"),
        none
    );
    // A nested feed that no chain brings back.
    assert_eq!(grows("type P<T, U> = fn(P<T, arr<T>>, U);"), none);
    // An alias that names a growing one, and isn't of its recursion.
    assert_eq!(
        grows("type Grow<T> = fn(Grow<arr<T>>);\ntype H<T> = fn(Grow<T>, H<T>);"),
        ["Grow"]
    );
}

/// A reference to a growing alias is its instantiation, and its
/// back-edge the erased reading (§13): each type parameter `Any`, under a
/// key that spells the reference.
#[test]
fn a_growing_back_edge_reads_erased() {
    let src = "type Grow<T> = fn(Grow<arr<T>>);
type Feed<T> = fn(T, Feed<arr<T>>?) -> T;
type Next<T> = fn(Next<T>, T) -> T;
type Held<T> = fn(Grow<T>, Held<T>);
grow(g: Grow<f64>, again: Grow<arr<f64>>);
feed(f: Feed<f64>): Feed<str>;
next(n: Next<f64>);
held(h: Held<f64>, a: arr<Grow<str>>);
";
    assert_eq!(errors(src), Vec::<String>::new());
    assert_eq!(
        keys(src),
        [
            "grow(fn(Grow<arr<f64>>),fn(Grow<arr<arr<f64>>>))",
            "feed(fn(f64,Feed<arr<f64>>?)->f64)",
            "next(fn(Next<f64>,f64)->f64)",
            "held(fn(fn(Grow<arr<f64>>),Held<f64>),arr<fn(Grow<arr<str>>)>)",
        ]
    );
    let ir = parse(src);
    let p = Profile::parse("all-linear").unwrap();
    let l = Layouts::new(&ir, &p);
    let members = l.keys.members();
    let names = |i: usize| {
        let sig = l.member(&members[i], &[]).unwrap();
        let all = sig.params.iter().chain(&sig.results);
        all.map(|p| p.repr.name().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(names(0), ["fn(Grow<Any>)", "fn(Grow<Any>)"]);
    assert_eq!(
        names(1),
        ["fn(f64,Feed<Any>?)->f64", "fn(str,Feed<Any>?)->str"]
    );
    assert_eq!(names(2), ["fn(Next<f64>,f64)->f64"]);
    assert_eq!(
        names(3),
        ["fn(fn(Grow<Any>),Held<f64>)", "arr<fn(Grow<Any>)>"]
    );
    // The instantiation's own values are typed, and the back-edge's are
    // boxes: it is the one function type, whose back-edge is itself.
    let feed = &l.member(&members[1], &[]).unwrap().params[0].repr;
    let Kind::Fn { sig, .. } = &feed.kind else {
        panic!("{feed:?}")
    };
    let back = &sig.params[1];
    assert_eq!(back.ty, "(fn(Any,Feed<Any>?)->Any)?");
    assert_eq!(back.fn_name(), "fn(Any,Feed<Any>?)->Any");
    let Kind::Fn { sig, .. } = l.rec(back).unwrap().kind else {
        panic!("{back:?}")
    };
    assert_eq!(sig.params[1].ty, back.ty);
    assert_eq!(l.wire(&sig.params[0]).unwrap(), [ValType::EXTERNREF]);
    let core = |r| l.fn_op(r).unwrap().core().to_string();
    assert_eq!(core(feed), "(i32, f64, externref) -> (f64)");
    assert_eq!(core(back), "(externref, externref, i32) -> (externref)");
    // An operation is laid out from its name: the erased one, and an
    // instantiation spelled as a key spells it, a level further.
    for (name, nested) in [
        ("fn(Any,Feed<Any>?)->Any", "fn(Any,Feed<Any>?)->Any"),
        ("fn(f64,Feed<Any>?)->f64", "fn(Any,Feed<Any>?)->Any"),
        (
            "fn(f64,Feed<arr<f64>>?)->f64",
            "fn(arr<f64>,Feed<Any>?)->arr<f64>",
        ),
    ] {
        let Type::Fn(f) = text::parse_type(name).unwrap() else {
            panic!("{name}")
        };
        let sig = l.call_import(&f, &Context::default()).unwrap();
        assert_eq!(sig.params[2].repr.fn_name(), nested, "{name}");
    }
}

/// A union is laid out from its name too (§8), so its name spells a
/// growing back-edge as its arm's does.
#[test]
fn a_union_names_a_growing_back_edge_erased() {
    let src = "type Grow<T> = fn(Grow<arr<T>>);
type Feed<T> = fn(Feed<arr<T>> | str);
pick(x: str | Grow<f64>, f: Feed<f64>);
";
    assert_eq!(errors(src), Vec::<String>::new());
    assert_eq!(
        keys(src),
        ["pick(str|fn(Grow<arr<f64>>),fn(Feed<arr<f64>>|str))"]
    );
    let ir = parse(src);
    let p = Profile::parse("all-linear").unwrap();
    let l = Layouts::new(&ir, &p);
    let sig = l.member(&l.keys.members()[0], &[]).unwrap();
    let named = |r: &ts_gen_abi::layout::Repr| {
        let Kind::Enum { layout, .. } = &r.kind else {
            panic!("{r:?}")
        };
        assert_eq!(layout.path, r.ty);
        layout.path.clone()
    };
    assert_eq!(named(&sig.params[0].repr), "str|fn(Grow<Any>)");
    let Kind::Fn { sig: feed, .. } = &sig.params[1].repr.kind else {
        panic!("{sig:?}")
    };
    assert_eq!(named(&feed.params[0]), "fn(Feed<Any>|str)|str");
}

#[test]
fn recursion_lays_out_or_is_invalid() {
    for src in [
        "type List = arr<List>;",
        "type A = (i32, A?);",
        "type A = future<A>;",
        "type A = fn(A)?;",
        "type A = fn(B);\ntype B = arr<A>;",
    ] {
        let es = errors(src);
        assert!(
            es.iter().any(|e| e.contains("isn't a function type")),
            "{src}: {es:?}"
        );
    }
    let es = errors("type Next<T> = fn(Next<T>, T);\nclass D<T> { run(n: Next<T>); }");
    assert!(
        es.iter()
            .any(|e| e.contains("recurses over a type parameter")),
        "{es:?}"
    );
    let src = "type Next<T> = fn(Next<T>, T);\ntype P<T> = (T, Next<f64>);\nclass D<T> { run(n: Next<f64>, p: P<T>); }";
    assert_eq!(errors(src), Vec::<String>::new());
}

#[test]
fn recursion_needs_a_constructor() {
    for src in [
        "type A = A;",
        "type A = A?;",
        "type A = B;\ntype B = A;",
        "type Id<T> = T;\ntype A = Id<A>;",
    ] {
        let es = errors(src);
        assert!(
            es.iter()
                .any(|e| e.contains("reaches itself without a type constructor")),
            "{src}: {es:?}"
        );
    }
    for src in [
        "type A = fn(A);",
        "type A = fn(A?) -> arr<A>;",
        "type W<T> = fn(T);\ntype A = W<A>;",
        "type A = fn(B);\ntype B = fn(arr<A>);",
    ] {
        assert_eq!(errors(src), Vec::<String>::new(), "{src}");
    }
}

#[test]
fn arguments_take_defaults() {
    let es = errors("type P<A, B = str> = (A, B);\nf(p: P);");
    assert!(
        es.iter()
            .any(|e| e.contains("takes 1 to 2 type arguments, not 0")),
        "{es:?}"
    );
    let es = errors("type P<A, B = str> = (A, B);\nclass C {}\nf(p: P<str, str, str>);");
    assert!(es.iter().any(|e| e.contains("not 3")), "{es:?}");
    let es = errors("class X {}\ntype X = str;");
    assert!(es.iter().any(|e| e.contains("declared twice")), "{es:?}");
}
