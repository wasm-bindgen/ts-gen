use std::path::Path as FsPath;

use ts_gen_abi::ir::*;
use ts_gen_abi::text;

fn sample() -> String {
    let path = FsPath::new(env!("CARGO_MANIFEST_DIR")).join("testdata/sample.tw");
    std::fs::read_to_string(path).unwrap()
}

fn parse(src: &str) -> Ir {
    text::parse(src).unwrap_or_else(|e| panic!("{e}\n{src}"))
}

#[test]
fn sample_is_a_fixed_point() {
    let src = sample();
    let out = text::print(&parse(&src));
    if out != src {
        let line = src
            .lines()
            .zip(out.lines())
            .position(|(a, b)| a != b)
            .unwrap_or(src.lines().count().min(out.lines().count()));
        panic!(
            "print differs from the sample at line {}:\n  sample: {:?}\n  print:  {:?}\n\n{out}",
            line + 1,
            src.lines().nth(line),
            out.lines().nth(line)
        );
    }
}

fn class<'a>(ir: &'a Ir, name: &str) -> &'a Class {
    ir.items
        .iter()
        .find_map(|d| match d {
            Decl::Class(c) if c.name == name => Some(c),
            _ => None,
        })
        .unwrap()
}

fn method<'a>(c: &'a Class, name: &str) -> &'a Member {
    c.members
        .iter()
        .find(|m| m.kind == MemberKind::Method(name.into()))
        .unwrap()
}

#[test]
fn sample_reads_as_written() {
    let ir = parse(&sample());
    let request = class(&ir, "Request");
    assert_eq!(
        method(request, "getClassList").meta.attrs.js,
        [JsEntry::Getter, JsEntry::Name("classList".into())]
    );
    assert_eq!(
        method(request, "setClassList").meta.attrs.js,
        [JsEntry::Setter, JsEntry::Name("classList".into())]
    );
    assert_eq!(
        request.meta.doc.as_deref(),
        Some("An HTTP request.\n\n  Indented, and \"quoted\" \\ text.")
    );
    assert_eq!(request.extends.len(), 1);
    assert_eq!(request.implements[0].path, Path::new(["content-source"]));
    assert_eq!(
        request.members[1].kind,
        MemberKind::New(Some("withRequest".into()))
    );
    assert_eq!(
        request.members[3].kind,
        MemberKind::Get("content-type".into())
    );
    assert!(request.members[5].is_static);
    assert_eq!(method(request, "clone").throws, Some(Path::err()));
    assert_eq!(
        method(request, "iterator").meta.attrs.js,
        [JsEntry::Symbol("iterator".into())]
    );

    let map = class(&ir, "Map");
    let m = method(map, "map");
    assert_eq!(
        m.tparams[1].bound,
        Some(Bound::In(vec![Type::StrBox, Type::Scalar(Scalar::F64)]))
    );

    let types = class(&ir, "Types");
    let f = &method(types, "functions").params;
    assert_eq!(
        f[1].ty,
        Type::Nullable(
            Box::new(Type::Fn(Box::new(FnType {
                params: vec![Type::named(["Event"])],
                rest: false,
                result: Type::Unit,
                throws: None,
            }))),
            false
        )
    );
    let Type::Fn(d) = &f[3].ty else { panic!() };
    assert_eq!(d.result, Type::Nullable(Box::new(Type::Str), false));
    let p = &method(types, "pointers").params;
    assert_eq!(
        p[2].ty,
        Type::Array(Box::new(Type::View {
            mutable: false,
            elem: Box::new(Type::Scalar(Scalar::U8))
        }))
    );
    let s = &method(types, "sequences").params;
    assert_eq!(s[4].ty, Type::Tuple(vec![Type::Scalar(Scalar::F64)]));
    assert_eq!(
        s[6].ty,
        Type::Nullable(
            Box::new(Type::View {
                mutable: true,
                elem: Box::new(Type::Scalar(Scalar::U8))
            }),
            false
        )
    );
    let q = &method(types, "quoted").params;
    assert_eq!(
        q[0].ty,
        Type::Named(TypeRef {
            path: Path::in_module("node:buffer", ["Buffer"]),
            args: Vec::new(),
        })
    );
    assert_eq!(
        q[1].ty,
        Type::Named(TypeRef {
            path: Path {
                base: Base::Root,
                segments: vec!["Str".into()],
            },
            args: Vec::new(),
        })
    );
    assert_eq!(
        method(types, "futures").result,
        Type::Future(Box::new(Type::Unit), Path::err())
    );

    let target = class(&ir, "EventTarget");
    let add = &method(target, "addEventListener").params;
    assert!(add[1].once && !matches!(add[1].ty, Type::Nullable(_, true)));
    assert!(add[2].once && matches!(add[2].ty, Type::Nullable(_, true)));
    assert_eq!(
        method(target, "padded").meta.attrs.js,
        [JsEntry::Args(vec![
            Expr::name("a"),
            Expr::Undefined,
            Expr::Lit(Literal::Int(1)),
            Expr::Lit(Literal::Bool(true)),
            Expr::Lit(Literal::Bool(false)),
            Expr::Lit(Literal::Int(-2)),
            Expr::Lit(Literal::Str("x".into())),
        ])]
    );

    let enums: Vec<&Enum> = ir
        .items
        .iter()
        .filter_map(|d| match d {
            Decl::Enum(e) => Some(e),
            _ => None,
        })
        .collect();
    assert_eq!(enums[0].arms[2].value, Some(ArmValue::Alias("Post".into())));
    assert_eq!(
        enums[0].arms[2].meta.doc.as_deref(),
        Some("The latest method.")
    );
    assert!(enums[0].arms[3].meta.attrs.fallback);
    assert_eq!(enums[1].carrier, Some(Scalar::I32));
    assert_eq!(enums[1].arms[1].value, Some(ArmValue::Int(-1)));
    assert_eq!(enums[2].arms[2].payload.len(), 2);
    assert_eq!(enums[3].extends, [Path::err(), Path::new(["ns", "Base"])]);
    assert_eq!(
        enums[3].arms[0].meta.attrs.js,
        [JsEntry::Instance(vec![
            InstancePred {
                of: Some(Path::new(["DOMException"])),
                props: vec![
                    (
                        "name".into(),
                        Holds::Lit(Literal::Str("NotFoundError".into()))
                    ),
                    ("code".into(), Holds::Lit(Literal::Int(8))),
                ],
            },
            InstancePred {
                of: Some(Path::new(["TypeError"])),
                props: vec![],
            },
        ])]
    );

    let fetch = ir
        .items
        .iter()
        .find_map(|d| match d {
            Decl::Member(m) if m.kind == MemberKind::Method("fetch".into()) => Some(m),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        fetch.meta.attrs.js[2],
        JsEntry::Cancel(Expr::Ref {
            path: vec!["$result".into(), "cancel".into()],
            call: None
        })
    );
}

#[test]
fn equivalent_spellings_read_equal() {
    let pairs = [
        ("f(): unit;", "f();"),
        ("f(): future<u8, err>;", "f(): future<u8>;"),
        ("f() throws err;", "f() throws;"),
        ("f(a: fn(E) -> unit);", "f(a: fn(E));"),
        ("f(a: ((u8)));", "f(a: u8);"),
        (
            "f(a: arr<u8!>, b: (u8?)!, c: (fn() -> u8)!);",
            "f(a: arr<u8!>, b: u8?!, c: (fn() -> u8)!);",
        ),
        ("f(a: *(u8)[]);", "f(a: *u8[]);"),
        ("f(a: *mut (u8)[]?);", "f(a: *mut u8[]?);"),
        ("f(a: (u8)[]);", "f(a: u8[]);"),
        (
            "f(a: (buffer), b: *buffer, c: buffer?): arr<buffer>;",
            "f(a: buffer, b: *buffer, c: buffer?): arr<buffer>;",
        ),
    ];
    for (a, b) in pairs {
        assert_eq!(
            parse(&format!("ir 1;\n{a}")),
            parse(&format!("ir 1;\n{b}")),
            "{a} vs {b}"
        );
    }
}

#[test]
fn rest_parameters_print() {
    for t in [
        "fn(...arr<Any?>)",
        "fn(str, ...Arr<f64>) -> u8",
        "fn(...arr<f64>)?",
    ] {
        assert_eq!(text::print_type(&text::parse_type(t).unwrap()), t);
    }
    assert_ne!(
        text::parse_type("fn(...arr<f64>)").unwrap(),
        text::parse_type("fn(arr<f64>)").unwrap()
    );
}

/// Element access is told by its entry and its parameters.
#[test]
fn element_access_prints() {
    let src = "ir 1;\n\nclass C {\n  @js(index)\n  at(i: u32): Str?;\n  @js(index)\n  setAt(i: u32, v: Str);\n  @js(delete)\n  removeAt(i: u32) throws;\n  @js(index)\n  touch(i: u32);\n}\n";
    let ir = parse(src);
    assert_eq!(text::print(&ir), src);
    let forms: Vec<_> = class(&ir, "C")
        .members
        .iter()
        .map(Member::indexing)
        .collect();
    use Indexing::*;
    assert_eq!(forms, [Some(Get), Some(Set), Some(Delete), Some(Get)]);
}

/// A member's rest parameter is `...name: T`, the last parameter.
#[test]
fn a_member_rest_parameter_prints() {
    let src =
        "ir 1;\n\nlog(level: str, ...rest: arr<Any>);\n\nclass C {\n  new(...xs: Arr<f64>);\n}\n";
    let ir = parse(src);
    assert_eq!(text::print(&ir), src);
    let Some(Decl::Member(m)) = ir.items.first() else {
        panic!()
    };
    assert_eq!(
        m.params.iter().map(|p| p.rest).collect::<Vec<_>>(),
        [false, true]
    );
    assert_ne!(
        ir,
        parse("ir 1;\n\nlog(level: str, rest: arr<Any>);\n\nclass C {\n  new(xs: Arr<f64>);\n}\n")
    );
    let err = text::parse("ir 1;\nlog(...rest: arr<Any>, level: str);").unwrap_err();
    assert!(
        err.to_string().contains("must be the last parameter"),
        "{err}"
    );
}

#[test]
fn array_expressions_print() {
    let src = "ir 1;\n\n@js(let c = C.new(), args = (o? { all = C.any([o.one, c.one]), none = [] }))\nf(o: O?);\n";
    assert_eq!(text::print(&parse(src)), src);
}

#[test]
fn object_fills_print() {
    let src = "ir 1;\n\ninterface Keep {\n  @js(object = { a = a, \"b-c\" = b, at = [a, 1] })\n  new(a: str, b: str?);\n  @js(object = { kind = \"a\" }, let c = C.new())\n  new a();\n  @js(object)\n  new b();\n}\n";
    assert_eq!(text::print(&parse(src)), src);
    // `object` alone is the empty fill, and a fill may end in a comma.
    let fills = |entry: &str| {
        parse(&format!(
            "ir 1;\ninterface I {{ @js({entry}) new(a: u8); }}"
        ))
    };
    assert_eq!(fills("object = {}"), fills("object"));
    assert_eq!(fills("object = { a = a, }"), fills("object = { a = a }"));
    assert_eq!(
        fills("args = (a? { x = 1, })"),
        fills("args = (a? { x = 1 })")
    );
    assert_ne!(fills("object = { a = a }"), fills("object"));
}

#[test]
fn one_expression_prints() {
    // An argument, a field's value and `object` take the same forms.
    let src = "ir 1;\n\ninterface I {\n  @js(args = ({ a = a, b = undefined }, p? { c = { d = [q? {}, undefined] } }, C.new({}, undefined), ...r))\n  f(a: u8, p: I?, q: I?, ...r: arr<u8>);\n  @js(object = p? { a = [a] })\n  new(p: I?, a: u8);\n  @js(object = a)\n  new a(a: u8);\n}\n";
    let ir = parse(src);
    assert_eq!(text::print(&ir), src);
    let args = class(&ir, "I").members[0].meta.attrs.js.args().unwrap();
    let fields = vec![
        ("a".to_string(), Expr::name("a")),
        ("b".to_string(), Expr::Undefined),
    ];
    assert_eq!(args[0], Expr::object(fields));
    assert_eq!(args[3], Expr::Spread("r".into()));
}

#[test]
fn defaults_and_undefined_print() {
    let src = "ir 1;\n\nclass P<A, B: Q<A> = Q<A>, C in (u8, str) = str> {\n  all<T = unit>(v: Unit): (unit, T);\n}\n";
    assert_eq!(text::print(&parse(src)), src);
}

#[test]
fn a_class_implements_after_it_extends() {
    let src = "ir 1;\n\ninterface A<T> {}\n\ninterface implements {}\n\nclass B {}\n\nclass C extends B implements A<str>, implements {\n  implements();\n}\n\nclass D implements A<f64> {}\n";
    let ir = parse(src);
    let c = class(&ir, "C");
    assert_eq!(c.extends.len(), 1);
    assert_eq!(c.implements.len(), 2);
    assert_eq!(c.implements[0].args, [Type::Str]);
    assert_eq!(c.members[0].kind, MemberKind::Method("implements".into()));
    assert_eq!(text::print(&ir), src);
    // An interface extends alone.
    assert!(text::parse("ir 1;\ninterface A {}\ninterface I implements A {}\n").is_err());
}

#[test]
fn contextual_keywords_are_names() {
    let ir = parse(
        "ir 1;\nclass class {\n  get(name: str): str;\n  set(a: str, b: str);\n  get get(): u8;\n  static static(): unit;\n  static();\n  export(): unit;\n}\nmodule(): unit;\nnamespace(): unit;\n",
    );
    let c = class(&ir, "class");
    assert_eq!(c.members[0].kind, MemberKind::Method("get".into()));
    assert_eq!(c.members[1].kind, MemberKind::Method("set".into()));
    assert_eq!(c.members[2].kind, MemberKind::Get("get".into()));
    assert!(c.members[3].is_static);
    assert_eq!(c.members[4].kind, MemberKind::Method("static".into()));
    assert!(!c.members[4].is_static);
    assert_eq!(c.members[5].kind, MemberKind::Method("export".into()));
    assert!(
        matches!(&ir.items[1], Decl::Member(m) if m.kind == MemberKind::Method("module".into()))
    );
    let printed = text::print(&ir);
    assert_eq!(parse(&printed), ir);
}

#[test]
fn errors_are_positioned() {
    let cases = [
        ("", "1:1: expected the `ir 1;` header"),
        ("ir 2;", "1:4: IR version 2; this reader reads 1"),
        ("ir 1", "1:5: expected `;`, found the end of the file"),
        (
            "ir 1;\nclass A {\n  f(): ;\n}",
            "3:8: expected a type, found `;`",
        ),
        (
            "ir 1;\nf(a: ());",
            "2:6: `()` is not a type; tuples have at least one element",
        ),
        ("ir 1;\nf(a: \"x);", "2:6: unterminated string"),
        ("ir 1;\nf(a: \"\\q\");", "2:7: unknown escape"),
        ("ir 1;\nf(a: \"\\u{zz}\");", "2:7: bad `\\u{...}` escape"),
        ("ir 1;\n  f(a: u8) ~", "2:12: unexpected character `~`"),
        ("ir 1;\n@foo f();", "2:1: unknown attribute `@foo`"),
        ("ir 1;\n@feature() f();", "2:1: empty `@feature()`"),
        (
            "ir 1;\n@feature(d1) f();",
            "2:10: expected a feature name, found `d1`",
        ),
        (
            "ir 1;\n@deprecated @deprecated(\"x\") f();",
            "2:13: `@deprecated` is stated twice",
        ),
        (
            "ir 1;\n@deprecated(1) f();",
            "2:13: expected a deprecation note, found `1`",
        ),
        (
            "ir 1;\nf(@fallback a: u8);",
            "2:3: `@fallback` is not allowed on a parameter",
        ),
        (
            "ir 1;\nf(@js(name = \"a\") a: u8);",
            "2:3: only `@js(unshared)` is allowed on a parameter",
        ),
        (
            "ir 1;\nenum E: f64 { A; }",
            "2:9: `f64` is not an integer carrier",
        ),
        (
            "ir 1;\nenum E { @js(1) 200; }",
            "2:17: an arm named by a number has that number as its literal",
        ),
        (
            "ir 1;\nenum E { A(); }",
            "2:11: an empty payload; write a unit arm without `()`",
        ),
        (
            "ir 1;\nclass A { get x(a: u8): u8; }",
            "2:17: a getter takes no parameters",
        ),
        (
            "ir 1;\nclass A { set x(a: u8, b: u8); }",
            "2:24: a setter takes at most one parameter",
        ),
        (
            "ir 1;\nexport interface I {}",
            "2:1: an interface can't be exported",
        ),
        ("ir 1;\nf(a: arr);", "2:6: `arr` needs type arguments"),
        ("ir 1;\nf(a: *u8);", "2:9: `*` applies to a whole `T[]`"),
        (
            "ir 1;\nf(a: *mut u8?);",
            "2:13: `*mut` applies to a whole `T[]`",
        ),
        (
            "ir 1;\nf(a: mut u8[]);",
            "2:6: `mut T[]` is written `*mut T[]`",
        ),
        ("ir 1;\nf(a: Map<>);", "2:10: an empty type argument list"),
        (
            "ir 1;\nf(@js(null) a: Str?);",
            "2:3: `@js(null) T?` is written `T!`",
        ),
        (
            "ir 1;\nclass A { @js(null) get s(): Str?; }",
            "2:15: `@js(null) T?` is written `T!`",
        ),
        (
            "ir 1;\nf(a: @js(null) Str?);",
            "2:6: `@js(null) T?` is written `T!`",
        ),
        (
            "ir 1;\nf(a: str??);",
            "2:10: a type's empties are `?`, `!` or `?!`",
        ),
        (
            "ir 1;\nf(a: str!?);",
            "2:10: a type's empties are `?`, `!` or `?!`",
        ),
        (
            "ir 1;\nf(a: str!!);",
            "2:10: a type's empties are `?`, `!` or `?!`",
        ),
        (
            "ir 1;\nf(a: (str?!)?);",
            "2:13: a type's empties are `?`, `!` or `?!`",
        ),
        ("ir 1;\n@js() f();", "2:1: empty `@js()`"),
        (
            "ir 1;\n@js(object)\n/// late\nf();",
            "3:1: a doc comment must come before the attributes",
        ),
        (
            "ir 1;\ninterface I { @js(args = ([...a])) f(a: arr<u8>): unit; }",
            "2:28: expected an expression, found `...`",
        ),
        (
            "ir 1;\ninterface I { @js(object = { a }) new(a: u8); }",
            "2:32: expected `=`, found `}`",
        ),
        ("ir 1;\nf(a: u8 b: u8);", "2:9: expected `)`, found `b`"),
        (
            "ir 1;\nf(a: fn(...arr<u8>, u8));",
            "2:21: a rest parameter `...arr<T>` must be the last parameter",
        ),
        (
            "ir 1;\nenum E: u8 { A = 99999999999999999999; }",
            "2:18: integer literal out of range",
        ),
        (
            "ir 1;\nenum E { @js(1.0) One; }",
            "2:14: `1.0` is no finite number that isn't an integer: an integer is written without `.` or an exponent",
        ),
        (
            "ir 1;\nenum E { @js(1e400) Big; }",
            "2:14: `1e400` is no finite number that isn't an integer: an integer is written without `.` or an exponent",
        ),
        (
            "ir 1;\nmodule \"m\" { export {}; }",
            "2:14: an empty export list",
        ),
        (
            "ir 1;\ninterface I<U in (A)> { type P = match U {}; }",
            "2:42: an empty `match`",
        ),
        (
            "ir 1;\nf(a: @js[null) u8?);",
            "2:6: expected a type, found `@`",
        ),
    ];
    for (src, want) in cases {
        let got = text::parse(src).map(|_| ()).unwrap_err().to_string();
        assert_eq!(got, want, "for {src:?}");
    }
}

#[test]
fn associated_types() {
    let src = "ir 1;\n\ninterface RoundingOptions<Units in (Unit, DateUnit)> {\n  type PluralUnit = match Units { Unit => PluralUnit_, DateUnit => PluralDateUnit };\n  get smallestUnit(): PluralUnit?;\n}\n";
    let ir = parse(src);
    let c = class(&ir, "RoundingOptions");
    let a = &c.assoc[0];
    assert_eq!((a.name.as_str(), a.param.as_str()), ("PluralUnit", "Units"));
    let named = |n: &str| {
        Type::Named(TypeRef {
            path: Path::new([n]),
            args: Vec::new(),
        })
    };
    assert_eq!(a.row(&named("DateUnit")), Some(&named("PluralDateUnit")));
    assert_eq!(text::print(&ir), src);
    // `type` stays a member name.
    let ir = parse("ir 1;\nclass A { type(): str; get type(): str; }");
    assert!(class(&ir, "A").assoc.is_empty());
}

#[test]
fn keyword_names_print_quoted() {
    let src = "ir 1;\n\nclass C {\n  \"new\"(): u8;\n  static \"new\"<T>(): T;\n}\n\nenum E {\n  \"static\";\n}\n";
    let ir = parse(src);
    let c = class(&ir, "C");
    assert_eq!(c.members[0].kind, MemberKind::Method("new".into()));
    assert_eq!(c.members[1].kind, MemberKind::Method("new".into()));
    assert_eq!(text::print(&ir), src);
}

#[test]
fn member_throws_keeps_its_function_result() {
    let src = "ir 1;\n\nclass C {\n  get a(): (fn(str)) throws;\n  get b(): fn(str) throws;\n}\nf(): (fn() -> u8) throws E;\n";
    let ir = parse(src);
    let c = class(&ir, "C");
    let fn_throws = |m: &Member| matches!(&m.result, Type::Fn(f) if f.throws.is_some());
    assert!(c.members[0].throws.is_some() && !fn_throws(&c.members[0]));
    assert!(c.members[1].throws.is_none() && fn_throws(&c.members[1]));
    // `fn(str) throws` prints with its `-> unit` so the `throws` stays the function's.
    let printed = text::print(&ir);
    assert_eq!(parse(&printed), ir);
    assert!(printed.contains("get a(): (fn(str)) throws;"), "{printed}");
    assert!(printed.contains("f(): (fn() -> u8) throws E;"), "{printed}");
}

#[test]
fn throws_takes_a_root_path() {
    let ir = parse("ir 1;\nf() throws .E;");
    let Decl::Member(m) = &ir.items[0] else {
        panic!()
    };
    assert_eq!(m.throws.as_ref().map(|p| &p.base), Some(&Base::Root));
    assert_eq!(parse(&text::print(&ir)), ir);
}

#[test]
fn keys_and_literal_types_round_trip() {
    let src = r#"ir 1;
interface M { get a(): f64; }
class C<N: M> {
  f<K in keyof N>(key: K): N[K] = f64;
  g(key: "a", n: 1, on: true): arr<M["a"]>?;
  h<K in keyof M>(key: K): (M[K]["x"] = Any)[];
  i(x: ."a-b"[]);
}
"#;
    let ir = parse(src);
    let text = text::print(&ir);
    assert_eq!(parse(&text), ir, "{text}");
    let c = class(&ir, "C");
    let n = Type::named(["N"]);
    let k = Type::named(["K"]);
    assert_eq!(c.members[0].tparams[0].bound, Some(Bound::KeyOf(n.clone())));
    let top = Some(Box::new(Type::Scalar(Scalar::F64)));
    assert_eq!(
        c.members[0].result,
        Type::Index(Box::new(n), Box::new(k), top)
    );
    let lits: Vec<&Type> = c.members[1].params.iter().map(|p| &p.ty).collect();
    assert_eq!(
        lits,
        [
            &Type::Lit(Literal::Str("a".into())),
            &Type::Lit(Literal::Int(1)),
            &Type::Lit(Literal::Bool(true))
        ]
    );
    assert!(
        text.contains(r#"h<K in keyof M>(key: K): (M[K]["x"] = Any)[];"#),
        "{text}"
    );
    assert!(text.contains(r#"i(x: ."a-b"[]);"#), "{text}");
}

#[track_caller]
fn type_reads_back(t: Type) {
    let s = text::print_type(&t);
    let back = text::parse_type(&s).unwrap_or_else(|e| panic!("{e}: {s}"));
    assert_eq!(back, t, "{s}");
}

/// `M[K] = T` states what a lookup by a key left open reads as: the
/// rest of its slot, on the last index of a chain. A lookup by literals
/// states none, so an `=` after one in a bound is the default.
#[test]
fn a_lookup_states_what_it_reads_as() {
    let (m, k) = (Type::named(["M"]), Type::named(["K"]));
    let index = |m: &Type, k: &Type, top: Option<Type>| {
        Type::Index(Box::new(m.clone()), Box::new(k.clone()), top.map(Box::new))
    };
    let a = Type::Lit(Literal::Str("a".into()));
    let open = index(&m, &k, None);
    let top = Type::Nullable(Box::new(Type::named(["Top"])), false);
    let stated = index(&m, &k, Some(top.clone()));
    for (text, t) in [
        ("M[K] = Top?", stated.clone()),
        (
            "(M[K] = Top?)?",
            Type::Nullable(Box::new(stated.clone()), false),
        ),
        ("(M[K] = Top?)[]", Type::Vec(Box::new(stated.clone()))),
        ("arr<M[K] = Top?>", Type::Array(Box::new(stated.clone()))),
        (
            "(M[K] = Top?, str)",
            Type::Tuple(vec![stated.clone(), Type::Str]),
        ),
        (r#"M[K]["a"] = Top?"#, index(&open, &a, Some(top.clone()))),
        (
            r#"M["a"][K] = Top?"#,
            index(&index(&m, &a, None), &k, Some(top.clone())),
        ),
        (
            "M[K] = N[K] = Top?",
            index(
                &m,
                &k,
                Some(index(&Type::named(["N"]), &k, Some(top.clone()))),
            ),
        ),
        (
            "(M[K] = Top?) | str",
            Type::Union(vec![stated.clone(), Type::Str]),
        ),
        (
            "M[K] = Top? | str",
            index(&m, &k, Some(Type::Union(vec![top.clone(), Type::Str]))),
        ),
    ] {
        assert_eq!(text::print_type(&t), text);
        type_reads_back(t);
    }
    let f = |result: Type| {
        Type::Fn(Box::new(FnType {
            params: vec![stated.clone()],
            rest: false,
            result,
            throws: None,
        }))
    };
    assert_eq!(
        text::print_type(&f(stated.clone())),
        "fn(M[K] = Top?) -> M[K] = Top?"
    );
    type_reads_back(f(stated.clone()));
    type_reads_back(f(Type::Unit));

    let src = r#"ir 1;

type A<K in keyof M, V: M[K] = Top = Top> = V;

type B<K in keyof M, V: (M[K]) = Top> = V;

type C<V: M["a"] = Top> = V;

type D<K in keyof M, F: (fn() -> M[K]) = Top> = F;

f<K in keyof M>(x: M[K] = Top, y: K): M[K] = Top throws;
"#;
    let ir = parse(src);
    assert_eq!(text::print(&ir).trim(), src.trim());
    let bound = |name: &str| {
        let Some(Decl::Alias(a)) = ir.items.iter().find(|d| d.name() == Some(name)) else {
            panic!("no alias `{name}`");
        };
        let p = a.tparams.last().unwrap();
        (p.bound.clone(), p.default.clone())
    };
    let top = Type::named(["Top"]);
    let plain = index(&m, &k, Some(top.clone()));
    assert_eq!(bound("A"), (Some(Bound::Subtype(plain)), Some(top.clone())));
    assert_eq!(bound("B"), (Some(Bound::Subtype(open)), Some(top.clone())));
    assert_eq!(
        bound("C"),
        (Some(Bound::Subtype(index(&m, &a, None))), Some(top))
    );
}

#[test]
fn an_index_is_parenthesized_as_a_whole_vec() {
    let index = Type::Index(
        Box::new(Type::named(["M"])),
        Box::new(Type::named(["K"])),
        None,
    );
    for mutable in [false, true] {
        type_reads_back(Type::View {
            mutable,
            elem: Box::new(index.clone()),
        });
    }
}

#[test]
fn a_view_of_a_path_headed_by_mut_is_parenthesized() {
    for mutable in [false, true] {
        type_reads_back(Type::View {
            mutable,
            elem: Box::new(Type::named(["mut", "A"])),
        });
    }
}

#[test]
fn a_future_that_never_rejects_reads_back() {
    type_reads_back(Type::Future(
        Box::new(Type::Scalar(Scalar::Bool)),
        Path::never(),
    ));
    let src = "ir 1;\n\nready(): future<bool, never>;\nquiet(): future<never, never>;\n";
    let ir = parse(src);
    let Decl::Member(m) = &ir.items[0] else {
        panic!()
    };
    assert_eq!(
        m.result,
        Type::Future(Box::new(Type::Scalar(Scalar::Bool)), Path::never())
    );
    assert_eq!(text::print(&ir), src);
}

#[test]
fn a_function_result_keeps_its_bare_throws() {
    let function = |result: Type, throws: Option<Path>| {
        Type::Fn(Box::new(FnType {
            params: Vec::new(),
            rest: false,
            result,
            throws,
        }))
    };
    let inner = function(Type::Unit, Some(Path::err()));
    type_reads_back(function(inner.clone(), Some(Path::new(["E"]))));
    type_reads_back(function(inner.clone(), Some(Path::err())));
    let src = "ir 1;\n\nf(): (fn() -> unit throws) throws E;\ng(): (fn() -> unit throws) throws;\n";
    let ir = parse(src);
    for d in &ir.items {
        let Decl::Member(m) = d else { panic!() };
        assert_eq!(m.result, inner);
        assert!(m.throws.is_some());
    }
    assert_eq!(text::print(&ir), src);
}

#[test]
fn an_instance_takes_any_path() {
    let src = "ir 1;\n\nenum E {\n  @js(instance = .A) A(Str);\n  @js(instance = \"m\".B | \"c-d\"[name = \"x\"]) B(Str);\n  @js(instance = \"e-f\" | A | [k = 1]) C(Str);\n  @js(\"lit\") D;\n}\n";
    let ir = parse(src);
    let Decl::Enum(e) = &ir.items[0] else {
        panic!()
    };
    let classes = |arm: usize| -> Vec<Path> {
        let preds = e.arms[arm].meta.attrs.js.instance().unwrap();
        preds.iter().filter_map(|p| p.of.clone()).collect()
    };
    assert_eq!(classes(0), [Path::rooted(["A"])]);
    assert_eq!(
        classes(1),
        [Path::in_module("m", ["B"]), Path::new(["c-d"])]
    );
    assert_eq!(classes(2), [Path::new(["e-f"]), Path::new(["A"])]);
    assert_eq!(
        e.arms[3].meta.attrs.js.literal(),
        Some(&Literal::Str("lit".into()))
    );
    assert_eq!(text::print(&ir), src);
}

#[test]
fn an_arm_has_a_literal_of_any_kind() {
    let src = "ir 1;\n\nenum E {\n  @js(\"auto\") Auto;\n  @js(true) True;\n  @js(false) False;\n  @js(0) Zero;\n  @js(-1) NegOne;\n  @js(0.5) N0Dot5;\n  @js(-2.5e-7) Neg2Dot5ENeg7;\n  @js(1e21) N1E21;\n}\n";
    let ir = parse(src);
    let Decl::Enum(e) = &ir.items[0] else {
        panic!()
    };
    let literals: Vec<_> = (e.arms.iter())
        .map(|a| a.meta.attrs.js.literal().unwrap().clone())
        .collect();
    assert_eq!(
        literals,
        [
            Literal::Str("auto".into()),
            Literal::Bool(true),
            Literal::Bool(false),
            Literal::Int(0),
            Literal::Int(-1),
            Literal::Float(Float(0.5)),
            Literal::Float(Float(-2.5e-7)),
            Literal::Float(Float(1e21)),
        ]
    );
    assert_eq!(text::print(&ir), src);
}

/// A number where an arm's name stands is the arm's name and its
/// literal. An arm of another name, or of a number that is not its
/// literal, states both.
#[test]
fn a_number_names_the_arm_of_its_literal() {
    let src = "ir 1;\n\nenum E {\n  200;\n  -1;\n  0.5;\n  1e21;\n  7 = 4;\n  @js(\"x\") \"9\";\n  @js(3) Three;\n  Latest = .200;\n}\n";
    let ir = parse(src);
    let Decl::Enum(e) = &ir.items[0] else {
        panic!()
    };
    let arms: Vec<_> = (e.arms.iter())
        .map(|a| (a.name.as_str(), a.meta.attrs.js.literal().cloned()))
        .collect();
    assert_eq!(
        arms,
        [
            ("200", Some(Literal::Int(200))),
            ("-1", Some(Literal::Int(-1))),
            ("0.5", Some(Literal::Float(Float(0.5)))),
            ("1e21", Some(Literal::Float(Float(1e21)))),
            ("7", Some(Literal::Int(7))),
            ("9", Some(Literal::Str("x".into()))),
            ("Three", Some(Literal::Int(3))),
            ("Latest", None),
        ]
    );
    assert_eq!(e.arms[4].value, Some(ArmValue::Int(4)));
    assert_eq!(e.arms[7].value, Some(ArmValue::Alias("200".into())));
    assert_eq!(text::print(&ir), src);
    // The literal written out reads as the same arm.
    assert_eq!(
        parse("ir 1;\nenum E { @js(200) \"200\"; }"),
        parse("ir 1;\nenum E { 200; }")
    );
}

#[test]
fn a_property_is_of_a_kind() {
    let src = "ir 1;\n\nclass Shape {}\n\nnamespace ns {\n  class Deep {}\n}\n\n@js(instance = Shape[sides = 4, name: str, n: f64, on: bool, big: bigint, list: arr, edges] | [at: Shape, far: ns.Deep, top: .Shape, of: \"node:buffer\".Buffer, word: \"str\", sized: \"u8\", wide: arr.Inner])\ninterface Square extends Shape {}\n\nenum E {\n  @js(instance = Square[content: arr]) Square(Square);\n}\n";
    let ir = parse(src);
    let Decl::Class(c) = &ir.items[2] else {
        panic!()
    };
    let kind = |k: PropKind| Holds::Kind(k);
    let class = |p: Path| Holds::Kind(PropKind::Class(p));
    assert_eq!(
        c.meta.attrs.js.instance().unwrap(),
        [
            InstancePred {
                of: Some(Path::new(["Shape"])),
                props: vec![
                    ("sides".into(), Holds::Lit(Literal::Int(4))),
                    ("name".into(), kind(PropKind::Str)),
                    ("n".into(), kind(PropKind::Number)),
                    ("on".into(), kind(PropKind::Bool)),
                    ("big".into(), kind(PropKind::BigInt)),
                    ("list".into(), kind(PropKind::Array)),
                    ("edges".into(), Holds::There),
                ],
            },
            InstancePred {
                of: None,
                props: vec![
                    ("at".into(), class(Path::new(["Shape"]))),
                    ("far".into(), class(Path::new(["ns", "Deep"]))),
                    ("top".into(), class(Path::rooted(["Shape"]))),
                    (
                        "of".into(),
                        class(Path {
                            base: Base::Module("node:buffer".into()),
                            segments: vec!["Buffer".into()],
                        })
                    ),
                    // A class of a kind's word is quoted, and one inside
                    // a namespace of one is a path.
                    ("word".into(), class(Path::new(["str"]))),
                    ("sized".into(), class(Path::new(["u8"]))),
                    ("wide".into(), class(Path::new(["arr", "Inner"]))),
                ],
            },
        ]
    );
    // An arm's own test takes a kind as a declaration's does.
    let Decl::Enum(e) = &ir.items[3] else {
        panic!()
    };
    assert_eq!(
        e.arms[0].meta.attrs.js.instance().unwrap(),
        [InstancePred {
            of: Some(Path::new(["Square"])),
            props: vec![("content".into(), kind(PropKind::Array))],
        }]
    );
    let printed = text::print(&ir);
    assert_eq!(text::print(&parse(&printed)), printed);
    assert_eq!(printed, src);
    for (src, error) in [
        (
            "ir 1;\n@js(instance = [p: ]) interface I {}",
            "2:20: expected a kind, found `]`",
        ),
        (
            "ir 1;\n@js(instance = [p: 1]) interface I {}",
            "2:20: expected a kind, found `1`",
        ),
        // A kind is of no element, and no other type's word is one.
        (
            "ir 1;\n@js(instance = [p: arr<str>]) interface I {}",
            "2:23: expected `]`, found `<`",
        ),
        (
            "ir 1;\n@js(instance = [p: str?]) interface I {}",
            "2:23: expected `]`, found `?`",
        ),
        (
            "ir 1;\n@js(instance = [p: str = \"a\"]) interface I {}",
            "2:24: expected `]`, found `=`",
        ),
        // A property is `===` a literal or of a kind, by the one sign.
        (
            "ir 1;\n@js(instance = [p =: \"a\"]) interface I {}",
            "2:20: expected a literal, found `:`",
        ),
        (
            "ir 1;\n@js(instance = [p := \"a\"]) interface I {}",
            "2:20: expected a kind, found `=`",
        ),
        // Every number is an `f64` to its test, and a class of a
        // built-in's name is quoted.
        (
            "ir 1;\n@js(instance = [p: u8]) interface I {}",
            "2:20: `u8` is no kind: one is `str`, `f64`, `bool`, `bigint`, `arr` or a class",
        ),
        (
            "ir 1;\n@js(instance = [p: Str]) interface I {}",
            "2:20: `Str` is no kind: one is `str`, `f64`, `bool`, `bigint`, `arr` or a class",
        ),
    ] {
        assert_eq!(text::parse(src).unwrap_err().to_string(), error, "{src}");
    }
}

#[test]
fn an_instance_goes_on_a_declaration() {
    let src = "ir 1;\n\nclass Shape {}\n\n@js(instance = Shape[sides = 4, edges, regular = true] | [kind = \"square\", n = -1] | Shape[area] | [solid, hollow])\ninterface Square extends Shape {}\n\n@js(name = \"T\", instance = Tagged[tag = true])\nclass Tagged {}\n\nenum E extends err {\n  @js(instance = [code = 1], new = RangeError, args = ($payload, \"x\", undefined)) A(Str);\n}\n";
    let ir = parse(src);
    let Decl::Class(c) = &ir.items[1] else {
        panic!()
    };
    assert_eq!(
        c.meta.attrs.js.instance().unwrap(),
        [
            InstancePred {
                of: Some(Path::new(["Shape"])),
                props: vec![
                    ("sides".into(), Holds::Lit(Literal::Int(4))),
                    // A property with no literal is tested for being there.
                    ("edges".into(), Holds::There),
                    ("regular".into(), Holds::Lit(Literal::Bool(true))),
                ],
            },
            InstancePred {
                of: None,
                props: vec![
                    ("kind".into(), Holds::Lit(Literal::Str("square".into()))),
                    ("n".into(), Holds::Lit(Literal::Int(-1))),
                ],
            },
            InstancePred {
                of: Some(Path::new(["Shape"])),
                props: vec![("area".into(), Holds::There)],
            },
            InstancePred {
                of: None,
                props: vec![
                    ("solid".into(), Holds::There),
                    ("hollow".into(), Holds::There)
                ],
            },
        ]
    );
    let Decl::Enum(e) = &ir.items[3] else {
        panic!()
    };
    assert_eq!(
        e.arms[0].meta.attrs.js.args().unwrap(),
        [
            Expr::name(PAYLOAD),
            Expr::Lit(Literal::Str("x".into())),
            Expr::Undefined,
        ]
    );
    let printed = text::print(&ir);
    assert_eq!(text::print(&parse(&printed)), printed);
    assert_eq!(printed, src);
    // A property is a name, with a literal where it has an `=`, and
    // brackets hold one.
    for bad in [
        "[body =]",
        "[= 1]",
        "[body kind]",
        "Shape[\"body\"]",
        "[]",
        "Shape | []",
    ] {
        let src = format!("ir 1;\n@js(instance = {bad}) interface I {{}}\n");
        assert!(text::parse(&src).is_err(), "{bad}");
    }
    // A class with brackets that test nothing is the class.
    let empty = parse("ir 1;\nclass Shape {}\n@js(instance = Shape[] | [volume]) interface I {}\n");
    assert_eq!(
        text::print(&empty),
        "ir 1;\n\nclass Shape {}\n\n@js(instance = Shape | [volume])\ninterface I {}\n"
    );
}

#[test]
fn union_is_a_name_and_no_flag_of_a_parameter() {
    let src = "ir 1;\n\nf(a: union.A, b: union<u8>, c: union!, d: union);\n";
    let ir = parse(src);
    let Decl::Member(m) = &ir.items[0] else {
        panic!()
    };
    assert_eq!(m.params[0].ty, Type::named(["union", "A"]));
    assert_eq!(m.params[3].ty, Type::named(["union"]));
    assert_eq!(text::print(&ir), src);
    for flagged in ["f(a: union Body);", "f(a: union (A | B)?);"] {
        let e = text::parse(&format!("ir 1;\n{flagged}\n")).unwrap_err();
        assert!(e.to_string().contains("no `union` flag"), "{e}");
    }
}

#[test]
fn a_lone_mut_isnt_a_type() {
    let e = text::parse_type("arr<mut>").unwrap_err();
    assert_eq!(e.to_string(), "1:5: `mut` applies to a whole `T[]`");
    assert!(text::parse("ir 1;\nf(): f64[mut];").is_err());
    assert_eq!(
        text::parse_type("mut.A").unwrap(),
        Type::named(["mut", "A"])
    );
}

#[test]
fn the_built_in_err_is_a_type() {
    let src = "ir 1;\n\nf(e: err): arr<err>?;\n";
    let ir = parse(src);
    let Decl::Member(m) = &ir.items[0] else {
        panic!()
    };
    assert_eq!(m.params[0].ty, Type::named(["err"]));
    assert_eq!(text::print(&ir), src);
}

#[test]
fn a_view_of_buffer_elements_keeps_its_mut() {
    let view = |mutable| Type::View {
        mutable,
        elem: Box::new(Type::Buffer),
    };
    assert_eq!(text::print_type(&view(false)), "*buffer");
    type_reads_back(view(false));
    type_reads_back(view(true));
}

fn union(arms: impl IntoIterator<Item = Type>) -> Type {
    Type::Union(arms.into_iter().collect())
}

#[test]
fn a_union_binds_loosest() {
    let (a, b, c) = (Type::named(["A"]), Type::named(["B"]), Type::named(["C"]));
    let read = |s: &str| text::parse_type(s).unwrap_or_else(|e| panic!("{e}: {s}"));
    assert_eq!(read("A | B | C"), union([a.clone(), b.clone(), c.clone()]));
    // A postfix operator is its arm's, and the union's only in parentheses.
    assert_eq!(
        read("A | B?"),
        union([a.clone(), Type::Nullable(Box::new(b.clone()), false)])
    );
    assert_eq!(
        read("(A | B)?"),
        Type::Nullable(Box::new(union([a.clone(), b.clone()])), false)
    );
    assert_eq!(
        read("A | B[]"),
        union([a.clone(), Type::Vec(Box::new(b.clone()))])
    );
    assert_eq!(
        read("arr<A | B>"),
        Type::Array(Box::new(union([a.clone(), b.clone()])))
    );
    assert_eq!(
        read("(A | B) | C"),
        union([union([a.clone(), b.clone()]), c.clone()])
    );
    assert_eq!(
        read(r#""start" | "end" | 404"#),
        union([
            Type::Lit(Literal::Str("start".into())),
            Type::Lit(Literal::Str("end".into())),
            Type::Lit(Literal::Int(404)),
        ])
    );
}

#[test]
fn a_function_result_takes_the_union_after_it() {
    let (a, b) = (Type::named(["A"]), Type::named(["B"]));
    let f = |result: Type, throws: Option<Path>| {
        Type::Fn(Box::new(FnType {
            params: vec![a.clone()],
            rest: false,
            result,
            throws,
        }))
    };
    let read = |s: &str| text::parse_type(s).unwrap_or_else(|e| panic!("{e}: {s}"));
    let returns = f(union([Type::Str, b.clone()]), None);
    assert_eq!(read("fn(A) -> str | B"), returns);
    assert_eq!(text::print_type(&returns), "fn(A) -> str | B");
    let arm = union([f(Type::Str, None), b.clone()]);
    assert_eq!(read("(fn(A) -> str) | B"), arm);
    assert_eq!(text::print_type(&arm), "(fn(A) -> str) | B");
    // Only a result goes on with `|`: `throws`, or no result, ends the arm.
    for (t, s) in [
        (union([f(Type::Unit, None), b.clone()]), "fn(A) | B"),
        (
            union([f(Type::Str, Some(Path::new(["E"]))), b.clone()]),
            "fn(A) -> str throws E | B",
        ),
        (
            union([f(Type::Str, Some(Path::err())), b.clone()]),
            "fn(A) -> str throws | B",
        ),
        (union([b.clone(), f(Type::Str, None)]), "B | fn(A) -> str"),
        // The union is the result, and `throws` the function's.
        (
            f(union([Type::Str, b.clone()]), Some(Path::new(["E"]))),
            "fn(A) -> str | B throws E",
        ),
        // A last arm that is a function would take it.
        (
            f(
                union([b.clone(), f(Type::Str, None)]),
                Some(Path::new(["E"])),
            ),
            "fn(A) -> (B | fn(A) -> str) throws E",
        ),
    ] {
        assert_eq!(text::print_type(&t), s);
        assert_eq!(read(s), t, "{s}");
    }
    // The canonical spelling's `|throws:` is never an arm.
    assert_eq!(
        read("fn(A)->str|B|throws:E"),
        f(union([Type::Str, b.clone()]), Some(Path::new(["E"])))
    );
    assert_eq!(
        read("fn(A)->str|throws:E|B"),
        union([f(Type::Str, Some(Path::new(["E"]))), b.clone()])
    );
}

#[test]
fn unions_print_as_they_read() {
    let (a, b) = (Type::named(["A"]), Type::named(["B"]));
    let ab = union([a.clone(), b.clone()]);
    for t in [
        ab.clone(),
        union([ab.clone(), Type::Str]),
        union([Type::Str, ab.clone()]),
        Type::Nullable(Box::new(ab.clone()), false),
        Type::Nullable(Box::new(Type::Nullable(Box::new(ab.clone()), false)), true),
        Type::Vec(Box::new(ab.clone())),
        Type::Array(Box::new(ab.clone())),
        Type::Tuple(vec![ab.clone()]),
        Type::Index(Box::new(ab.clone()), Box::new(Type::named(["K"])), None),
        Type::View {
            mutable: true,
            elem: Box::new(ab.clone()),
        },
        Type::Future(Box::new(ab.clone()), Path::err()),
        Type::Named(TypeRef {
            path: Path::new(["Map"]),
            args: vec![ab.clone(), ab.clone()],
        }),
        union([Type::Vec(Box::new(a.clone())), b.clone()]),
    ] {
        type_reads_back(t);
    }
    let src = r#"ir 1;

type Body = str | Blob;

type OneOf<T = str | Blob> = T | arr<f64>;

enum E {
  Arm(str | Blob);
}

class C<T: A | B = A> {
  send(body: Body, how: "start" | "end", x: str | Blob): f64 | "auto" throws;
  get size(): (f64 | "auto")?;
  until(other: (Zoned | Day)?);
}
"#;
    assert_eq!(text::print(&parse(src)), src);
}

#[test]
fn a_parameter_of_a_union_named_union() {
    let src = "ir 1;\n\nf(a: union | A, b: (A | B)?);\n";
    let ir = parse(src);
    let Decl::Member(m) = &ir.items[0] else {
        panic!()
    };
    let named = union([Type::named(["union"]), Type::named(["A"])]);
    assert_eq!(m.params[0].ty, named);
    assert_eq!(text::print(&ir), src);
}

/// An export list names a type as it names a value (§5), a quoted name
/// and a second name for one declaration among them.
#[test]
fn an_export_list_names_types() {
    let src = r#"ir 1;

module "pc" {
  interface _Foo {}

  interface Secret {}

  enum Mode {
    @js("a") A;
  }

  type Either = _Foo | Secret;

  namespace Types {
    interface Inner {}
  }

  @js(name = "str")
  interface str_ {}

  make(s: Secret): _Foo;

  export { _Foo as Foo, _Foo as Bar, _Foo as default, Mode, Either, Types, str_ as str, _Foo as "a-b", make };
}
"#;
    let ir = parse(src);
    assert_eq!(text::print(&ir), src);
    let Decl::Module(m) = &ir.items[0] else {
        panic!("no module")
    };
    let exported = |name: &str| {
        let d = m.items.iter().find(|d| d.name() == Some(name)).unwrap();
        m.exported_as(d).collect::<Vec<_>>()
    };
    assert_eq!(exported("_Foo"), ["Foo", "Bar", "default", "a-b"]);
    assert_eq!(exported("Either"), ["Either"]);
    assert_eq!(exported("str_"), ["str"]);
    assert_eq!(exported("make"), ["make"]);
    assert_eq!(exported("Secret"), [""; 0]);
}

/// An entry names the type of its IR name and the members of its JS name
/// together, and a renamed type only by its IR name.
#[test]
fn an_export_entry_names_a_type_and_the_value_of_its_name() {
    let src = r#"ir 1;
module "m" {
  interface Item {}
  @js(name = "Item") get item(): Item;
  @js(name = "make", args = ("a")) makeA();
  @js(name = "make", args = ("b")) makeB();
  interface H {}
  @js(name = "H") interface H2 {}
  export { Item, make, H2 as H };
}
"#;
    let ir = parse(src);
    let Decl::Module(m) = &ir.items[0] else {
        panic!("no module")
    };
    let names: Vec<Vec<&str>> = m.items.iter().map(|d| m.exported_as(d).collect()).collect();
    let expected: [&[&str]; 6] = [&["Item"], &["Item"], &["make"], &["make"], &[], &["H"]];
    assert_eq!(names, expected);
}

#[test]
fn a_feature_and_a_deprecation_print_as_they_parse() {
    let src = "ir 1;\n\n@feature(\"d1\")\nclass D1Database {\n  prepare(query: str);\n  \
               /// Runs it.\n  @js(name = \"exec\")\n  @feature(\"exec\", \"a b\")\n  \
               @deprecated(\"Use `prepare` and \\\"run\\\".\")\n  exec_(query: str);\n}\n\n\
               @deprecated\nnamespace Old {\n  @deprecated\n  f();\n}\n\n\
               enum Mode {\n  @js(\"a\") @deprecated(\"Use `B`.\") A;\n  @js(\"b\") @deprecated B;\n}\n";
    let ir = parse(src);
    assert_eq!(text::print(&ir), src);
    let c = class(&ir, "D1Database");
    assert_eq!(c.meta.attrs.feature, ["d1"]);
    let exec = &c.members[1].meta.attrs;
    assert_eq!(exec.feature, ["exec", "a b"]);
    let note = exec.deprecated.as_ref().and_then(|d| d.note.as_deref());
    assert_eq!(note, Some("Use `prepare` and \"run\"."));
    // Several attributes are one list.
    let twice = parse("ir 1;\n@feature(\"a\") @feature(\"b\",) f();");
    assert_eq!(
        text::print(&twice),
        "ir 1;\n\n@feature(\"a\", \"b\")\nf();\n"
    );
}

fn constant(m: &Member) -> Option<(&str, &Type, &Literal)> {
    match &m.kind {
        MemberKind::Const(name, value) => Some((name, &m.result, value)),
        _ => None,
    }
}

#[test]
fn constants_print_as_they_read() {
    let src = r#"ir 1;

class Node {
  /// An element.
  static const ELEMENT_NODE: u16 = 1;
  static const "not-a-name": i8 = -1;
  static const const: f32 = 0.5;
}

namespace GPUBufferUsage {
  const MAP_READ: f64 = 1;
  const LARGE: f64 = 4294967296;
  const HUGE: f64 = 1e21;
  const SMALL: f64 = -2.5e-7;
}

const VERSION: f64 = 3;

module "m" {
  const LEVEL: i64 = -9223372036854775808;

  export { LEVEL };
}

enum NodeFilter {
  @js("accept") Accept;
  static const FILTER_ACCEPT: f64 = 1;
}
"#;
    let ir = parse(src);
    assert_eq!(text::print(&ir), src);
    let node = class(&ir, "Node");
    let u16_ = Type::Scalar(Scalar::U16);
    assert_eq!(
        constant(&node.members[0]),
        Some(("ELEMENT_NODE", &u16_, &Literal::Int(1)))
    );
    assert_eq!(node.members[0].meta.doc.as_deref(), Some("An element."));
    assert!(node.members.iter().all(|m| m.is_static));
    assert_eq!(
        constant(&node.members[1]),
        Some(("not-a-name", &Type::Scalar(Scalar::I8), &Literal::Int(-1)))
    );
    let half = Literal::Float(Float::new(0.5).unwrap());
    assert_eq!(
        constant(&node.members[2]),
        Some(("const", &Type::Scalar(Scalar::F32), &half))
    );
    let Decl::Namespace(usage) = &ir.items[1] else {
        panic!()
    };
    let values: Vec<&Literal> = (usage.items.iter())
        .map(|d| match d {
            Decl::Member(m) => constant(m).unwrap().2,
            _ => panic!(),
        })
        .collect();
    assert_eq!(
        values,
        [
            &Literal::Int(1),
            &Literal::Int(4294967296),
            &Literal::Float(Float::new(1e21).unwrap()),
            &Literal::Float(Float::new(-2.5e-7).unwrap()),
        ]
    );
    let Decl::Member(version) = &ir.items[2] else {
        panic!()
    };
    assert!(!version.is_static && !version.export);
    assert!(version.params.is_empty() && version.tparams.is_empty() && version.throws.is_none());
    assert_eq!(version.kind.name(), Some("VERSION"));
    let Decl::Enum(filter) = &ir.items[4] else {
        panic!()
    };
    assert_eq!(filter.arms.len(), 1);
    assert!(constant(&filter.members[0]).is_some());
}

#[test]
fn a_constant_prints_its_feature_and_its_deprecation() {
    let src = "ir 1;\n\nclass Node {\n  /// An element.\n  @feature(\"dom\", \"a b\")\n  \
               @deprecated(\"Use `nodeType`.\")\n  static const ELEMENT_NODE: u16 = 1;\n}\n\n\
               @feature(\"gpu\")\nnamespace GPUBufferUsage {\n  @deprecated\n  const MAP_READ: f64 = 1;\n}\n\n\
               @feature(\"v\")\n@deprecated\nconst VERSION: f64 = 3;\n\n\
               enum NodeFilter {\n  @js(\"accept\") Accept;\n  @feature(\"filter\")\n  \
               static const FILTER_ACCEPT: f64 = 1;\n}\n";
    let ir = parse(src);
    assert_eq!(text::print(&ir), src);
    let element = &class(&ir, "Node").members[0];
    assert!(constant(element).is_some());
    assert_eq!(element.meta.attrs.feature, ["dom", "a b"]);
    let note = (element.meta.attrs.deprecated.as_ref()).and_then(|d| d.note.as_deref());
    assert_eq!(note, Some("Use `nodeType`."));
    let Decl::Member(version) = &ir.items[2] else {
        panic!()
    };
    assert_eq!(version.meta.attrs.feature, ["v"]);
    assert_eq!(
        version.meta.attrs.deprecated,
        Some(Deprecated { note: None })
    );
}

#[test]
fn const_is_a_name_but_before_a_name_and_a_colon() {
    let src = "ir 1;\n\nclass C {\n  const();\n  get const(): f64;\n  set const(value: f64);\n  static const<T>(v: T): T;\n  new const();\n}\nconst(a: u8): unit;\nget const(): f64;\n";
    let ir = parse(src);
    let c = class(&ir, "C");
    let kinds: Vec<&MemberKind> = c.members.iter().map(|m| &m.kind).collect();
    assert_eq!(
        kinds,
        [
            &MemberKind::Method("const".into()),
            &MemberKind::Get("const".into()),
            &MemberKind::Set("const".into()),
            &MemberKind::Method("const".into()),
            &MemberKind::New(Some("const".into())),
        ]
    );
    assert!(
        matches!(&ir.items[1], Decl::Member(m) if m.kind == MemberKind::Method("const".into()))
    );
    assert!(matches!(&ir.items[2], Decl::Member(m) if m.kind == MemberKind::Get("const".into())));
    let printed = text::print(&ir);
    assert_eq!(parse(&printed), ir);
    assert_eq!(text::print(&parse(&printed)), printed);
}

#[test]
fn a_constant_is_written_as_a_decimal_number() {
    let equal = [
        ("const A: f64 = 1e21;", "const A: f64 = 1E+21;"),
        ("const A: f64 = -1;", "const A: f64 =-1;"),
        ("static const A: u8 = 1;", "static  const  A : u8 = 1 ;"),
    ];
    for (a, b) in equal {
        assert_eq!(
            parse(&format!("ir 1;\n{a}")),
            parse(&format!("ir 1;\n{b}")),
            "{a} vs {b}"
        );
    }
    let cases = [
        ("ir 1;\nconst A: u8;", "2:12: expected `=`, found `;`"),
        (
            "ir 1;\nconst A: u8 = \"a\";",
            "2:15: expected a number, found \"a\"",
        ),
        ("ir 1;\nconst A: u8 = true;", "2:15: expected a number, found `true`"),
        ("ir 1;\nconst A: u8 = 0x10;", "2:16: expected `;`, found `x10`"),
        ("ir 1;\nconst A: u8 = 1.0;", "2:15: `1.0` is no finite number that isn't an integer: an integer is written without `.` or an exponent"),
        ("ir 1;\nconst A = 1;", "2:7: expected `(`, found `A`"),
    ];
    for (src, want) in cases {
        let got = text::parse(src).unwrap_err().to_string();
        assert_eq!(got, want, "{src}");
    }
}

/// `type interface` is an interface's modifier, and `type` before any
/// other name declares an alias.
#[test]
fn type_interfaces_print() {
    let src = "ir 1;\n\n@feature(\"maps\")\ntype interface M<T> extends N {\n  get open(): T;\n}\n\ntype interface N {\n  @js(index)\n  at(key: str): Str?;\n}\n\ntype interface = Str;\n";
    let ir = parse(src);
    assert_eq!(text::print(&ir), src);
    assert!(class(&ir, "M").type_level && class(&ir, "N").type_level);
    assert_eq!(class(&ir, "M").kind, ClassKind::Interface);
    assert!(matches!(&ir.items[2], Decl::Alias(a) if a.name == "interface"));
    let whole = parse("ir 1;\ninterface M { get open(): Str; }\n");
    assert!(!class(&whole, "M").type_level);
}

fn struct_<'a>(ir: &'a Ir, name: &str) -> &'a Struct {
    ir.items
        .iter()
        .find_map(|d| match d {
            Decl::Struct(s) if s.name == name => Some(s),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no struct {name}"))
}

#[test]
fn a_struct_prints_as_it_parses() {
    let src = r#"ir 1;

/// A point.
///
/// By value.
@feature("geometry")
@deprecated("Use `Vec2`.")
struct Point {
  /// Across.
  x: f64;
  y: f64;
  /// What it is called.
  @feature("labels")
  @deprecated
  label: str?;
  "content-type": str!;
  "": arr<(u8, Point?)>;
  struct: fn(Point) -> Point throws;
}

struct Empty {}

struct "a-b" {
  class: Box<"a-b">?;
}

namespace geo {
  struct Line {
    from: .Point;
    to: .Point;
  }

  length(l: Line): f64;
}

module "m" {
  struct Size {
    w: u32;
    h: u32;
  }

  resize(s: Size): Size;

  export { Size, Size as default, resize };
}

class Canvas {
  draw(p: Point, l: geo.Line): Point;
}
"#;
    let ir = parse(src);
    assert_eq!(text::print(&ir), src);
    let p = struct_(&ir, "Point");
    assert_eq!(p.meta.doc.as_deref(), Some("A point.\n\nBy value."));
    assert_eq!(p.meta.attrs.feature, ["geometry"]);
    let note = p.meta.attrs.deprecated.as_ref().unwrap().note.as_deref();
    assert_eq!(note, Some("Use `Vec2`."));
    let names: Vec<&str> = p.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["x", "y", "label", "content-type", "", "struct"]);
    assert_eq!(p.fields[0].meta.doc.as_deref(), Some("Across."));
    assert_eq!(p.fields[0].ty, Type::Scalar(Scalar::F64));
    assert_eq!(
        p.fields[1].meta,
        Meta {
            span: p.fields[1].meta.span,
            ..Meta::default()
        }
    );
    let label = &p.fields[2];
    assert_eq!(label.meta.attrs.feature, ["labels"]);
    assert!(label.meta.attrs.deprecated.is_some());
    assert_eq!(label.ty, Type::Nullable(Box::new(Type::Str), false));
    // On the wire it is the tuple of its fields' types, in their order.
    assert_eq!(struct_(&ir, "Empty").tuple(), Type::Tuple(Vec::new()));
    let Decl::Module(m) = ir
        .items
        .iter()
        .find(|d| matches!(d, Decl::Module(_)))
        .unwrap()
    else {
        unreachable!()
    };
    let Decl::Struct(size) = &m.items[0] else {
        panic!("no struct")
    };
    let u32_ = Type::Scalar(Scalar::U32);
    assert_eq!(size.tuple(), Type::Tuple(vec![u32_.clone(), u32_]));
    assert_eq!(
        m.exported_as(&m.items[0]).collect::<Vec<_>>(),
        ["Size", "default"]
    );
    // Spacing and a trailing `;` after a field are the only freedom.
    assert_eq!(
        parse("ir 1;\nstruct P{x:f64;y:f64;}"),
        parse("ir 1;\nstruct P {\n  x: f64;\n  y: f64;\n}\n")
    );
}

#[test]
fn struct_is_a_name_but_before_a_name_and_a_brace() {
    let src = "ir 1;\n\nclass struct {\n  struct();\n  get struct(): f64;\n  set struct(struct: f64);\n  static struct<struct>(v: struct): struct;\n  new struct();\n}\n\nstruct struct {\n  struct: struct;\n}\n\nstruct(struct: u8);\nget struct(): f64;\n\nnamespace struct {\n  f(s: struct);\n}\n";
    let ir = parse(src);
    let c = class(&ir, "struct");
    let kinds: Vec<&MemberKind> = c.members.iter().map(|m| &m.kind).collect();
    assert_eq!(
        kinds,
        [
            &MemberKind::Method("struct".into()),
            &MemberKind::Get("struct".into()),
            &MemberKind::Set("struct".into()),
            &MemberKind::Method("struct".into()),
            &MemberKind::New(Some("struct".into())),
        ]
    );
    let s = struct_(&ir, "struct");
    assert_eq!(s.fields[0].name, "struct");
    assert_eq!(s.fields[0].ty, Type::named(["struct"]));
    assert!(
        matches!(&ir.items[2], Decl::Member(m) if m.kind == MemberKind::Method("struct".into()) && m.params[0].name == "struct")
    );
    assert!(matches!(&ir.items[3], Decl::Member(m) if m.kind == MemberKind::Get("struct".into())));
    assert!(matches!(&ir.items[4], Decl::Namespace(n) if n.name == "struct"));
    assert_eq!(text::print(&ir), src);

    let cases = [
        (
            "ir 1;\nstruct P { x: f64 }",
            "2:19: expected `;`, found `}`",
        ),
        ("ir 1;\nstruct P { x; }", "2:13: expected `:`, found `;`"),
        (
            "ir 1;\nstruct P { x: ; }",
            "2:15: expected a type, found `;`",
        ),
        (
            "ir 1;\nstruct P { f(): u8; }",
            "2:13: expected `:`, found `(`",
        ),
        (
            "ir 1;\nstruct P { get x(): u8; }",
            "2:16: expected `:`, found `x`",
        ),
        (
            "ir 1;\nstruct P { x: f64;",
            "2:19: expected a field name, found the end of the file",
        ),
        ("ir 1;\nstruct { x: f64; }", "2:8: expected `(`, found `{`"),
        // It takes no type parameters and no parents, and isn't exported.
        (
            "ir 1;\nstruct P<T> { x: T; }",
            "2:1: a struct has no type parameters and no parents (§4)",
        ),
        (
            "ir 1;\nstruct P extends Q { x: f64; }",
            "2:1: a struct has no type parameters and no parents (§4)",
        ),
        (
            "ir 1;\nexport struct P { x: f64; }",
            "2:15: expected `(`, found `P`",
        ),
    ];
    for (src, want) in cases {
        let got = text::parse(src).unwrap_err().to_string();
        assert_eq!(got, want, "{src}");
    }
}

#[test]
fn js_call_round_trips() {
    let src = "ir 1;\n\ninterface Loopback {\n  @js(call)\n  call(): Loopback throws;\n  @js(call)\n  call(opts: str): Loopback throws;\n}\n";
    let ir = parse(src);
    assert_eq!(text::print(&ir), src);
}
