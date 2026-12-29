//! Static validation: one valid and one invalid case per rule.

use ts_gen_abi::text;
use ts_gen_abi::validate::{self, Options};

fn check(src: &str) -> Result<(), Vec<String>> {
    let src = format!("ir 1;\n{src}");
    let ir = text::parse(&src).unwrap_or_else(|e| panic!("{e}\n{src}"));
    validate::validate(&ir).map_err(|es| es.iter().map(|e| e.to_string()).collect())
}

#[track_caller]
fn ok(src: &str) {
    if let Err(es) = check(src) {
        panic!("expected valid:\n{src}\n{}", es.join("\n"));
    }
}

#[track_caller]
fn bad(src: &str, needle: &str) {
    match check(src) {
        Ok(()) => panic!("expected an error containing {needle:?}:\n{src}"),
        Err(es) => assert!(
            es.iter().any(|e| e.contains(needle)),
            "no error contains {needle:?}:\n{src}\n{}",
            es.join("\n")
        ),
    }
}

#[test]
fn errors_are_positioned() {
    let es = check("class A {}\nclass B {\n  f(x: Missing);\n}\n").unwrap_err();
    assert_eq!(es, ["4:5: `Missing` isn't declared"]);
}

#[test]
fn builtin_names_are_escaped() {
    ok("@js(name = \"Str\") class Str_ {}");
    ok("f(e: err): arr<err>?;");
    bad("class Str {}", "`Str` is a built-in type name");
    bad(
        "enum err { @fallback E(Str); }",
        "`err` is a built-in type name",
    );
    bad("namespace arr {}", "built-in type name");
    bad("class A<Any> {}", "`Any` is a built-in type name");
    for name in ["never", "bigint", "BigInt", "buffer", "mut"] {
        bad(&format!("class {name} {{}}"), "is a built-in type name");
    }
}

#[test]
fn lexical_paths_dont_start_with_a_builtin() {
    // The text can't spell it (`str.X` reads as `str`), so build it.
    let mut ir = text::parse("ir 1;\nnamespace N { interface X {} }\nf(x: N.X);\n").unwrap();
    let ts_gen_abi::ir::Decl::Member(m) = &mut ir.items[1] else {
        panic!()
    };
    let ts_gen_abi::ir::Type::Named(r) = &mut m.params[0].ty else {
        panic!()
    };
    r.path.segments[0] = "str".into();
    let es: Vec<String> = validate::validate(&ir)
        .unwrap_err()
        .iter()
        .map(|e| e.to_string())
        .collect();
    assert!(
        es.iter()
            .any(|e| e.contains("starts with the built-in `str`")),
        "{es:?}"
    );
}

#[test]
fn renames_are_one_segment() {
    ok("@js(name = \"List\") class List_ {}");
    bad(
        "@js(name = \"a.b\") class A {}",
        "must be one non-empty segment",
    );
    bad(
        "@js(object) class A {}",
        "only `@js(name = ...)` and `@js(instance = ...)` apply to a class or interface",
    );
    bad(
        "@js(object) namespace n {}",
        "only `@js(name = ...)` applies to a declaration",
    );
}

#[test]
fn type_names_are_unique_in_a_scope() {
    ok("class A {}\nnamespace A { f(); }\nnamespace n { class A {} }");
    bad(
        "class A {}\nenum A { @js(\"a\") X; }",
        "`A` is declared twice",
    );
}

#[test]
fn a_name_is_a_type_or_a_value_in_a_scope() {
    ok("interface A {}\n@js(name = \"A\") get a(): A;");
    ok("class A {}\nnamespace A { f(); }\nnamespace n { A(); }");
    ok("class A { A(); static get A(): A; }");
    ok("interface A {}\n@js(name = \"A\") export a(): A;");
    for value in ["get A(): A;", "set A(value: A);", "A();", "export A();"] {
        for ty in [
            "class A {}",
            "interface A {}",
            "enum A { @js(\"a\") X; }",
            "type A = str;",
        ] {
            bad(
                &format!("{ty}\n{value}"),
                "`A` is both a type and a value here",
            );
        }
    }
    bad(
        "namespace n { get A(): A; interface A {} }",
        "`A` is both a type and a value here",
    );
    bad(
        "module \"m\" { interface A {} A(); export { A }; }",
        "`A` is both a type and a value here",
    );
    bad(
        "interface A {}\n@js(name = \"a\") get A(): A;",
        "`A` is both a type and a value here",
    );
}

#[test]
fn paths_resolve() {
    ok("class A {}\nnamespace n { class B { f(a: A): B; } }");
    ok("module \"m\" { class C {} export { C }; }\nclass D { f(c: \"m\".C); }");
    bad("class D { f(c: C); }", "`C` isn't declared");
    bad("class D { f(): n.D; }", "`n.D` isn't declared");
}

#[test]
fn type_arguments_match() {
    ok("class Map<K, V> { get(k: K): V?; }\nclass A { f(m: Map<str, u8>); }");
    bad(
        "class Map<K, V> {}\nclass A { f(m: Map<str>); }",
        "takes 2 type arguments, not 1",
    );
    bad("class A<T> { f(t: T<u8>); }", "takes 0 type arguments");
}

#[test]
fn bounds() {
    ok("class B {}\nclass A<T: B, U: Any, W in (Str, f64)> {}");
    bad(
        "class A<T: str> {}",
        "bounds by a class, an interface or `Any`",
    );
    bad(
        "enum E { @js(\"a\") X; }\nclass A<T: E> {}",
        "`T` bounds `E` by an enum",
    );
    // An element is a type, however it's spelled.
    let units = "enum Hour { @js(\"hour\") Hour; }\nenum Unit_ { @js(\"hour\") Hour; @js(\"day\") Day; }\ntype Same = Unit_;\n";
    ok(&format!("{units}class A<T in (Unit_, Hour)> {{}}"));
    bad(
        &format!("{units}class A<T in (Unit_, Same)> {{}}"),
        "`T in (..)` lists `Same` twice",
    );
}

#[test]
fn unit_goes_anywhere_but_an_array() {
    ok("f(): unit;\ng(): future<unit>;\nh(cb: fn(u8) -> unit throws);");
    ok("class Pair<A, B> {}\nf(x: unit, p: Pair<unit, Str>, t: (unit, u8), u: Unit?): Unit;");
    bad("f(): unit?;", "`unit?` is invalid");
    bad("f(): unit!;", "`unit!` is invalid");
    bad("type U = unit;\nf(): U!;", "`U!` is invalid");
    bad("type V<T> = T;\nf(): V<never>?;", "`V<never>?` is invalid");
    bad("f(): arr<unit>;", "an array element can't be `unit`");
}

#[test]
fn type_parameter_defaults() {
    ok("class Fetcher<T = unit> {}\nclass P<A, B: Fetcher<A> = Fetcher<A>> { all<T = Any?>(): T; }");
    ok("class B<T in (u8, str) = str> {}");
    bad(
        "class B<T in (u8, str) = bool> {}",
        "default `bool` isn't in its bound",
    );
    bad(
        "class B<T = U, U = u8> {}",
        "names `U`, which isn't declared before it",
    );
    bad("class B<T = T> {}", "names `T`");
    // Only a one-segment lexical path names a type parameter (§4).
    ok("interface Body {}\nclass Queue<Body = .Body> {}\nclass Stack<T = .Body, Body = u8> {}");
    ok("module \"m\" { interface Body {} export { Body }; }\nclass Heap<Body = \"m\".Body> {}");
    ok("interface Body {}\nclass C { each<Body = .Body>(x: Body); }\ntype Of<Body = .Body> = arr<Body>;");
    bad("class B<T = Missing> {}", "`Missing` isn't declared");
}

#[test]
fn never_is_only_a_result() {
    ok("f(): never throws;\ng(): never;\nh(cb: fn(u8) -> never);");
    bad("f(x: never);", "`never` is only a result");
    bad("f(): never?;", "`never?` is invalid");
    ok("f(): future<never>;\ng(cb: fn() -> future<never, err>);");
    bad("f(): arr<never>;", "`never` is only a result");
}

#[test]
fn never_is_a_futures_error() {
    ok("f(): future<bool, never>;\ng(cb: fn() -> future<unit, never>): arr<future<str, never>>;");
    ok("f(): future<never, never>;");
    ok("enum E extends err {}\nf(): future<bool, never> throws E;");
    bad("f() throws never;", "`never` is only a `future`'s error");
    bad(
        "f(cb: fn() throws never);",
        "`never` is only a `future`'s error",
    );
    bad(
        "enum E extends never {}",
        "extends `never`, which isn't declared",
    );
    bad("f(): future<bool, .never>;", "`.never` isn't declared");
    // An unresolved name is a lib's to declare, which `never` never is.
    let ir = text::parse("ir 1;\nf() throws never;").unwrap();
    let opts = Options {
        allow_unresolved: true,
        ..Default::default()
    };
    assert!(validate::validate_with(&ir, opts).is_err());
}

#[test]
fn nullable_once() {
    ok("f(x: str?);");
    ok("f(x: str!);");
    ok("f(x: str?!);");
}

#[test]
fn vec_elements_are_typed_array_types() {
    ok("f(a: u8[], b: Vec<f64>, c: i64[], d: f16[]);");
    bad(
        "f(a: bool[]);",
        "`bool[]`: the element must be a typed-array type",
    );
    bad("f(a: i53[]);", "the element must be a typed-array type");
    bad("f(a: Vec<str>);", "the element must be a typed-array type");
}

#[test]
fn views() {
    ok("class Crypto {\n  getRandomValues(@js(unshared) buf: *mut u8[]);\n}");
    ok("@js(args = (b, offset, data)) writeBuffer(b: Any, offset: u53, data: *u8[]);");
    ok("f(p: *u8[]?, q: *mut f32[]?, r: *buffer?);");
    bad("f(p: *u8[]?!);", "`*u8[]?!`: a view takes one empty");
    // An export's parameters are all the language's to own (§11).
    bad("export f(p: *u8[]);", "is only an import parameter type");
    bad(
        "export f(p: *mut f32[]?);",
        "is only an import parameter type",
    );
    bad(
        "f(a: *mut str[]);",
        "the element must be a typed-array type",
    );
    bad("f(): *u8[];", "is only an import parameter type");
    bad("f(cb: fn(*u8[]));", "is only an import parameter type");
    bad("f(p: arr<*u8[]>);", "is only an import parameter type");
    bad(
        "f(p: *bool[]);",
        "`*bool[]`: the element must be a typed-array type; use `arr<bool>`",
    );
    bad(
        "f(@js(unshared) p: u8[]);",
        "`@js(unshared)` applies to a view",
    );
    bad(
        "@js(cancel = p.length) f(p: *u8[]): future<unit>;",
        "the view `p` is used only in `@js(args)`",
    );
}

#[test]
fn sequences() {
    ok("f(a: arr<str>, b: arr<(u32, str)>, c: Arr<bool>, d: arr<u8[]>);");
    bad("f(a: u8[][]);", "use `arr<u8[]>`");
    bad(
        "f(a: str[]);",
        "`str[]`: the element must be a typed-array type; use `arr<str>`",
    );
    bad("f(a: (u32, str)[]);", "use `arr<(u32, str)>`");
    bad("f(a: Vec<bool>);", "use `Arr<bool>`");
}

#[test]
fn enum_literals() {
    ok("enum Method { @js(\"GET\") Get; @js(\"POST\") Post; Latest = .Post; @fallback Unknown; }");
    bad(
        "enum Method { @js(\"GET\") Get; Post; }",
        "unit arm `Post` needs its JS literal",
    );
    bad(
        "enum M { @js(\"a\") A; @js(\"a\") B; }",
        "both have the literal \"a\"",
    );
    ok("enum M { @js(true) True; @js(\"x\") X; @js(0) Zero; @js(\"0\") Zero2; @js(-1) NegOne; }");
    bad(
        "enum M { @js(1) A; @js(\"a\") B; @js(1) C; }",
        "arms `A` and `C` both have the literal 1",
    );
    bad(
        "enum M { @js(true) A; @js(true) B; }",
        "both have the literal true",
    );
    bad(
        "enum M: i32 { @js(1) A = 1; }",
        "crosses as its number, and has no literal",
    );
    bad(
        "enum M { @js(\"a\") @js(\"b\") A; }",
        "more than one literal",
    );
    // One spelling per number: a larger one is written as a float.
    bad(
        "enum M { @js(9007199254740992) A; @js(1) B; }",
        "literal 9007199254740992 is no safe integer",
    );
    ok("enum M { @js(9007199254740991) A; @js(9007199254740992.0) B; }");
    bad(
        "enum M { @js(\"a\") A(str); }",
        "only a unit arm that isn't `@fallback` has a literal",
    );
    bad(
        "enum M { @js(\"a\") A; @js(name = \"x\") B; }",
        "takes only a literal, an `instance`",
    );
}

#[test]
fn enum_carriers() {
    ok("enum Flags: u32 { Read = 1; Write = 2; ReadWrite = 3; }");
    ok("enum M { @js(\"a\") A = 3; @js(\"b\") B; }");
    bad("enum M { @js(\"a\") A = 0; }", "isn't from 1");
    bad(
        "enum M { @js(\"a\") A = 9223372036854775807; @js(\"b\") B; }",
        "isn't from 1",
    );
    bad(
        "enum M { @js(\"a\") A = 9223372036854775807; }\nenum N extends M { @js(\"b\") B; }",
        "isn't from 1",
    );
    bad(
        "enum M { @js(\"a\") A = 2147483647; @js(\"b\") B; }",
        "arm `B` takes the index 2147483648, which isn't from 1",
    );
    bad(
        "enum M { @js(\"a\") A = 2147483647; }\nenum N extends M { @js(\"b\") B; }",
        "arm `B` takes the index 2147483648, which isn't from 1",
    );
    bad(
        "enum M { @js(\"a\") A = 2; @js(\"b\") B = 2; }",
        "already has",
    );
    bad(
        "enum M { @js(\"a\") A; @fallback U = 2; }",
        "can't state the index 2",
    );
    bad("enum Flags: u8 { Read; }", "needs a numeric value");
    bad("enum Flags: u8 { Big = 256; }", "doesn't fit `u8`");
    bad("enum Flags: u8 { A = 1; B = 1; }", "already has");
    bad("enum Flags: u8 { A(str) = 1; }", "can't have a payload");
    bad("enum Flags: u8 { @js(\"a\") A = 1; }", "has no literal");
    bad(
        "enum Flags: u8 { A = 1; @fallback B = 2; }",
        "has no `@fallback`",
    );
}

#[test]
fn enum_fallbacks() {
    ok("enum Body { Text(str); @fallback Other(Any); }");
    bad(
        "enum M { @fallback A(Any); B(str); }",
        "must be the last arm",
    );
    bad("enum M { @fallback A(Any, str); }", "at most one payload");
    bad(
        "enum A { @js(\"a\") X; @fallback F; }\nenum B extends A { @fallback G; }",
        "more than one `@fallback`",
    );
}

#[test]
fn enum_hierarchies() {
    ok("enum KvError extends err { @js(instance = DOMException[name = \"NotFoundError\"]) NotFound(Str); }");
    bad(
        "enum E extends Missing { @js(\"a\") A; }",
        "`Missing`, which isn't declared",
    );
    bad(
        "class C {}\nenum E extends C { @js(\"a\") A; }",
        "isn't an enum",
    );
    bad(
        "enum A extends B { @js(\"a\") X; }\nenum B extends A { @js(\"b\") Y; }",
        "extends itself",
    );
    bad(
        "enum A { @js(\"a\") X; }\nenum B extends A { @js(\"b\") X; }",
        "arm name `X` appears twice",
    );
    bad(
        "enum A { @js(\"a\") X; }\nenum B { @js(\"b\") Y; }\nenum C extends A, B { @js(\"c\") Z; }",
        "has index 1, which `X` of `A` already has",
    );
    ok("enum A { @js(\"a\") X; }\nenum B { @js(\"b\") Y = 2; }\nenum C extends A, B { @js(\"c\") Z; }");
    bad(
        "enum A: u8 { X = 1; }\nenum B { @js(\"b\") Y; }\nenum C extends A, B {}",
        "different carriers",
    );
    bad("enum E {}", "`E` has no arms");
}

#[test]
fn enum_aliases() {
    ok("enum A { @js(\"a\") X; }\nenum B extends A { Y = .X; Z = .Y; }");
    bad("enum A { @js(\"a\") X; Y = .Missing; }", "names `.Missing`");
    bad("enum A { @js(\"a\") X; Y = .Z; Z = .Y; }", "names `.Z`");
    bad("enum A { @js(\"a\") X; X = .X; }", "appears twice");
}

#[test]
fn error_class_matches_need_a_payload() {
    ok("enum E extends err { @js(instance = TypeError) Bad(Str); }");
    bad(
        "enum E { @js(instance = TypeError) Bad; }",
        "an `instance` tests a payload",
    );
}

#[test]
fn instances() {
    ok("class Shape {}\n@js(instance = Shape[sides = 4]) interface Square extends Shape {}\n@js(instance = Square[color = \"red\"] | [kind = \"red\"]) interface Red {}\nenum E { @js(instance = Red[n = 1]) R(Any); S(Square); }");
    // In its own test a class names its JS value.
    ok("@js(instance = Tagged[tag = true]) class Tagged {}");
    // A property with no literal is tested for being there, beside any
    // other, and is a test where it's the only one.
    ok("class Shape {}\n@js(instance = Shape[area]) interface Solid extends Shape {}\n@js(instance = [body, kind = \"a\"] | [body, bodyUsed]) interface Body {}\nenum E { @js(instance = Solid[volume]) R(Any); @js(instance = [n]) N(Any); }");
    // A property is of a kind: a word, an IR class tested by its JS
    // value, or a JS global.
    ok("class Shape {}\nnamespace ns { class Deep {} }\n@js(instance = Shape[name: str, n: f64, on: bool, big: bigint, list: arr, at: Shape, far: ns.Deep, thrown: TypeError, sides = 4, edges]) interface Square extends Shape {}\nenum E { @js(instance = Square[content: arr]) Square(Square); @js(instance = [at: Shape]) N(Any); }");
    ok("module \"m\" { class Thing {}\n@js(instance = [at: Thing]) interface Has {}\nexport { Thing }; }\n@js(instance = [at: \"m\".Thing]) interface Far {}");
    // A property has one kind at most in an alternative, and may have
    // it in each.
    ok("@js(instance = [p: str] | [p: f64]) interface I {}");
    ok("@js(instance = [p: str, p: str, q: f64]) interface I {}");
    bad(
        "@js(instance = [p: str, q: bool, p: f64]) interface I {}",
        "the `instance` of `I` asks `p` to be of two kinds, `str` and `f64`: a property has one kind at most",
    );
    bad(
        "class Shape {}\nenum E { @js(instance = [at: Shape, at: arr]) A(Any); }",
        "the `instance` of arm `A` asks `at` to be of two kinds, `Shape` and `arr`",
    );
    bad(
        "interface Plain {}\n@js(instance = [at: Plain]) interface I {}",
        "the `instance` of `I` asks `at` to be a `Plain`, which is an interface: a kind is `str`, `f64`, `bool`, `bigint`, `arr` or a class with no `instance`",
    );
    bad(
        "@js(instance = [kind = \"a\"]) interface Tagged {}\nenum E { @js(instance = [at: Tagged]) A(Any); }",
        "the `instance` of arm `A` asks `at` to be a `Tagged`, which is an interface",
    );
    bad(
        "@js(instance = Tagged[tag = true]) class Tagged {}\n@js(instance = [at: Tagged]) interface I {}",
        "asks `at` to be a `Tagged`, which is a class with an `instance` of its own",
    );
    bad(
        "enum Mode { @js(\"a\") A; }\n@js(instance = [at: Mode]) interface I {}",
        "asks `at` to be a `Mode`, which is no class",
    );
    bad(
        "type Name = str;\n@js(instance = [at: Name]) interface I {}",
        "asks `at` to be a `Name`, which is no class",
    );
    bad(
        "@js(instance = [at: T]) interface I<T> {}",
        "asks `at` to be a `T`, which is no class",
    );
    bad(
        "@js(instance = I[k = 1]) interface I {}",
        "the `instance` of `I` is written in terms of itself",
    );
    bad(
        "@js(instance = B) class A {}\n@js(instance = A) interface B {}",
        "written in terms of itself",
    );
    bad(
        "enum E { @js(instance = I) A(Any); }\n@js(instance = J) interface I {}\n@js(instance = I) interface J {}",
        "the `instance` of arm `A` is written in terms of itself",
    );
    bad(
        "@js(instance = TypeError) export class C { new(); }",
        "`C` is exported",
    );
    bad(
        "@js(instance = TypeError) f(): u8;",
        "`instance` goes on a class, an interface or an enum arm",
    );
    bad(
        "@js(instance = TypeError) namespace n {}",
        "only `@js(name = ...)`",
    );
}

#[test]
fn an_error_arm_states_what_it_constructs() {
    ok("enum E extends err {\n  @js(instance = [code = 1], new = RangeError, args = ($payload, \"x\", 1, true, undefined)) A(Str);\n  @js(instance = TypeError, new = RangeError) B(Str);\n  @js(instance = DOMException[name = \"AbortError\"], args = ($payload, \"AbortError\")) C(Str);\n}");
    bad(
        "class C {}\nenum E { @js(instance = TypeError, new = TypeError) A(C); }",
        "`new` and `args` make the JS error of a `(Str)` arm, which `A` isn't",
    );
    bad(
        "class C {}\nenum E { @js(instance = TypeError, args = ($payload)) A(C); }",
        "`new` and `args` make the JS error of a `(Str)` arm, which `A` isn't",
    );
    bad(
        "interface I {}\nenum E extends err { @js(instance = I, new = I) A(Str); }",
        "the `new` of arm `A` names the interface `I`, which has no constructor",
    );
    bad(
        "enum E extends err { @js(instance = TypeError, args = (msg)) A(Str); }",
        "the `args` of arm `A` are `$payload` and constants",
    );
}

#[test]
fn throws_enums() {
    ok("enum KvError extends err { @js(instance = DOMException) NotFound(Str); }\nf() throws KvError;\ng(): future<u8, KvError>;\nh(cb: fn() -> unit throws KvError);\ni() throws;");
    ok("enum Own { @js(instance = TypeError) T(Str); @fallback Other(Str); }\nf() throws Own;");
    bad(
        "enum E { @js(instance = TypeError) T(Str); }\nf() throws E;",
        "must end in a `@fallback`",
    );
    bad(
        "enum E extends err { Code(u32); }\nf() throws E;",
        "only `(Str)` arms",
    );
    bad(
        "enum E extends err { Code(str); }\ng(): future<u8, E>;",
        "only `(Str)` arms",
    );
    bad("class C {}\nf() throws C;", "isn't an enum");
    bad("f() throws Missing;", "isn't declared");
}

#[test]
fn member_forms() {
    ok("get version(): str;\nset version(value: str);\nclass A { new(); static make(): A; get x(): u8; }");
    bad("new();", "a constructor must be inside a class");
    bad("static f();", "`static` applies to class members");
    bad(
        "class A { export f(); }",
        "`export` marks top-level members",
    );
    bad(
        "class A { get x(): unit; }",
        "getter `get x` needs a result",
    );
    bad("class A { set x(); }", "must give its one value");
    ok("class A { @js(args = (null)) set xWithNull(); }");
    ok("class A { @js(args = (v)) set x(v: str); }");
    bad(
        "class A { @js(args = (...v)) set x(v: arr<str>); }",
        "takes the one value",
    );
    bad(
        "class A { @js(args = (v, 1)) set x(v: str); }",
        "takes the one value",
    );
}

#[test]
fn a_property_is_one_field() {
    let e = "a property's setter takes what its getter reads";
    let two = "has two setters";
    let enums = "enum E { Str(str); Foo(Foo); }\nenum L { @js(\"a\") A; }\ninterface Foo {}\n";
    ok(&format!(
        "{enums}class A {{ get x(): E; set x(value: E); }}"
    ));
    // A setter's empties (IR.md §9): its type less `undefined`, and `null`
    // where the getter reads it.
    ok(&format!(
        "{enums}class A {{ get x(): E?; set x(value: E); }}"
    ));
    ok(&format!(
        "{enums}class A {{ get x(): E?; set x(value: E!); }}"
    ));
    ok(&format!(
        "{enums}class A {{ get x(): E!; set x(value: E!); }}"
    ));
    bad(
        &format!("{enums}class A {{ get x(): E!; set x(value: E); }}"),
        e,
    );
    bad(
        &format!("{enums}class A {{ get x(): E; set x(value: E!); }}"),
        e,
    );
    ok(&format!(
        "{enums}export class A {{ get x(): E!; set x(value: E?); }}"
    ));
    // Not a wider type, an enum holding the read, or a typed array's copy.
    bad(
        &format!("{enums}class A {{ get x(): L; set x(value: str); }}"),
        e,
    );
    bad(
        &format!("{enums}class A {{ get x(): Foo; set x(value: E); }}"),
        e,
    );
    bad("class A { get x(): arr<f64>?; set x(value: f64[]); }", e);
    // A setter never overloads.
    bad(
        &format!("{enums}class A {{ get x(): E; set x(value: E); set x(value: u8[]); }}"),
        two,
    );
    bad("class A { set x(value: str); set x(value: f64); }", two);
    // A setter of a constant takes no value.
    ok(&format!(
        "{enums}class A {{ get x(): Any?; @js(args = (null)) set x(); }}"
    ));
    // Nor is it the field's setter, beside one or beside setter methods.
    ok(&format!(
        "{enums}class A {{ get x(): E; @js(args = (\"a\")) set x(); set x(value: E); }}"
    ));
    ok(&format!(
        "{enums}class A {{ @js(getter, name = \"x\") getX(): E; @js(setter, name = \"x\") setX(value: Foo); @js(args = (\"a\")) set x(); }}"
    ));
    bad(
        &format!(
            "{enums}class A {{ get x(): Foo; @js(args = (\"a\")) set x(); set x(value: E); }}"
        ),
        e,
    );
    // The JS name is the property: a setter renamed onto it is its setter.
    bad(
        &format!("{enums}class A {{ get x(): Foo; @js(name = \"x\") set xWithStr(value: str); }}"),
        e,
    );
    // Top level, and static.
    ok(&format!("{enums}get x(): E;\nset x(value: E);"));
    bad(&format!("{enums}get x(): E;\nset x(value: Foo);"), e);
    ok(&format!(
        "{enums}class A {{ static get x(): E; static set x(value: E); set x(value: str); }}"
    ));
    bad(
        &format!("{enums}class A {{ static get x(): E; static set x(value: str); }}"),
        e,
    );
}

#[test]
fn a_getter_or_setter_method_reads_or_writes_a_property() {
    ok(
        r#"class A { @js(getter, name = "x") getX(): str; @js(setter, name = "x") setX(value: f64); }"#,
    );
    ok(r#"class A { @js(getter) static now(): f64; @js(setter) static level(value: f64); }"#);
    ok("@js(getter) version(): str;\n@js(setter) setVersion(value: str);");
    bad(
        "class A { @js(getter) getX(v: str): str; }",
        "`@js(getter)` applies to a method of no parameter",
    );
    bad(
        "class A { @js(setter) setX(): unit; }",
        "`@js(setter)` applies to a method of one parameter",
    );
    bad(
        "class A { @js(setter) setX(value: str): str; }",
        "`@js(setter)` applies to a method of one parameter",
    );
    bad(
        "class A { @js(getter) get x(): str; }",
        "`@js(getter)` applies to a method",
    );
    bad(
        "class A { @js(getter, setter) x(): str; }",
        "`@js(getter)` and `@js(setter)` exclude each other",
    );
    bad(
        r#"class A { @js(getter, args = ("a")) x(): str; }"#,
        "excludes `args`",
    );
}

#[test]
fn nested_optionals() {
    ok("f(a: str?!, b: Str?!, c: arr<f64!>, d: fn(Str!)): Request?!;\nclass Request {}");
    // Each empty is written once, `?` first: of a type built, not read.
    let mut ir = text::parse("ir 1;\nf(a: str?!);").unwrap();
    let ts_gen_abi::ir::Decl::Member(m) = &mut ir.items[0] else {
        unreachable!()
    };
    let ts_gen_abi::ir::Type::Nullable(inner, _) = &mut m.params[0].ty else {
        unreachable!()
    };
    **inner = ts_gen_abi::ir::Type::Nullable(Box::new(ts_gen_abi::ir::Type::Str), true);
    let es = validate::validate(&ir).unwrap_err();
    assert!(es[0].to_string().contains("a type's empties are"), "{es:?}");
    bad("f(a: unit?!);", "`unit?` is invalid");
    // An empty applies over an alias's.
    ok("type M = str?;\ntype N = str!;\nf(a: M?, b: M!, c: N?, d: N!);");
    // An alias through an empty to itself reaches no type.
    bad("type A = A?;\nf(a: A);", "reaches itself");
    bad("type A = B!;\ntype B = A?;\nf(a: A);", "reaches itself");
}

#[test]
fn parameters() {
    ok("f(a: str, b: Str!, @once cb: fn(u8));");
    bad("f(a: str, a: u8);", "parameter `a` is declared twice");
    ok("export f(b: Str!);");
    bad(
        "f(@once cb: u8);",
        "`@once` applies to a callback parameter",
    );
    bad("export f(@once cb: fn(u8));", "comes from JS");
    ok("f(@once cb: fn(u8)?);");
    ok("f(@once cb: fn(u8)!);");
    ok("f(@once cb: fn(u8)?!);");
    bad(
        "f(@once cb: u8?!);",
        "`@once` applies to a callback parameter",
    );
    ok("f(cb: fn(str, ...arr<f64>));\nf(cb: fn(...Arr<Any>));");
    bad(
        "f(cb: fn(...u8));",
        "a rest parameter is an `arr<T>` or `Arr<T>`",
    );
    bad(
        "f(cb: fn(...u8[]));",
        "a rest parameter is an `arr<T>` or `Arr<T>`",
    );
}

#[test]
fn attributes_belong_somewhere() {
    bad("@fallback f();", "`@fallback` goes on an enum arm");
    bad("@once f();", "`@once` goes inline on a callback parameter");
    bad("@once class A {}", "`@once` goes inline");
    bad("enum M { @once @js(\"a\") A; }", "`@once` goes inline");
    bad("@js(\"x\") f();", "a literal goes on an enum arm");
}

#[test]
fn a_feature_and_a_deprecation_are_stated_on_what_they_cover() {
    ok("@feature(\"d1\") class A { @feature(\"exec\") @deprecated(\"Use `run`.\") f(); }");
    ok("@feature(\"a\", \"b\") @deprecated namespace N { @feature(\"c\") f(); }");
    ok("@feature(\"a\") @deprecated module \"m\" { @deprecated type T = str; }");
    ok("@feature(\"a\") enum M { @deprecated(\"gone\") @js(\"a\") A; @js(\"b\") B; }");
    ok("class A { f(); @deprecated f(x: str); @deprecated new(); }");
    ok("enum M { @js(\"a\") A; @deprecated B = .A; }");
    bad(
        "enum M { @js(\"a\") A; @js(\"b\") B = .A; }",
        "can't have a payload or attributes",
    );
    ok("@feature(\"not a cargo name/\") @deprecated get v(): str;");
    bad("@feature(\"\") f();", "names no feature");
    bad(
        "@feature(\"a\", \"a\") f();",
        "`@feature(\"a\")` is stated twice",
    );
    bad(
        "@feature(\"a\") @feature(\"a\") class A {}",
        "is stated twice",
    );
    bad("@deprecated(\"\") f();", "says nothing");
    bad(
        "enum M { @feature(\"a\") @js(\"a\") A; }",
        "`@feature` goes on a declaration or a member",
    );
    bad(
        "class C<T in (Str, F64)> { @deprecated type R = match T { Str => str, F64 => f64 }; }",
        "go on the class of an associated type",
    );
}

#[test]
fn js_member_entries() {
    ok("class A {\n  get s(): Str!;\n  f(): future<Str!>;\n}");
    ok("interface I { @js(object) new(); }");
    bad(
        "class A { @js(object) f(); }",
        "`@js(object)` applies to an imported constructor, not `f`",
    );
    ok("class A { @js(index) at(i: u32): Str?; @js(index) setAt(i: u32, v: Str); }");
    bad(
        "class A { @js(index) get x(): u8; }",
        "`@js(index)` applies to a method",
    );
    ok("class A { @js(delete) removeAt(i: u32); @js(delete) static removeAt(key: str) throws; }");
    // A read with no result is no delete, which has an entry of its own.
    ok("class A { @js(index) touch(i: u32); @js(delete) touch(key: str); }");
    for member in [
        "@js(delete) get x(): u8;",
        "@js(delete) f();",
        "@js(delete) f(i: u32, v: Str);",
        "@js(delete) f(i: u32): bool;",
    ] {
        bad(
            &format!("class A {{ {member} }}"),
            "`@js(delete)` applies to a method taking an index, with no result",
        );
    }
    // A write has no result, as a setter has none.
    bad(
        "class A { @js(index) setAt(i: u32, v: Str): Str; }",
        "`@js(index)` applies to a method taking an index, or an index and a value to set with no result",
    );
    // A key stands where a JS name would, and nothing is called.
    for (entry, other) in [
        ("index, name = \"item\"", "name"),
        ("delete, symbol = iterator", "symbol"),
        ("index, args = (i, 1)", "args"),
        ("index, cancel = i", "cancel"),
    ] {
        bad(
            &format!("class A {{ @js({entry}) f(i: u32); }}"),
            &format!("has a key in place of a JS name and makes no call, so it excludes `{other}`"),
        );
    }
    // The globals and a namespace are objects, and a module's scope is none.
    ok("@js(index) at(k: str): Any;\nnamespace N { @js(delete) removeAt(k: str); }");
    ok("module \"m\" { namespace N { @js(index) at(k: str): Any; } export { N }; }");
    bad(
        "module \"m\" { @js(index) at(k: str): Any; export { at }; }",
        "`@js(index)` at the top of a module has no object to access an element of",
    );
    bad(
        "export class A { @js(delete) removeAt(i: u32); }",
        "`@js(delete)` applies to an import, not `removeAt`",
    );
    bad(
        "class A { @js(index, delete) f(i: u32); }",
        "`@js(index)` and `@js(delete)` exclude each other",
    );
    bad(
        "class A { @js(getter, delete) f(i: u32); }",
        "`@js(getter)` reads or writes the property, so it excludes `delete`",
    );
    ok("class A { @js(symbol = iterator) iterator(): Any; }");
    bad(
        "class A { @js(symbol = nope) f(): Any; }",
        "isn't a well-known symbol",
    );
    ok("class A { @js(symbol = toStringTag) get toStringTag(): str; @js(symbol = hasInstance) static hasInstance(v: Any?): bool; }");
    bad(
        "class A { @js(symbol = iterator) new(); }",
        "applies to a method, getter or setter",
    );
    bad(
        "class A { @js(name = \"x\", symbol = toStringTag) get tag(): str; }",
        "it excludes `name`",
    );
    bad(
        "class A { @js(this = t) on(t: Any); }",
        "isn't supported yet",
    );
    bad(
        "class A { @js(name = \"x\", name = \"y\") f(); }",
        "more than one `@js(name ...)`",
    );
}

#[test]
fn incoming_templates() {
    ok("class Mode { static get FAST(): str; }\nexport namespace u {\n  @js(args = (x, o? { mode = Mode.FAST, tag = t, n = 1 })) f(x: u8, o: Any?, t: Any?);\n  @js(args = (Mode.FAST)) g();\n}");
    bad(
        "class C { new(); get s(): Any; }\nexport namespace u { @js(args = (C.new())) f(); }",
        "`C.new()` in `@js(args)` of export `f` can't be matched",
    );
    bad(
        "export namespace u { @js(args = (o? { tag = t.x })) f(o: Any?, t: Any); }",
        "`t.x` in `@js(args)` of export `f` can't be matched",
    );
    bad(
        "class C { new(); }\nexport namespace u { @js(let c = C.new()) f(); }",
        "`let c` on `f` binds nothing",
    );
    bad(
        "export get version(): str;",
        "`get version` can't be a module export",
    );
    bad("export set version(v: str);", "can't be a module export");
    ok("export namespace u { get version(): str; }");
}

/// A rest parameter is the declaration's: the last parameter, a sequence,
/// and the one parameter a template spreads.
#[test]
fn rest_parameters() {
    ok("log(...rest: arr<Any>);");
    ok("class C {\n  new(...xs: Arr<f64>);\n  join(sep: str, ...parts: f64[]): str;\n}");
    // Apart from the list it would otherwise be.
    ok("log(xs: arr<Any>);\nlog(...xs: arr<Any>);");
    ok("export namespace app { sum(...xs: arr<f64>): f64; }");
    bad("log(...rest: Any);", "a rest parameter is a sequence");
    bad(
        "class C { set v(...xs: arr<str>); }",
        "and not a rest parameter",
    );
    // A template spreads the rest parameter, and no other.
    bad(
        "@js(args = (...rest)) log(rest: arr<Any>);",
        "spreads a rest parameter",
    );
    for template in [
        "args = (a, rest)",
        "args = (a, [rest])",
        "args = (a, { v = rest })",
        "args = (a, rest.length)",
        "let x = rest, args = (a, x)",
    ] {
        bad(
            &format!("@js({template}) log(a: str, ...rest: arr<Any>);"),
            "is a rest parameter, which a template reads as `...rest` alone",
        );
    }
    // A method that writes or indexes a JS property makes no call.
    for member in [
        "@js(setter) setItems(...xs: arr<str>);",
        "@js(index) get(...k: arr<str>): Any;",
        "@js(index) set(k: str, ...v: arr<str>);",
        "@js(delete) remove(...k: arr<str>);",
    ] {
        bad(
            &format!("class C {{ {member} }}"),
            "has no JS call to take a rest parameter",
        );
    }
    bad(
        "class C { @js(object = { xs = xs }) new(...xs: arr<str>); set xs(v: arr<str>); get xs(): arr<str>; }",
        "has no JS call to take a rest parameter",
    );
}

#[test]
fn args_templates() {
    ok("class Kv {\n  @js(args = (key, \"text\"))\n  getText(key: str): future<str?>;\n  @js(args = (b, undefined, a, 1, true, null))\n  f(a: str, b: u8);\n}");
    bad("@js(args = (a, a)) f(a: str);", "appears more than once");
    bad("@js(args = (b)) f(a: str);", "`b` isn't a parameter");
    ok("@js(args = (\"x\", ...rest)) log(...rest: arr<Any>);");
    bad(
        "@js(args = (...rest, 1)) log(...rest: arr<Any>);",
        "must be the last element",
    );
    bad(
        "@js(args = (...nope)) log(...rest: arr<Any>);",
        "has no parameter `nope`",
    );
    bad(
        "@js(args = (a), args = (a)) f(a: u8);",
        "more than one `@js(args ...)`",
    );
    // A template reads every parameter: through a path, or in a `let`.
    bad(
        "@js(args = (a)) f(a: u8, b: u8);",
        "`@js(args)` never uses the parameter `b` of `f`",
    );
    ok("class C { new(); get one(): C; }\n@js(args = (a.one, c), let c = [b]) f(a: C, b: u8);");
    // An argument is any expression: a new object, a class, a nested fill.
    ok("class C { new(); }\ninterface D { @js(object) new(); set a(v: u8); }\n@js(args = ({ a = a, b = { c = [d? { a = 1 }, undefined] } }, C, C.new(undefined)))\nf(a: u8, d: D?);");
    bad(
        "@js(args = ([a, { x = a }])) f(a: u8);",
        "`a` appears more than once in `@js(args)`",
    );
    bad(
        "@js(args = ({ x = d? { y = 1 } })) f(d: u8);",
        "`d? {..}` fills a nullable parameter",
    );
    bad(
        "export namespace u { @js(args = ({ a = 1 })) f(); }",
        "`{ a = 1 }` in `@js(args)` of export `f` can't be matched",
    );
}

#[test]
fn a_spread_is_a_template_element() {
    use ts_gen_abi::ir::{Decl, Expr, JsEntry};
    // The text can't write one anywhere else.
    let mut ir = text::parse("ir 1;\n@js(args = ([a])) f(a: arr<u8>);").unwrap();
    let Decl::Member(m) = &mut ir.items[0] else {
        panic!("a member")
    };
    let spread = Expr::Array(vec![Expr::Spread("a".into())]);
    m.meta.attrs.js = vec![JsEntry::Args(vec![spread])];
    let es = validate::validate(&ir).unwrap_err();
    let want = "`...a` is a template's last element";
    assert!(es.iter().any(|e| e.to_string().contains(want)), "{es:?}");
}

#[test]
fn fills_and_expressions() {
    let prelude = "class AbortSignal {}\nclass AbortController {\n  new();\n  get signal(): AbortSignal;\n  abort();\n}\ninterface RequestInit { set signal(v: AbortSignal); }\nclass Request {}\nclass Response {}\n";
    ok(&format!(
        "{prelude}@js(let c = AbortController.new(), args = (input, init? {{ signal = c.signal }}), cancel = c.abort)\nfetch(input: Request, init: RequestInit?): future<Response>;"
    ));
    ok(&format!(
        "{prelude}class Task {{ cancel(); }}\n@js(cancel = $result.cancel)\nrun(): future<Task>;"
    ));
    bad(
        &format!("{prelude}@js(args = (init? {{ signal = 1 }}))\nfetch(init: RequestInit);"),
        "fills a nullable parameter",
    );
    bad(
        &format!(
            "{prelude}@js(args = (init? {{ signal = 1, signal = 2 }}))\nfetch(init: RequestInit?);"
        ),
        "sets `signal` twice",
    );
    bad(
        &format!("{prelude}@js(let c = AbortController.new(), cancel = c.stop)\nfetch(): future<Response>;"),
        "`AbortController` has no member `stop`",
    );
    bad(
        &format!("{prelude}@js(let c = AbortController.make())\nf();"),
        "has no static member `make`",
    );
    bad(
        &format!("{prelude}@js(let c = Nope.new())\nf();"),
        "`Nope.new` names nothing in scope",
    );
    bad(
        &format!("{prelude}@js(cancel = $result.cancel)\nf(): u8;"),
        "needs a `future` result",
    );
    bad(
        &format!("{prelude}@js(let c = $result)\nf();"),
        "`$result` is only in scope",
    );
    bad(
        &format!("{prelude}@js(let a = AbortController.new())\nf(a: u8);"),
        "`let a` is already a name",
    );
    // An array literal, and a path through a nullable parameter, which
    // reads the parameter without supplying it.
    let joined = "class AbortSignal { static any(signals: arr<AbortSignal>): AbortSignal; }\nclass AbortController {\n  new();\n  get signal(): AbortSignal;\n  abort();\n}\ninterface RequestInit { get signal(): AbortSignal?; set signal(v: AbortSignal); }\nclass Response {}\n";
    ok(&format!(
        "{joined}@js(let c = AbortController.new(), args = (init? {{ signal = AbortSignal.any([init.signal, c.signal]) }}), cancel = c.abort)\nfetch(init: RequestInit?): future<Response>;"
    ));
    bad(
        &format!(
            "{joined}@js(let c = AbortController.new(), args = (init? {{ signal = AbortSignal.any([init.sign, c.signal]) }}))\nfetch(init: RequestInit?): future<Response>;"
        ),
        "`RequestInit` has no member `sign`",
    );
    bad(
        &format!("{joined}@js(args = (AbortSignal.any([c.signal])))\nfetch(): future<Response>;"),
        "`c.signal` names nothing in scope",
    );
    // A fill of a `let`: an object the bridge makes for the call.
    ok(&format!(
        "{joined}interface Init {{ @js(object) new(); set signal(v: AbortSignal); }}\n@js(let i = Init.new(), let c = AbortController.new(), args = (i? {{ signal = c.signal }}), cancel = c.abort)\nfetch(): future<Response>;"
    ));
    bad(
        &format!("{joined}@js(args = (i? {{ signal = 1 }}))\nfetch(): future<Response>;"),
        "`fetch` has no parameter `i`",
    );
    bad(
        "export namespace u { @js(args = ([1])) f(); }",
        "`[1]` in `@js(args)` of export `f` can't be matched",
    );
}

#[test]
fn object_constructors() {
    let kind = "enum Kind { @js(\"a\") A; @js(\"b\") B; }\n";
    // IR.md §7's example, with a declared enum for its union.
    ok(&format!(
        "{kind}interface Keep {{
  @js(object = {{ a = a, b = b }})
  new(a: str, b: str?);
  get a(): str;
  set a(value: str);
  get b(): str?;
  set b(value: str);
  get c(): f64?;
  set c(value: f64);
}}
interface Disc {{
  @js(object = {{ kind = \"a\", id = id }})
  new a(id: str);
  @js(object = {{ kind = \"b\" }})
  new b();
  get kind(): Kind;
  get id(): str?;
}}"
    ));
    // A parent's property, at the parent's type arguments; a property's
    // type less its empties; one arm of its union; a constant it holds.
    ok(&format!(
        "{kind}enum Body {{ Text(str); Bytes(u8[]); }}
type Name = str;
interface Base<T> {{ get v(): T; get n(): arr<Name>?!; }}
interface Kid<U> extends Base<arr<str>> {{
  @js(object = {{ v = v, n = n, body = text, kind = k, on = true, off = null, at = 1, own = u, lit = \"x\" }})
  new(v: arr<Name>, n: arr<str>!, text: str, k: Kind, u: U);
  get body(): Body?;
  get kind(): Kind;
  get on(): bool;
  get off(): Kid<U>!;
  get at(): u8?;
  get own(): U;
  get lit(): str;
}}"
    ));
    // Any other expression is the call DSL's, and may read a `let`.
    ok("class C { new(); get one(): C; }
interface I {
  @js(let c = C.new(), object = { a = c.one, b = [p.one, c], d = C.new() })
  new(p: C);
  get a(): C; get b(): arr<C>; get d(): C;
}");
    ok("interface R { @js(index) at(key: str): f64?; @js(object = { any = n }) new(n: f64); }");
    // Beside an index, its own or a parent's, a property is still what
    // its getter reads, and any other field the index's value.
    let open = |fill: &str, params: &str| {
        format!(
            "interface P {{ @js(index) at(i: u32): f64?; }}
interface R extends P {{ @js(object = {{ {fill} }}) new({params}); get name(): str; }}
interface O {{ @js(index) at(key: str): Any?; @js(object = {{ {fill} }}) new({params}); get name(): str; }}"
        )
    };
    ok(&open("name = s, any = n", "s: str, n: f64"));
    bad(
        &open("name = n", "n: f64"),
        "the property `name` is `str`, which doesn't hold `n: f64`",
    );
    ok("module \"m\" { interface H { @js(object = { a = a }) new(a: u8); get a(): u8; } }");

    let i = |fill: &str, rest: &str| {
        format!("interface I {{ @js({fill}) {rest} get a(): str; get b(): str?; }}")
    };
    bad(
        "export class A { @js(object) new(); }",
        "`@js(object)` applies to an imported constructor, not `new`",
    );
    bad(
        &i("object, args = ()", "new();"),
        "`new`: `@js(object)` builds the object, so it excludes `args`",
    );
    bad(
        &i("object, new = W", "new();"),
        "`@js(new = W)` applies to an imported constructor",
    );
    bad(
        &i("object = { a = \"x\" }, object", "new();"),
        "more than one `@js(object ...)`",
    );
    bad(
        &i("object = { a = a, a = \"x\" }", "new(a: str);"),
        "`@js(object)` sets `a` twice",
    );
    bad(
        &i("object = { z = a }", "new(a: str);"),
        "`@js(object)` sets `z`, which isn't a property of `I`",
    );
    bad(
        &i("object = { a = a, b = a }", "new(a: str);"),
        "`a` appears more than once in `@js(object)`",
    );
    bad(
        &i("object = { a = a }", "new(a: str, b: str);"),
        "`@js(object)` never uses the parameter `b` of `new`",
    );
    bad(
        &i("object = { a = z }", "new();"),
        "`z` isn't a parameter of `new` or a `let`",
    );
    for e in ["a", "p? { a = a }", "[{ a = a }]"] {
        bad(
            &i(&format!("object = {e}"), "new(a: str, p: I?);"),
            &format!("`@js(object = {e})` on `new` isn't a fill"),
        );
    }
    for (fill, rest, needle) in [
        (
            "a = a",
            "new(a: u8);",
            "`a` is `str`, which doesn't hold `a: u8`",
        ),
        (
            "a = a",
            "new(a: str?);",
            "`a` is `str`, which doesn't hold `a: str?`",
        ),
        (
            "b = b",
            "new(b: str!);",
            "`b` is `str?`, which doesn't hold `b: str!`",
        ),
        ("a = 1", "new();", "`a` is `str`, which doesn't hold `1`"),
        (
            "b = null",
            "new();",
            "`b` is `str?`, which doesn't hold `null`",
        ),
    ] {
        bad(
            &i(&format!("object = {{ {fill} }}"), rest),
            &format!("`@js(object)`: the property {needle}"),
        );
    }
    bad(
        &format!(
            "{kind}interface D {{ @js(object = {{ kind = \"c\" }}) new(); get kind(): Kind; }}"
        ),
        "the property `kind` is `Kind`, which doesn't hold `\"c\"`",
    );
    bad(
        "enum Body { Text(str); Bytes(u8[]); }
interface D { @js(object = { body = n }) new(n: f64); get body(): Body; }",
        "the property `body` is `Body`, which doesn't hold `n: f64`",
    );
    // An enum's arms are the property's, and a recursive alias is the
    // type it spells.
    ok("type Next = fn(Next);
enum Pick { @js(\"a\") A; @js(\"b\") B; }
enum Whole { F64(f64); @js(\"auto\") Auto; }
enum From { Str(str); Bytes(u8[]); }
enum To { Next(Next); Str(str); }
interface U {
  @js(object = { kind = \"a\", pick = \"b\", from = text, to = n, on = next, all = whole })
  new(text: str, n: Next, next: Next, whole: Whole);
  get kind(): Pick;
  get pick(): Pick?;
  get from(): From?;
  get to(): To;
  get on(): Next;
  get all(): Whole;
}");
    bad(
        "enum V { Str(str); F64(f64); }
interface D { @js(object = { v = n }) new(n: bool); get v(): V; }",
        "the property `v` is `V`, which doesn't hold `n: bool`",
    );
    // Several of its arms are held as an enum of them, and a typed array
    // as the copy of it.
    ok("enum Code { @js(\"a\") A; @js(\"b\") B; }
enum Floats { Float32Array(Float32Array); Arr(arr<f64>); }
class Float32Array {}
class Uint8Array {}
enum XY { @js(\"x\") X; @js(\"y\") Y; }
enum Mode { Bool(bool); @js(\"x\") X; @js(\"y\") Y; }
enum CodeOrF64 { Code(Code); F64(f64); }
enum StrOrF64 { Str(str); F64(f64); }
enum Some { Str(str); F64(f64); Floats(Floats); }
enum Bytes { Str(str); Uint8Array(Uint8Array); }
interface S {
  @js(object = { mode = mode, code = code, some = some, bytes = bytes, weights = weights })
  new(mode: XY, code: Code, some: StrOrF64, bytes: u8[], weights: f32[]);
  get mode(): Mode;
  get code(): CodeOrF64;
  get some(): Some;
  get bytes(): Bytes;
  get weights(): Floats;
}");
    bad(
        "enum AC { @js(\"a\") A; @js(\"c\") C; }
enum V { @js(\"a\") A; @js(\"b\") B; F64(f64); }
interface D { @js(object = { v = n }) new(n: AC); get v(): V; }",
        "the property `v` is `V`, which doesn't hold `n: AC`",
    );
    bad(
        "class Uint8Array {}
interface D { @js(object = { v = n }) new(n: u16[]); get v(): Uint8Array; }",
        "the property `v` is `Uint8Array`, which doesn't hold `n: u16[]`",
    );
    // A setter alone is no property (§13).
    bad(
        "interface D { @js(object = { a = a }) new(a: str); set a(v: str); }",
        "sets `a`, which isn't a property of `D`",
    );
    // A field names the JS property: a renamed getter's `@js(name)`, a
    // parent's too, and not the name the IR gives it.
    let renamed = |field: &str| {
        format!(
            "interface Base {{ @js(name = \"kebab-case\") get kebabCase(): str; }}
interface R extends Base {{
  @js(object = {{ {field} = v, \"new\" = n }}) new(v: str, n: f64);
  @js(name = \"new\") get new_(): f64;
}}"
        )
    };
    ok(&renamed("\"kebab-case\""));
    bad(
        &renamed("kebabCase"),
        "`@js(object)` sets `kebabCase`, which isn't a property of `R`",
    );
    bad(
        "interface R { @js(object = { new_ = n }) new(n: f64); @js(name = \"new\") get new_(): f64; }",
        "`@js(object)` sets `new_`, which isn't a property of `R`",
    );
    // A property under a symbol has no name for a field.
    bad(
        "interface R { @js(object = { tag = t }) new(t: str); @js(symbol = toStringTag) get tag(): str; }",
        "`@js(object)` sets `tag`, which isn't a property of `R`",
    );
}

#[test]
fn inherited_members_type_check() {
    ok("class Base { get x(): Base; }\nclass Kid extends Base {}\n@js(args = (k.x.x)) f(k: Kid);");
}

#[test]
fn colliding_keys() {
    ok("class Kv { get(key: str): str; get(key: u8): str; }");
    bad(
        "class Kv { get(key: str): str; get(name: str): u8; }",
        "the key `Kv#get(str)` is declared twice",
    );
    bad(
        "f(a: str);\nf(b: str);",
        "the key `f(str)` is declared twice",
    );
    ok("module \"a\" { f(a: str); export { f }; }\nmodule \"b\" { f(a: str); export { f }; }");
}

#[test]
fn modules() {
    ok("module \"m\" { class A {} export { A, A as default }; }");
    bad(
        "module \"m\" { export { A }; }",
        "exports `A`, which it doesn't declare",
    );
    bad(
        "module \"m\" { class A {} export { A, A }; }",
        "exports `A` twice",
    );
    // A type is exported as a value is, under as many names.
    ok("module \"m\" { interface A {} type B = A; enum E { @js(\"a\") X; } namespace n { interface I {} } export { A, A as Other, A as default, B, E, n }; }");
    ok("module \"m\" { interface A {} @js(name = \"A\") get a(): A; export { A }; }");
    bad(
        "module \"m\" { interface A {} export { B }; }",
        "exports `B`, which it doesn't declare",
    );
    bad(
        "module \"m\" { interface A {} type B = A; export { A as X, B as X }; }",
        "exports `X` twice",
    );
    // A renamed type is listed by its IR name, which paths name.
    ok("module \"m\" { @js(name = \"H\") interface H2 {} export { H2 as H }; }");
    bad(
        "module \"m\" { @js(name = \"H\") interface H2 {} export { H }; }",
        "exports `H`, which it doesn't declare",
    );
    // A local is named by a path, from outside the block too.
    ok("module \"m\" { interface Local {} interface A { get l(): Local; } export { A }; }\nf(l: \"m\".Local);");
    bad("module \"m\" { export f(); }", "can't export");
    bad("module \"m\" { export class C {} }", "can't export");
    bad("module \"m\" { export namespace n {} }", "can't export");
}

#[test]
fn a_class_extends_one_class_and_implements_interfaces() {
    let prelude = "class Base { base(); }\ninterface Mixin { get on(): bool; set on(value: bool); go(n: f64); }\n";
    let ok = |src: &str| ok(&format!("{prelude}{src}"));
    let bad = |src: &str, needle: &str| bad(&format!("{prelude}{src}"), needle);
    ok("class C extends Base implements Mixin { get on(): bool; go(); }");
    ok("interface I extends Base, Mixin {}");
    bad(
        "class Other {}\nclass C extends Base, Other {}",
        "it extends one, and implements interfaces",
    );
    bad("class C extends Mixin {}", "which it implements");
    bad(
        "type M = Mixin;\nclass C extends M {}",
        "which it implements",
    );
    bad("class C implements Base {}", "which is no interface");
    bad(
        "enum E { A(str); }\nclass C implements E {}",
        "which is no interface",
    );
    bad(
        "class C implements Mixin { get on(): bool; }",
        "has no `go`: it declares each member of an interface it implements",
    );
    // A member is the property it is in JS, whatever it is named and
    // however it is read.
    ok("class C implements Mixin { @js(name = \"on\") isOn(): bool; @js(name = \"go\") go2(); }");
    ok("interface Keyed { @js(symbol = iterator) iterator(): Any; }\nclass C implements Keyed { @js(symbol = iterator) iterator(): Any; }");
    bad(
        "interface Keyed { @js(symbol = iterator) iterator(): Any; }\nclass C implements Keyed { iterator(): Any; }",
        "has no `@@iterator`",
    );
    // A static, or a constructor, is the interface's own.
    ok("interface Made { @js(object) new(); static make(): Made; }\nclass C implements Made {}");
    // What an interface extends is the class's too, and what the class
    // extends has is the class's.
    bad(
        "interface More extends Mixin { more(); }\nclass C implements More { more(); }",
        "has no `on`",
    );
    ok("interface More extends Mixin { more(); }\nclass P implements Mixin { get on(): bool; go(); }\nclass C extends P implements More { more(); }");
    bad(
        "interface Based extends Base {}\nclass C implements Based {}",
        "has no `base`",
    );
    ok("interface Based extends Base {}\nclass C extends Base implements Based {}");
    ok("type M<T> = Mixin;\nclass C implements M<str> { get on(): bool; go(); }");
    // An alias is what it names, among its members too.
    bad("type M = Mixin;\nclass C implements M {}", "has no `on`");
    ok("type B = Base;\ninterface Based extends Base {}\nclass C extends B implements Based {}");
}

#[test]
fn export_classes() {
    let prelude = "class DurableObjectState {}\nclass DurableObject { new(); }\n";
    ok(&format!(
        "{prelude}export class Counter extends DurableObject {{\n  @js(super = (ctx))\n  new(ctx: DurableObjectState);\n  static create(): Counter;\n}}"
    ));
    bad(
        "class A {}\nclass B {}\nexport class C extends A, B {}",
        "it extends one, and implements interfaces",
    );
    bad(
        "interface I {}\nexport class C extends I {}",
        "may extend only an imported class",
    );
    bad(
        "export class A {}\nexport class C extends A {}",
        "may extend only an imported class",
    );
    // A handle of a class with an imported base and no live wrapper is a
    // bridge `TypeError` at runtime, not a validation error.
    ok("class Base { new(a: u8); }\nexport class C extends Base { new(); static create(): C; }");
    ok("class Base { new(a: u8); }\nexport class C extends Base { new(); }\nf(c: C);");
    ok("class Base { new(a: u8); }\nexport class C extends Base { @js(super = (1)) new(); }\nexport g(c: C);");
    bad(
        "class A { @js(super = (1)) new(); }",
        "an exported class's constructor",
    );
    bad(
        "export class A { @js(super = (b)) new(a: u8); }",
        "`b` isn't a parameter",
    );
}

#[test]
fn the_end_to_end_example_validates_in_full() {
    ok("enum FetchError extends err {\n  @js(instance = DOMException[name = \"AbortError\"]) Aborted(Str);\n}\nclass AbortSignal { static any(signals: arr<AbortSignal>): AbortSignal; }\nclass AbortController { new(); get signal(): AbortSignal; abort(); }\ninterface RequestInit { get signal(): AbortSignal?; set signal(v: AbortSignal); }\nclass Env {}\nclass ExecutionContext {}\nclass Request {\n  get url(): str;\n}\nclass Response {\n  new(body: str);\n}\n@js(\n  let c = AbortController.new(),\n  args = (input, init? { signal = AbortSignal.any([init.signal, c.signal]) }),\n  cancel = c.abort,\n)\nfetch(input: Request, init: RequestInit?): future<Response, FetchError>;\nexport namespace default {\n  fetch(request: Request, env: Env, ctx: ExecutionContext): future<Response>;\n}\n");
}

#[test]
fn unresolved_names_are_allowed_in_fragments() {
    let ir = text::parse("ir 1;\nclass A extends Body { f(e: Event): Response throws KvError; }\nenum E extends Base { @js(\"a\") A; }\n@js(let c = AbortController.new()) g();\n").unwrap();
    assert!(validate::validate(&ir).is_err());
    validate::validate_with(
        &ir,
        Options {
            allow_unresolved: true,
            ..Default::default()
        },
    )
    .unwrap();
}

#[test]
fn with_resolves_against_supplied_libs() {
    let lib = text::parse(
        "ir 1;\nlib std;\n\nclass Date {\n  getTime(): f64;\n}\n\ninterface Map<K, V> {}\n",
    )
    .unwrap();
    assert_eq!(
        text::print(&lib),
        "ir 1;\nlib std;\n\nclass Date {\n  getTime(): f64;\n}\n\ninterface Map<K, V> {}\n"
    );
    let src = "ir 1;\nwith std;\n\nclass Event {\n  get timeStamp(): Date;\n  get tags(): Map<Str, Date>;\n}\n";
    let ir = text::parse(src).unwrap();
    assert_eq!(text::print(&ir), src);
    let libs = std::slice::from_ref(&lib);
    let with = |ir| {
        validate::validate_with(
            ir,
            Options {
                libs,
                ..Default::default()
            },
        )
        .map_err(|es| es.iter().map(|e| e.to_string()).collect::<Vec<_>>())
    };
    with(&ir).unwrap();
    // Without the lib, or without naming it, its declarations don't resolve.
    let es = validate::validate(&ir).unwrap_err();
    assert!(es[0]
        .to_string()
        .contains("`with std;` needs the lib IR `std`"));
    let unnamed = text::parse(&src.replace("with std;\n", "")).unwrap();
    assert!(with(&unnamed).unwrap_err()[0].contains("`Date` isn't declared"));
    // The lib's arity holds, and the IR's own declarations shadow the lib's.
    let arity = text::parse(&src.replace("Map<Str, Date>", "Map<Date>")).unwrap();
    assert!(with(&arity).unwrap_err()[0].contains("takes 2 type arguments"));
    let own = text::parse(
        &format!("{src}\ninterface Map<V> {{}}\n").replace("Map<Str, Date>", "Map<Date>"),
    )
    .unwrap();
    with(&own).unwrap();
    // A member named `with` isn't a header.
    ok("with(x: f64);");
}

#[test]
fn module_declarations_need_a_js_value() {
    ok("module \"m\" { class A { f(); } export { A }; }");
    ok("module \"m\" { interface H { f(); @js(object) new(); } namespace n { class B {} } export { n }; }");
    bad(
        "module \"m\" { class H { f(); } }",
        "the class `H` in module \"m\" has no JS value: export it, or declare it as an interface",
    );
    bad(
        "module \"m\" { interface H { static make(); } }",
        "`H.make` in module \"m\" has no JS value, since `H` isn't exported",
    );
    bad(
        "module \"m\" { interface H { new(); } }",
        "`H.new` in module",
    );
    bad(
        "module \"m\" { namespace n { class B {} } }",
        "the class `n.B` in module",
    );
    bad(
        "module \"m\" { f(); }",
        "`f` in module \"m\" has no JS value, since it isn't exported",
    );
    ok("module \"m\" { @js(name = \"g\") f(); export { g }; }");
}

#[test]
fn associated_types_cover_their_bound() {
    let decls = "enum A { @js(\"a\") A; }\nenum B { @js(\"b\") B; }\nenum PA { @js(\"as\") As; }\nenum PB { @js(\"bs\") Bs; }\n";
    let with = |class: &str| format!("{decls}{class}");
    ok(&with(
        "interface I<U in (A, B)> {\n  type P = match U { A => PA, B => PB };\n  get p(): P?;\n  set p(value: P);\n}",
    ));
    bad(
        &with("interface I<U in (A, B)> { type P = match U { A => PA }; }"),
        "`I.P` needs one row per element of `U`'s bound, in order: A, B",
    );
    bad(
        &with("interface I<U in (A, B)> { type P = match U { B => PB, A => PA }; }"),
        "one row per element",
    );
    bad(
        &with("interface I<U: A> { type P = match U { A => PA }; }"),
        "`I.P` matches `U`, which has no `in (..)` bound",
    );
    bad(
        &with("interface I<U in (A)> { type P = match V { A => PA }; }"),
        "`I.P` matches `V`, which isn't a type parameter of `I`",
    );
    bad(
        &with("interface I<U in (A)> { type P = match U { A => Missing }; }"),
        "`Missing` isn't declared",
    );
    bad(
        &with("interface I<U in (A)> { type U = match U { A => PA }; }"),
        "`I.U` is declared twice",
    );
    bad(
        &with("interface I<U in (A)> {}\nf(): P;"),
        "`P` isn't declared",
    );
}

/// A lookup by a key left open states what it reads as erased (§13):
/// the type of every property it reads, an enum with each as an arm, or
/// a class each extends.
#[test]
fn a_lookup_states_what_every_property_is() {
    let m = "class Event {}
class Message extends Event {}
class Close extends Event {}
class Other {}
enum Value { F64(f64); Str(str); }
enum Narrow { F64(f64); }
interface Sizes { get width(): f64; get label(): str; }
interface Events { get message(): Message; get close(): Close?; }
interface Models { get one(): Sizes; get two(): Sizes; }
interface Open<V> { @js(index) at(key: str): V?; }
";
    let f = |ty: &str| format!("{m}f<K in keyof Sizes>(k: K): {ty};");
    ok(&f("Sizes[K] = Value"));
    ok(&f("Sizes[K] = Value?"));
    ok(&f("Sizes[K] = Any"));
    ok(&f("fn(Sizes[K] = Value)"));
    ok(&f("arr<Sizes[K] = Value>"));
    ok(&f("(Sizes[K] = Value)?"));
    bad(
        &f("Sizes[K]"),
        "`Sizes[K]`: a lookup by a key left open states what it reads as, `Sizes[K] = T`",
    );
    bad(
        &f("Sizes[K] = f64"),
        "`Sizes[K] = f64`: a property is `str`, which `f64` isn't, nor has as an arm",
    );
    bad(
        &f("Sizes[K] = Narrow"),
        "a property is `str`, which `Narrow` isn't, nor has as an arm",
    );
    bad(&f("Sizes[K] = Missing"), "`Missing` isn't declared");
    let g = |ty: &str| format!("{m}g<K in keyof Events>(k: K): {ty};");
    ok(&g("Events[K] = Event?"));
    ok(&g("Events[K] = Any"));
    bad(
        &g("Events[K] = Event"),
        "a property is `Close?`, which `Event` isn't, nor has as an arm",
    );
    bad(
        &g("Events[K] = Other?"),
        "a property is `Message`, which `Other?` isn't, nor has as an arm",
    );
    let h = |ty: &str| format!("{m}h<K in keyof Models>(k: K): {ty};");
    ok(&h("Models[K] = Sizes"));
    ok(&h("Models[K][\"width\"] = f64"));
    bad(
        &h("Models[K][\"width\"]"),
        "a lookup by a key left open states what it reads as",
    );
    bad(
        &h("(Models[K] = Sizes)[\"width\"] = f64"),
        "only the last index of a lookup states what it reads as",
    );
    ok(&format!(
        "{m}class C<N: Open<Event>> {{ on<K in keyof N>(k: K): N[K] = Event; }}"
    ));
    bad(
        &format!("{m}class C<N: Open<Event>> {{ on<K in keyof N>(k: K): N[K] = Message; }}"),
        "a property is `Event`, which `Message` isn't, nor has as an arm",
    );
}

#[test]
fn keys_are_of_a_map() {
    let m = "interface M { get a(): f64; }\n";
    ok(&format!(
        "{m}class C {{ f<K in keyof M>(k: K): M[K] = f64; g(): M[\"a\"]; }}"
    ));
    ok("interface R<V> { @js(index) at(key: str): V?; }\nclass C<N: R<f64>> { f<K in keyof N>(k: K): N[K] = f64; }");
    bad(
        "class C<N> { f<K in keyof N>(k: K); }",
        "isn't a class or an interface",
    );
    bad(
        &format!("{m}class C {{ f(k: str): M[str]; }}"),
        "an index is a literal type or a `keyof` parameter",
    );
    bad(
        &format!("{m}class C {{ g(): M[\"b\"]; }}"),
        "no such property",
    );
    bad(
        &format!("{m}class C {{ f<K in keyof M = str>(k: K); }}"),
        "has no default",
    );
}

/// A literal type is a key, never a value's type (§13): it stands where a
/// type is named, and not where a value crosses.
#[test]
fn literal_types_name_and_never_cross() {
    let decls = "interface M { get a(): f64; get b(): str; }
class Box<T> { get v(): T; set v(value: T); }
type One = \"a\";
type Two = One;
";
    let ok = |src: &str| ok(&format!("{decls}{src}"));
    for named in [
        // A type argument, written or through an alias.
        "f(a: Box<\"a\">, b: Box<1>, c: Box<true>): Box<One>;",
        // An `in` bound's entry, and the argument it takes.
        "class C<U in (\"a\", \"b\")> { get v(): U; }\nf(a: C<\"a\">);",
        // A `match` row, and its type.
        "interface R<U in (\"a\", \"b\")> {
  type P = match U { \"a\" => \"x\", \"b\" => f64 };
  get v(): P;
}",
        // An index key.
        "f(): M[\"a\"];",
        // An alias's own type.
        "type A = \"a\";\ntype N = 1;\ntype T = true;",
        // What a type parameter is instantiated to: a key, a class's argument.
        "f<K in keyof M>(k: K, of: arr<K>, on: fn(K) -> K): future<K>;",
        // A constant of the call, which is no parameter.
        "@js(args = (\"a\", 1, true))\nf();",
    ] {
        ok(named);
    }
    for (crossing, written, base) in [
        ("f(a: \"a\");", "\"a\"", "str"),
        ("export f(a: 1);", "1", "f64"),
        ("f(): true;", "true", "bool"),
        ("export f(): \"a\";", "\"a\"", "str"),
        ("class C { get v(): \"a\"; }", "\"a\"", "str"),
        ("class C { set v(value: \"a\"); }", "\"a\"", "str"),
        ("class C { new(a: 1); }", "1", "f64"),
        ("f(cb: fn(\"a\"));", "\"a\"", "str"),
        ("f(cb: fn() -> \"a\");", "\"a\"", "str"),
        ("f(a: arr<\"a\">);", "\"a\"", "str"),
        ("f(a: (\"a\", u8));", "\"a\"", "str"),
        ("f(): future<\"a\">;", "\"a\"", "str"),
        ("enum E { A(\"a\"); B(u8); }", "\"a\"", "str"),
        ("f(a: \"a\"?);", "\"a\"", "str"),
        ("f(): 1!;", "1", "f64"),
        ("enum E { A(arr<\"a\">); B(u8); }", "\"a\"", "str"),
        // Through an alias, which is its type where it's used.
        ("f(a: One);", "One", "str"),
        ("f(): Two;", "Two", "str"),
        ("f(a: arr<One>);", "One", "str"),
        ("class C { get v(): One?; }", "One", "str"),
        // Inside an alias's type, which is a value's wherever it's used.
        ("type T = (false, u8);", "false", "bool"),
        ("type T = fn(One);", "One", "str"),
    ] {
        bad(
            &format!("{decls}{crossing}"),
            &format!(
                "`{written}` is a literal type, whose one value doesn't cross: a parameter that takes only it is a constant of `@js(args = (...))`, and a result that is only it is a `{base}`"
            ),
        );
    }
}

#[test]
fn a_union_type_is_no_type() {
    let decls = "class Blob {}\nclass Foo {}\ninterface M { get a(): str; get b(): Blob; }\nenum Body { Str(str); Blob(Blob); }\n";
    let ok = |src: &str| ok(&format!("{decls}{src}"));
    let bad = |src: &str| {
        bad(
            &format!("{decls}{src}"),
            "a union is a declared enum: declare an `enum` of its arms and name it",
        )
    };
    ok("f(a: Body, b: Body?, c: arr<Body>): Body;");
    bad("f(a: str | Blob);");
    bad("f(): \"auto\" | f64;");
    bad("f(a: str | Blob);");
    bad("type U = str | Blob;");
    bad("f(a: arr<str | Blob>);");
    bad("f(a: Map<Str, Str | Blob>);");
    bad("f(a: fn(str | Blob));");
    bad("f(): future<str | Blob>;");
    bad("class C<T: Foo | Blob> {}");
    bad("class C<T = Foo | Blob> {}");
    bad("class C<T in (Foo | Blob, Str)> {}");
    bad("enum E { A(str | Blob); B(Foo); }");
    bad("f<K in keyof M>(k: K): M[K] = str | Blob;");
    bad("f(a: (str | Blob)?);");
    // A runtime test's alternatives are no type.
    ok("@js(instance = [kind = \"a\"] | [kind = \"b\"])\ninterface Tagged { get kind(): str; }");
}

/// The text has no spelling for an arm of `null`, which an IR built in
/// memory can hold.
#[test]
fn an_arms_literal_is_not_null() {
    use ts_gen_abi::ir::{Decl, JsEntry, Literal};
    let mut ir = text::parse("ir 1;\nenum M { @js(\"a\") A; @js(true) B; }\n").unwrap();
    let Some(Decl::Enum(e)) = ir.items.first_mut() else {
        panic!("an enum");
    };
    e.arms[1].meta.attrs.js = vec![JsEntry::Literal(Literal::Null)];
    let es = validate::validate(&ir).unwrap_err();
    assert!(
        es.iter().any(|e| e.message.contains("`null` is an empty")),
        "{es:?}"
    );
}

#[test]
fn an_interface_implements_nothing() {
    use ts_gen_abi::ir::Decl;
    let mut ir =
        ts_gen_abi::text::parse("ir 1;\ninterface A {}\ninterface I extends A {}\n").unwrap();
    let Decl::Class(i) = &mut ir.items[1] else {
        panic!()
    };
    i.implements = std::mem::take(&mut i.extends);
    let errors = ts_gen_abi::validate::validate(&ir).unwrap_err();
    assert!(
        errors[0]
            .to_string()
            .contains("`interface I` implements: a class does, and an interface extends"),
        "{errors:?}"
    );
}

#[test]
fn an_exported_class_implements_what_it_can_export() {
    ok("interface Named { name(): str; }\nexport class C implements Named { name(): str; }");
    // Its copy of the interface's member is an export, which element
    // access is not.
    bad(
        "interface Slots { @js(index) at(key: str): str; }\nexport class C implements Slots { @js(index) at(key: str): str; }",
        "`@js(index)` applies to an import",
    );
    bad(
        "interface Slots { @js(index) at(key: str): str; }\nexport class C implements Slots {}",
        "has no `at`: it declares each member of an interface it implements",
    );
}

#[test]
fn a_scalar_holds_the_literals_that_are_its_values() {
    use ts_gen_abi::ir::{Float, Literal, Scalar};
    let int = Literal::Int;
    let float = |n: f64| Literal::Float(Float::new(n).unwrap());
    let ranges = [
        (Scalar::I8, -128, 127),
        (Scalar::U8, 0, 255),
        (Scalar::I16, -32768, 32767),
        (Scalar::U16, 0, 65535),
        (Scalar::I32, i64::from(i32::MIN), i64::from(i32::MAX)),
        (Scalar::U32, 0, i64::from(u32::MAX)),
        (Scalar::I53, -9007199254740991, 9007199254740991),
        (Scalar::U53, 0, 9007199254740991),
    ];
    for (s, min, max) in ranges {
        for n in [min, max, 0, 1] {
            assert!(s.holds(&int(n)), "{} holds {n}", s.name());
        }
        for n in [min - 1, max + 1] {
            assert!(!s.holds(&int(n)), "{} holds {n}", s.name());
        }
    }
    for n in [i64::MIN, -1, 0, i64::MAX] {
        assert!(Scalar::I64.holds(&int(n)), "i64 holds {n}");
        assert_eq!(Scalar::U64.holds(&int(n)), n >= 0, "u64 holds {n}");
    }
    // An integer type holds no fraction, and no number written as one.
    for s in Scalar::ALL.into_iter().take(11) {
        for n in [0.5, 1e21, -2.5e-7, 1.152921504606847e18] {
            assert!(!s.holds(&float(n)), "{} holds {n}", s.name());
        }
    }
    for n in [0, -1, 4294967296, 9007199254740991, -9007199254740991] {
        assert!(Scalar::F64.holds(&int(n)), "f64 holds {n}");
    }
    // Past the safe range, only what a double is.
    assert!(Scalar::F64.holds(&int(1 << 60)));
    assert!(!Scalar::F64.holds(&int(9007199254740993)));
    assert!(!Scalar::F64.holds(&int(i64::MAX)));
    for n in [0.5, 0.1, 1e21, -2.5e-7, 1e300, f64::MAX, 5e-324] {
        assert!(Scalar::F64.holds(&float(n)), "f64 holds {n}");
    }
    for n in [0, 1, -1, 16777216, -16777216, 1 << 40] {
        assert!(Scalar::F32.holds(&int(n)), "f32 holds {n}");
    }
    for n in [16777217, -16777217, 4294967295, i64::MAX] {
        assert!(!Scalar::F32.holds(&int(n)), "f32 holds {n}");
    }
    for n in [
        0.5,
        -0.25,
        1.5,
        1.401298464324817e-45,
        3.4028234663852886e38,
    ] {
        assert!(Scalar::F32.holds(&float(n)), "f32 holds {n}");
    }
    for n in [0.1, 1e-46, 1e39, 1e300, 0.30000000000000004] {
        assert!(!Scalar::F32.holds(&float(n)), "f32 holds {n}");
    }
    for n in [0, 1, -1, 2048, 2050, 65504, -65504] {
        assert!(Scalar::F16.holds(&int(n)), "f16 holds {n}");
    }
    for n in [2049, 65505, 65520, 65536, -65536, 16777216] {
        assert!(!Scalar::F16.holds(&int(n)), "f16 holds {n}");
    }
    // Its least subnormal, its least normal and one of its eleven bits.
    for n in [
        0.5,
        -0.25,
        1023.5,
        5.960464477539063e-8,
        6.103515625e-5,
        6.109476089477539e-5,
    ] {
        assert!(Scalar::F16.holds(&float(n)), "f16 holds {n}");
    }
    for n in [
        0.1,
        2047.5 + 1.0,
        2.9802322387695312e-8,
        8.940696716308594e-8,
        1e5 + 0.5,
    ] {
        assert!(!Scalar::F16.holds(&float(n)), "f16 holds {n}");
    }
    let others = [Literal::Str("1".into()), Literal::Bool(true), Literal::Null];
    for s in Scalar::ALL {
        for l in &others {
            assert!(!s.holds(l), "{} holds {l:?}", s.name());
        }
        assert_eq!(s.holds(&int(1)), s != Scalar::Bool, "{}", s.name());
    }
    assert!(!Scalar::Bool.holds(&int(0)));
}

#[test]
fn a_constant_is_a_number_of_its_type() {
    ok("class Node { static const ELEMENT_NODE: u16 = 1; }");
    ok("interface Node { static const ELEMENT_NODE: u16 = 1; }");
    ok("namespace GPUBufferUsage { const MAP_READ: f64 = 1; const COPY: u32 = 4; }");
    ok("const VERSION: f64 = 3;\nconst HALF: f64 = 0.5;\nconst HUGE: f64 = 1e21;");
    ok("module \"m\" { const LEVEL: i8 = -3; export { LEVEL }; }");
    ok("enum NodeFilter { @js(1) Accept; static const FILTER_ACCEPT: f64 = 1; }");
    for ty in [
        "i8", "u8", "i16", "u16", "i32", "u32", "i53", "u53", "i64", "u64", "f16", "f32", "f64",
    ] {
        ok(&format!("const A: {ty} = 1;"));
    }
    ok("const A: f32 = 0.5;\nconst B: f16 = 0.5;\nconst C: i64 = -9223372036854775808;");
    ok("const A: u53 = 9007199254740991;\nconst B: f32 = 16777216;");

    let not = "which doesn't hold";
    bad("const A: u16 = -1;", "the constant `A` is a `u16`, which doesn't hold `-1`: a constant's value is exactly a value of its type");
    bad("const A: u8 = 256;", not);
    bad("const A: u16 = 0.5;", not);
    bad("const A: i32 = 1e21;", not);
    bad("const A: f32 = 0.1;", not);
    bad("const A: f32 = 16777217;", not);
    bad("const A: f16 = 0.1;", not);
    bad("const A: u53 = -1;", not);
    bad("const A: u64 = -1;", not);
    bad("const A: i53 = 9007199254740992;", not);
    bad("const A: f64 = 9007199254740993;", not);

    let number =
        "a constant is a number scalar, `i8` to `u64`, `i53`, `u53`, `f16`, `f32` or `f64`";
    bad(
        "const A: bool = 1;",
        "the constant `A` has the type `bool`: a constant is a number scalar",
    );
    for ty in [
        "str", "U16", "F64", "bigint", "u16?", "Any", "unit", "arr<u8>", "Flags", "Missing", "1",
    ] {
        bad(&format!("type Flags = u32;\nconst A: {ty} = 1;"), number);
    }
}

/// What the text can't spell of a constant.
#[test]
fn a_constant_is_a_value_and_no_call() {
    use ts_gen_abi::ir::{Decl, Literal, MemberKind, Param, Path, Type, TypeParam};
    let check = |change: &dyn Fn(&mut ts_gen_abi::ir::Member)| {
        let mut ir = text::parse("ir 1;\nconst A: u8 = 1;\n").unwrap();
        let Decl::Member(m) = &mut ir.items[0] else {
            panic!()
        };
        change(m);
        let es = validate::validate(&ir).unwrap_err();
        es.iter().map(|e| e.to_string()).collect::<Vec<_>>()
    };
    let has = |es: Vec<String>, needle: &str| {
        assert!(es.iter().any(|e| e.contains(needle)), "{es:?}");
    };
    let shape = "the constant `A` has no parameters, type parameters or `throws`";
    has(
        check(&|m| {
            m.params.push(Param {
                name: "a".into(),
                ty: Type::Str,
                once: false,
                unshared: false,
                rest: false,
                span: m.meta.span,
            })
        }),
        shape,
    );
    has(
        check(&|m| {
            m.tparams.push(TypeParam {
                name: "T".into(),
                bound: None,
                default: None,
            })
        }),
        shape,
    );
    has(check(&|m| m.throws = Some(Path::err())), shape);
    for value in [Literal::Str("a".into()), Literal::Bool(true), Literal::Null] {
        has(
            check(&|m| m.kind = MemberKind::Const("A".into(), value.clone())),
            "a constant is a number",
        );
    }
}

#[test]
fn a_constant_of_a_class_is_static() {
    let e = "a constant of a class or interface is `static`; `A` of `C` isn't";
    bad("class C { const A: u8 = 1; }", e);
    bad("interface C { const A: u8 = 1; }", e);
    bad(
        "static const A: u8 = 1;",
        "`static` applies to class members, not `const A`",
    );
    bad(
        "namespace n { static const A: u8 = 1; }",
        "`static` applies to class members",
    );
    bad(
        "module \"m\" { static const A: u8 = 1; export { A }; }",
        "`static` applies to class members",
    );
}

#[test]
fn a_constant_states_a_feature_and_a_deprecation() {
    ok("@feature(\"a\") @deprecated(\"Use `B`.\") const A: u8 = 1;");
    ok("@feature(\"dom\") class C { @feature(\"a\", \"b\") @deprecated static const A: u8 = 1; }");
    ok("interface I { @deprecated static const A: u8 = 1; }");
    ok("enum E { @js(1) One; @feature(\"a\") @deprecated(\"gone\") static const A: u8 = 1; }");
    ok("@feature(\"n\") namespace n { @feature(\"a\") const A: u8 = 1; }");
    ok("module \"m\" { @feature(\"a\") @deprecated const A: u8 = 1; export { A }; }");
    bad("@feature(\"\") const A: u8 = 1;", "names no feature");
    bad(
        "class C { @feature(\"a\", \"a\") static const A: u8 = 1; }",
        "`@feature(\"a\")` is stated twice",
    );
    bad(
        "enum E { @js(1) One; @deprecated(\"\") static const A: u8 = 1; }",
        "says nothing",
    );
}

#[test]
fn a_constant_takes_no_attribute_of_a_call_and_no_export() {
    let js = "the constant `A` takes no `@js(...)`: it is a value, and no call";
    bad("@js(name = \"B\") const A: u8 = 1;", js);
    bad("class C { @js(name = \"B\") static const A: u8 = 1; }", js);
    bad("@js(getter) const A: u8 = 1;", js);
    bad("@js(args = (1)) const A: u8 = 1;", js);
    bad("@js(1) const A: u8 = 1;", js);
    bad(
        "enum E { @js(1) One; @js(name = \"B\") static const A: u8 = 1; }",
        js,
    );
    bad(
        "@fallback const A: u8 = 1;",
        "`@fallback` goes on an enum arm",
    );
    bad(
        "class C { @fallback static const A: u8 = 1; }",
        "`@fallback` goes on an enum arm",
    );
    bad(
        "@once const A: u8 = 1;",
        "`@once` goes inline on a callback parameter",
    );
    bad(
        "class C { @once static const A: u8 = 1; }",
        "`@once` goes inline on a callback parameter",
    );
    let export = "`export` marks what the language provides, and the constant `A` is a value";
    bad("export const A: u8 = 1;", export);
    bad("namespace n { export const A: u8 = 1; }", export);
    bad("class C { export static const A: u8 = 1; }", export);
}

/// What is exported holds no constant: every member of it is an export
/// (§17), and a constant is nothing the language provides.
#[test]
fn a_constant_is_in_nothing_exported() {
    let within = |what: &str| {
        format!("`export` marks what the language provides, and the constant `A` in the exported {what} is a value")
    };
    let (n, c) = (within("namespace `n`"), within("class `C`"));
    bad("export namespace n { const A: u8 = 1; f(); }", &n);
    bad(
        "export namespace default { const A: f64 = 3; }",
        &within("namespace `default`"),
    );
    bad(
        "export class C { static const A: u8 = 1; static f(): f64; }",
        &c,
    );
    bad(
        "namespace n { export class C { static const A: u8 = 1; } }",
        &c,
    );
    // A namespace, a class and an enum of an exported namespace are exported with it.
    let deep = within("namespace `n.m`");
    bad(
        "export namespace n { namespace m { const A: u8 = 1; } }",
        &deep,
    );
    bad(
        "namespace n { export namespace m { const A: u8 = 1; } }",
        &deep,
    );
    bad(
        "export namespace n { namespace m { namespace o { const A: u8 = 1; } } }",
        &within("namespace `n.m.o`"),
    );
    bad(
        "export namespace n { class C { static const A: u8 = 1; } }",
        &n,
    );
    bad(
        "export namespace n { interface C { static const A: u8 = 1; } }",
        &n,
    );
    bad(
        "export namespace n { namespace m { class C { static const A: u8 = 1; } } }",
        &deep,
    );
    bad(
        "export namespace n { export class C { static const A: u8 = 1; } }",
        &c,
    );
    bad(
        "export namespace n { enum E { @js(1) One; static const A: u8 = 1; } }",
        &n,
    );
    // One error each, and `export` on the constant itself is the other rule's.
    let es = check("export namespace n { const A: u8 = 1; export const B: u8 = 1; }").unwrap_err();
    assert_eq!(
        es,
        [
            format!("2:22: {n}"),
            "2:39: `export` marks what the language provides, and the constant `B` is a value"
                .into(),
        ]
    );
    let es =
        check("export namespace n { export class C { static const A: u8 = 1; } }").unwrap_err();
    assert_eq!(es, [format!("2:39: {c}")]);

    ok("namespace n { const A: u8 = 1; f(); }");
    ok("namespace default { const A: f64 = 3; }");
    ok("class C { static const A: u8 = 1; static f(): f64; }");
    ok("namespace n { namespace m { const A: u8 = 1; } }");
    ok("namespace n { class C { static const A: u8 = 1; } }");
    ok("namespace n { enum E { @js(1) One; static const A: u8 = 1; } }");
    // What an exported namespace or class is beside holds its own.
    ok("export namespace n { f(); }\nnamespace m { const A: u8 = 1; }\nconst A: u8 = 1;");
    ok("export class C { static f(): f64; }\nclass D { static const A: u8 = 1; }");
    ok("namespace n { export class C { static f(): f64; } const A: u8 = 1; }");
    ok("namespace n { export f(); const A: u8 = 1; }");
}

#[test]
fn a_constant_is_the_one_property_of_its_name() {
    let one = "a constant is the one property of its name";
    ok("class C { static const A: u8 = 1; static const B: u8 = 1; }");
    // An instance's property is another than the class's.
    ok("class C { static const A: u8 = 1; get A(): u8; set A(value: u8); }");
    ok("class C { static const A: u8 = 1; static get B(): u8; }");
    ok("const A: u8 = 1;\nnamespace n { const A: u8 = 2; }\nnamespace m { get A(): u8; }");
    bad(
        "class C { static const A: u8 = 1; static const A: u8 = 2; }",
        "the constant `A` is declared twice",
    );
    bad(
        "class C { static const A: u8 = 1; static get A(): u8; }",
        "the property `A` is a constant, and has `get A` too: a constant is the one property of its name",
    );
    bad(
        "class C { static set A(value: u8); static const A: u8 = 1; }",
        "the property `A` is a constant, and has `set A` too",
    );
    bad(
        "class C { static const A: u8 = 1; @js(name = \"A\") static get a(): u8; }",
        "the property `A` is a constant, and has `get a` too",
    );
    bad("const A: u8 = 1;\nconst A: f64 = 1;", "declared twice");
    bad("const A: u8 = 1;\nget A(): u8;", one);
    bad("set A(value: u8);\nconst A: u8 = 1;", one);
    bad("namespace n { const A: u8 = 1; get A(): u8; }", one);
    bad(
        "module \"m\" { const A: u8 = 1; get A(): u8; export { A }; }",
        one,
    );
    bad(
        "enum E { @js(1) One; static const A: u8 = 1; static get A(): u8; }",
        one,
    );
    bad(
        "enum E { @js(1) One; static const A: u8 = 1; static const A: u8 = 1; }",
        "declared twice",
    );
}

/// A constant is a static, which is the interface's alone (§4).
#[test]
fn a_constant_is_no_member_a_class_implements() {
    ok("interface I { static const A: u8 = 1; m(); }\nclass C implements I { m(); }");
    ok("interface I { get A(): u8; }\nclass C implements I { static const A: u8 = 1; get A(): u8; }");
    bad(
        "interface I { get A(): u8; }\nclass C implements I { static const A: u8 = 1; }",
        "`class C` implements `I` and has no `A`",
    );
    bad(
        "interface I { get A(): u8; }\nexport class C implements I { static const A: u8 = 1; get A(): u8; }",
        "the constant `A` in the exported class `C` is a value",
    );
}

#[test]
fn a_constant_is_a_value_of_its_container() {
    for ty in [
        "class A {}",
        "interface A {}",
        "enum A { @js(\"a\") X; }",
        "type A = str;",
    ] {
        bad(
            &format!("{ty}\nconst A: u8 = 1;"),
            "`A` is both a type and a value here; a constant takes no `@js(name = ...)`, so it's a getter under another name",
        );
    }
    ok("class A { static const A: u8 = 1; }");
    ok("class A {}\nnamespace A { const B: u8 = 1; }\nnamespace n { const A: u8 = 1; }");
    // A constant has no key, so nothing collides with one.
    ok("class C { static const A: u8 = 1; static A(): u8; }");
    // A local of a module has no JS value to be a constant of.
    bad(
        "module \"m\" { const A: u8 = 1; }",
        "`const A` in module \"m\" has no JS value, since it isn't exported",
    );
    bad(
        "module \"m\" { interface H { static const A: u8 = 1; } }",
        "`H.const A` in module \"m\" has no JS value, since `H` isn't exported",
    );
    // A template's path reads members, and a constant is none.
    bad(
        "class C { static const A: u8 = 1; }\n@js(args = (C.A)) f();",
        "`C` has no static member `A`",
    );
}

#[test]
fn a_type_interface_is_its_properties() {
    ok("interface E {}
        type interface M { get open(): E; }
        type interface N extends M { get close(): E; }
        type interface Open { @js(index) at(key: str): E?; }
        type interface G<T> { get item(): T; }
        on<K in keyof N>(type: K, listener: fn(N[K] = E));
        any<K in keyof Open>(type: K);
        item<K in keyof G<E>>(type: K, value: G<E>[K] = E);");
    let has = "it has its properties' getters alone";
    bad(
        "interface E {} type interface M { @js(object) new(); }",
        has,
    );
    bad(
        "interface E {} type interface M { set open(value: E); }",
        has,
    );
    bad("type interface M { run(); }", has);
    bad("type interface M { static get open(): Str; }", has);
    bad("type interface M { static const A: f64 = 1; }", has);
    bad(
        "type interface M { @js(index) setAt(key: str, value: Str); }",
        has,
    );
    bad(
        "@js(instance = [open]) type interface M { get open(): Str; }",
        "has an `instance`: no value is tested for it",
    );
}

#[test]
fn a_type_interface_is_named_where_no_value_crosses() {
    let crosses = "`M` is a `type interface`, which no value is, and";
    let m = "type interface M { get open(): Str; }";
    bad(
        &format!("{m} take(m: M);"),
        "and `take` names it where a value crosses",
    );
    bad(&format!("{m} get live(): M;"), crosses);
    bad(&format!("{m} take(f: fn(M));"), crosses);
    bad(&format!("{m} take(ms: arr<M>);"), crosses);
    bad(
        &format!("{m} class C {{ get m(): M?; }}"),
        "and `C` names it",
    );
    bad(
        &format!("{m} interface D extends M {{}}"),
        "and `D` names it",
    );
    bad(
        &format!("{m} class C implements M {{ get open(): Str; }}"),
        crosses,
    );
    bad(
        &format!("{m} enum U {{ A(M); B(Str); }}"),
        "and `U` names it",
    );
    // An alias is what it stands for, where it is named.
    ok(&format!("{m} type A = M; on<K in keyof A>(k: K);"));
    bad(&format!("{m} type A = M; take(a: A);"), "and `A` names it");
    // A type argument is named as its parameter is.
    let target = "interface Rec { @js(index) at(key: str): Any?; }
        class Target<T: Rec> { on<K in keyof T>(k: K, f: fn(T[K] = Any)); }";
    ok(&format!("{m} {target} class Socket extends Target<M> {{}}"));
    let holder = "class Holder<T> { get held(): T; }";
    bad(&format!("{m} {holder} take(h: Holder<M>);"), crosses);
    // One that nothing names says nothing of its argument.
    ok(&format!("{m} class Tag<T> {{}} take(t: Tag<M>);"));
    // An index reads the map's properties, so their types are values.
    let inner =
        "type interface Inner { get a(): Str; } type interface Outer { get inner(): Inner; }";
    ok(&format!(
        "{inner} keys<K in keyof Outer>(k: K); more<K in keyof Inner>(k: K);"
    ));
    bad(
        &format!("{inner} read<K in keyof Outer>(k: K, v: Outer[K] = Any);"),
        "`Inner` is a `type interface`, which no value is, and `Outer` names it",
    );
}

/// The source's `keyof P` is `Any` in the IR, which so names the
/// parameter of `Options` nowhere.
#[test]
fn a_parameter_passed_to_one_nothing_names_says_nothing_of_its_argument() {
    ok("interface Rec { @js(index) at(key: str): Any?; }
        interface Options<T> { get keys(): arr<Any>; }
        class Store<T: Rec> {
          get<K in keyof T>(key: K): T[K] = Any;
          opts(o: Options<T>);
        }
        type interface Settings { get depth(): f64; }
        get s(): Store<Settings>;");
}

/// The source names it in a `this` parameter alone, which the IR doesn't
/// state.
#[test]
fn a_parameter_no_member_names_says_nothing_of_its_argument() {
    ok("type interface SockMap { get open(): str; }
        k<K in keyof SockMap>(k: K);
        class Sock<X> { m(); }
        get s(): Sock<SockMap>;");
}

#[test]
fn a_parameter_nothing_references_says_nothing_of_its_argument() {
    ok("type interface M { get a(): str; }
        k<K in keyof M>(k: K);
        class C<T> { static make<U>(): C<U>; }
        get c(): C<M>;");
}

#[test]
fn a_parameter_a_member_takes_or_returns_is_a_value() {
    let m = "type interface M { get a(): str; }";
    bad(
        &format!("{m} class Box<T> {{ get(): T; }} get b(): Box<M>;"),
        "`M` is a `type interface`, which no value is, and `b` names it where a value crosses",
    );
    bad(
        &format!("{m} class Box<T> {{ put(value: T); }} class Of extends Box<M> {{}}"),
        "and `Of` names it where a value crosses",
    );
}

#[test]
fn a_libs_type_interface_is_held_to_by_the_ir_that_names_it() {
    let lib = text::parse("ir 1;\nlib maps;\ntype interface M { get open(): Str; }\n").unwrap();
    let check = |src: &str| {
        let ir = text::parse(&format!("ir 1;\nwith maps;\n{src}")).unwrap();
        let libs = std::slice::from_ref(&lib);
        let opts = Options {
            libs,
            ..Default::default()
        };
        let errors = validate::validate_with(&ir, opts).err().unwrap_or_default();
        errors.iter().map(|e| e.message.clone()).collect::<Vec<_>>()
    };
    assert_eq!(check("on<K in keyof M>(k: K, f: fn(M[K] = Str));"), [""; 0]);
    assert_eq!(
        check("take(m: M);"),
        ["the lib `maps` declares `M` a `type interface`, which no value is, and `take` names it where a value crosses: the lib keeps it whole as one of its roots (`ts-gen --root M`)"]
    );
}

#[test]
fn a_struct_has_fields_each_declared_once() {
    ok("struct Point { x: f64; y: f64; label: str?; }");
    ok("struct One { x: f64; }");
    bad("struct Empty {}", "`Empty` has no fields");
    bad("struct P { x: f64; x: u8; }", "`P.x` is declared twice");
    bad(
        "struct P { \"a-b\": f64; \"a-b\": u8; }",
        "`P.a-b` is declared twice",
    );
    // A field's name is a property's, and any string.
    ok("struct P { struct: u8; class: u8; str: u8; Str: u8; \"\": u8; \"a b\": u8; }");
}

#[test]
fn a_struct_is_a_type_wherever_a_tuple_is() {
    ok("struct Point { x: f64; y: f64; label: str?; }
class Promise<T> {}
class Canvas {
  new(at: Point);
  draw(p: Point): Point;
  maybe(p: Point?): Point?;
  three(p: Point?!): Point?!;
  all(ps: arr<Point>): arr<Point>?;
  boxed(ps: Arr<Point>, t: Tuple<Point, u8>): (Point, u8);
  later(): future<Point>;
  each(f: fn(Point) -> Point);
  get origin(): Point;
  set origin(value: Point);
  wait(): Promise<Point>;
  rest(...ps: arr<Point>);
  @js(index) at(key: str): Point?;
}
type Pts = arr<Point>;
type Opt = Point?;
enum Shape { Dot(Point); @js(\"none\") None; }
f<T = Point>(t: T): T;
g<T in (Point, str)>(t: T): T;
interface M { get a(): Point; get b(): Point?; }
h(x: M[\"a\"]): M[\"b\"];
export place(p: Point): Point;
export class K { new(p: Point); get p(): Point; m(ps: arr<Point>): Point?; }");
    // A typed array's element is a scalar, and a struct an `arr`'s.
    bad(
        "struct Point { x: f64; }\nf(p: Point[]);",
        "`Point[]`: the element must be a typed-array type; use `arr<Point>`",
    );
    bad(
        "struct Point { x: f64; }\nf(p: Vec<Point>);",
        "`Vec<Point>`: the element must be a typed-array type; use `Arr<Point>`",
    );
    bad(
        "struct Point { x: f64; }\nf(p: Point | str);",
        "a union is a declared enum",
    );
    bad(
        "struct Point { x: f64; }\nf(p: Point<u8>);",
        "`Point` takes 0 type arguments, not 1",
    );
    // It is nominal: a property holds its own struct, through an alias too.
    ok("struct Point { x: f64; }
type P = Point;
interface Opts { @js(object = { at = at, to = to }) new(at: P, to: Point?); get at(): Point; get to(): Point?; }");
    bad(
        "struct Point { x: f64; }
struct Other { x: f64; }
interface Opts { @js(object = { at = at }) new(at: Other); get at(): Point; }",
        "the property `at` is `Point`, which doesn't hold `at: Other`",
    );
    bad(
        "struct Point { x: f64; }
interface Opts { @js(object = { at = at }) new(at: (f64,)); get at(): Point; }",
        "the property `at` is `Point`, which doesn't hold `at: (f64,)`",
    );
    // The key spells the path, so a tuple of the same wire is another member.
    ok("struct Point { x: f64; }\nf(p: Point);\nf(p: (f64,));");
    bad(
        "struct Point { x: f64; }\ntype P = Point;\nf(p: Point);\nf(p: P);",
        "f(Point)",
    );
}

#[test]
fn a_field_is_typed_as_a_tuples_element() {
    let decls = "interface I {}\nclass Box<T> {}\nenum E { @js(\"a\") A; }\ntype A = arr<str>;\n";
    let both = |ty: &str| {
        let field = check(&format!("{decls}struct S {{ a: {ty}; }}"));
        let elem = check(&format!("{decls}f(a: ({ty}, u8));"));
        (field, elem)
    };
    for ty in [
        "f64",
        "bool",
        "bigint",
        "str",
        "str?",
        "str!",
        "str?!",
        "unit",
        "Any",
        "err",
        "u8[]",
        "arr<str>",
        "Arr<str>",
        "(u8, str)",
        "(u8, str)?",
        "Tuple<u8, str>",
        "future<u8>",
        "fn(u8) -> u8",
        "I",
        "I?",
        "Box<I>",
        "E",
        "A",
    ] {
        let (field, elem) = both(ty);
        assert_eq!(field, Ok(()), "a field of {ty}");
        assert_eq!(elem, Ok(()), "an element of {ty}");
    }
    // And refused with the element's error.
    let said = |got: Result<(), Vec<String>>| -> Vec<String> {
        let es = got.expect_err("expected an error");
        es.iter()
            .map(|e| e.split_once(": ").unwrap().1.to_string())
            .collect()
    };
    for ty in [
        "never",
        "Box<never>",
        "*u8[]",
        "*mut u8[]",
        "\"a\"",
        "1",
        "unit?",
        "arr<unit>",
        "str | u8",
        "Missing",
        "I<u8>",
    ] {
        let (field, elem) = both(ty);
        assert_eq!(said(field), said(elem), "{ty}");
    }
    bad("struct S { a: \"a\"; }", "`\"a\"` is a literal type");
    bad("struct S { a: never; }", "`never` is only a result");
    bad(
        "struct S { a: *u8[]; }",
        "`*u8[]` is only an import parameter type",
    );
}

#[test]
fn a_struct_and_its_fields_take_docs_a_feature_and_a_deprecation() {
    ok("/// A point.
@feature(\"geo\") @deprecated(\"Use `Q`.\")
struct Point {
  /// Across.
  @feature(\"x\") @deprecated x: f64;
}");
    bad(
        "@feature(\"\") struct Point { x: f64; }",
        "`@feature(\"\")` names no feature",
    );
    bad(
        "struct Point { @feature(\"\") x: f64; }",
        "`@feature(\"\")` names no feature",
    );
    // It has no JS value, so there is nothing for an entry to name or test.
    for entry in ["name = \"P\"", "instance = [x]", "\"P\""] {
        bad(
            &format!("@js({entry}) struct Point {{ x: f64; }}"),
            "a struct takes no `@js(...)`: it is any object of its fields, and has no JS value",
        );
    }
    bad(
        "struct Point { @js(name = \"ex\") x: f64; }",
        "the field `Point.x` takes no `@js(...)`: its name is its JS property",
    );
    bad(
        "@fallback struct Point { x: f64; }",
        "`@fallback` goes on an enum arm",
    );
    bad(
        "struct Point { @fallback x: f64; }",
        "`@fallback` goes on an enum arm",
    );
    bad(
        "@once struct Point { x: f64; }",
        "`@once` goes inline on a callback parameter",
    );
    bad(
        "struct Point { @once x: f64; }",
        "`@once` goes inline on a callback parameter",
    );
}

#[test]
fn a_struct_is_the_one_type_of_its_name() {
    for other in [
        "class Point {}",
        "interface Point {}",
        "enum Point { @js(\"a\") A; }",
        "type Point = str;",
        "struct Point { y: f64; }",
    ] {
        bad(
            &format!("struct Point {{ x: f64; }}\n{other}"),
            "`Point` is declared twice",
        );
        bad(
            &format!("{other}\nstruct Point {{ x: f64; }}"),
            "`Point` is declared twice",
        );
    }
    for value in ["Point(): u8;", "get Point(): u8;"] {
        bad(
            &format!("struct Point {{ x: f64; }}\n{value}"),
            "`Point` is both a type and a value here; the value takes another name, with `@js(name = \"Point\")`",
        );
    }
    ok("struct Point { x: f64; }\n@js(name = \"Point\") point(): u8;");
    bad(
        "struct Point { x: f64; }\nconst Point: u8 = 1;",
        "`Point` is both a type and a value here",
    );
    // As an alias or an enum, it shares its name with a namespace, and
    // another scope's struct is another type.
    ok("struct Point { x: f64; }\nnamespace Point { f(p: Point); }");
    ok("struct Point { x: f64; }\nnamespace geo { struct Point { y: f64; } f(p: Point); }\nf(p: geo.Point): Point;");
    // A built-in's name is escaped by `@js(name = ...)`, which a struct
    // doesn't take.
    for name in ["Str", "str", "arr", "future", "unit"] {
        bad(
            &format!("struct {name} {{ x: f64; }}"),
            &format!("`{name}` is a built-in type name; a struct has no JS name to escape it with, so it's declared under another"),
        );
    }
    ok("struct Promise { x: f64; }");
}

#[test]
fn a_struct_is_a_type_alone() {
    let point = "struct Point { x: f64; }\n";
    let cases = [
        ("class C extends Point {}", "`C` extends the struct `Point`"),
        (
            "type P = Point;\nclass C extends P {}",
            "`C` extends the struct `P`",
        ),
        (
            "interface I extends Point {}",
            "`I` extends the struct `Point`",
        ),
        (
            "class C implements Point {}",
            "`class C` implements `Point`, which is no interface",
        ),
        (
            "enum E extends Point { @js(\"a\") A; }",
            "`E` extends `Point`, which isn't an enum",
        ),
        ("f() throws Point;", "`throws Point`: `Point` isn't an enum"),
        ("f(): future<u8, Point>;", "`Point` isn't an enum"),
        (
            "f(g: fn() -> u8 throws Point);",
            "`throws Point`: `Point` isn't an enum",
        ),
        (
            "f<T: Point>(t: T);",
            "`T` bounds `Point` by a struct; use `in (..)`",
        ),
        (
            "f<K in keyof Point>(k: K);",
            "`K in keyof Point`: `Point` isn't a class or an interface, or a type parameter bounded by one",
        ),
        ("f(p: Point<u8>);", "`Point` takes 0 type arguments, not 1"),
        // It has no static side for a path to read.
        (
            "@js(args = (Point.x)) f();",
            "`Point.x` names nothing in scope",
        ),
        (
            "@js(args = (Point)) f();",
            "`Point` isn't a parameter of `f` or a `let`",
        ),
        (
            "@js(instance = [at: Point]) interface I { get at(): u8; }",
            "asks `at` to be a `Point`, which is no class",
        ),
    ];
    for (src, needle) in cases {
        bad(&format!("{point}{src}"), needle);
    }
    // A module exports it as a type, by any name, and holds it unexported.
    ok("module \"m\" {
  struct Point { x: f64; }
  struct Local { p: Point; }
  f(p: Point, l: Local): Point;
  export { Point, Point as default, Point as Pt, f };
}");
}

#[test]
fn a_struct_does_not_reach_itself() {
    let reaches = |name: &str, field: &str| {
        format!("`{name}` reaches itself through its field `{field}`, so it has no layout")
    };
    // Every type that is laid out with its element, value or position.
    for ty in [
        "Node",
        "Node?",
        "Node?!",
        "arr<Node>",
        "arr<Node>?",
        "Arr<Node>",
        "(u8, Node)",
        "Tuple<Node, u8>",
        "future<Node>",
        "fn(Node)",
        "fn() -> Node",
        "fn(arr<(u8, Node?)>)",
        "L",
        "Id<Node>",
        "Opt<Id<Node>>",
        "E",
        "Kid",
        "future<u8, E>",
        "fn() throws E",
        "M[\"node\"]",
        "Other",
    ] {
        bad(
            &format!(
                "struct Node {{ v: u8; next: {ty}; }}
type L = arr<Node>;
type Id<T> = T;
type Opt<T> = T?;
enum E {{ Leaf(u8); Inner(Node); }}
enum Kid extends E {{ Text(str); }}
interface M {{ get node(): Node; }}
struct Other {{ back: (Node,); }}"
            ),
            &reaches("Node", "next"),
        );
    }
    // A type argument of a class or an interface is erased, and an alias
    // that drops its argument lays none out.
    for ty in [
        "Box<Node>",
        "Box<Node>?",
        "Box<arr<Node>>",
        "arr<Box<Node>>",
        "fn(Box<Node>)",
        "Drop<Node>",
        "Held",
        "M[\"node\"]",
        "Other",
    ] {
        ok(&format!(
            "struct Node {{ v: u8; next: {ty}; }}
class Box<T> {{}}
type Drop<T> = str;
enum Held {{ Leaf(u8); Inner(Box<Node>); }}
interface M {{ get node(): Box<Node>; }}
struct Other {{ back: (Box<Node>,); own: Box<Other>?; }}"
        ));
    }
    // Each struct on the cycle is named at its own field, and one that only
    // holds the cycle isn't.
    let es =
        check("struct A { b: B; }\nstruct B { n: u8; a: A?; }\nstruct C { a: A; }").unwrap_err();
    assert_eq!(
        es,
        [
            format!("2:12: {}: a struct is a copy of its fields, and only a type argument of a class or an interface names it inside itself (`Box<A>`)", reaches("A", "b")),
            format!("3:19: {}: a struct is a copy of its fields, and only a type argument of a class or an interface names it inside itself (`Box<B>`)", reaches("B", "a")),
        ]
    );
    // An alias that recurses through a struct is the struct's cycle.
    bad("type T = arr<S>;\nstruct S { t: T; }", &reaches("S", "t"));
    ok("class Box<T> {}\ntype T = Box<S>;\nstruct S { t: T; }\nf(s: S): T;");
    // An alias's own recursion is laid out where the alias is, and so
    // comes back to no struct.
    ok("type Cb = fn(Cb?, P);\nstruct P { x: f64; }\nstruct S { cb: Cb; }\nf(s: S): P;");
    bad(
        "type F = fn(F?, S);\nstruct S { f: F; }",
        &reaches("S", "f"),
    );
    // So two structs that hold each other through one alias of a function
    // type have a layout, which the function type written out hasn't.
    ok("type A<T> = fn(T);\nstruct P { s: A<S>; }\nstruct S { g: A<P>; }\nf(p: P): S;");
    bad(
        "struct P { s: fn(S); }\nstruct S { g: fn(P); }",
        &reaches("P", "s"),
    );
}

#[test]
fn a_template_reads_a_struct_parameter_as_a_tuple() {
    // A path through a by-value parameter is unchecked, a tuple's and a
    // struct's alike.
    for p in ["Point", "(f64, u8)"] {
        let point = "struct Point { x: f64; }\n";
        ok(&format!("{point}@js(args = (p.x, p)) f(p: {p});"));
        ok(&format!("{point}@js(args = (p.nope.deeper, p)) f(p: {p});"));
        ok(&format!("{point}@js(args = ({{ at = p }})) f(p: {p});"));
        ok(&format!("{point}@js(args = (p? {{ x = 1 }})) f(p: {p}?);"));
        ok(&format!(
            "{point}interface Opts {{ @js(object = {{ x = p.x }}) new(p: {p}); get x(): f64; }}"
        ));
        bad(
            &format!("{point}@js(args = (...p)) f(p: {p});"),
            "`...p` spreads a rest parameter, which `p` isn't declared as (`...p: T`)",
        );
    }
}

/// A struct is named where a value crosses and a `type interface` where
/// none does (§4), so a field names no `type interface`, and a map's
/// property is a struct as it is any value.
#[test]
fn a_structs_field_names_no_type_interface() {
    let m = "type interface M { get open(): Str; }";
    let crosses =
        "`M` is a `type interface`, which no value is, and `S` names it where a value crosses";
    for field in ["M", "M?", "arr<M>", "(M, u8)", "fn(M)", "future<M>"] {
        bad(&format!("{m} struct S {{ m: {field}; }}"), crosses);
    }
    bad(
        &format!("{m} type A = M; struct S {{ m: A; }}"),
        "and `A` names it where a value crosses",
    );
    // A type argument is named as its parameter is, and an index reads
    // the map's property.
    bad(
        &format!("{m} class Box<T> {{ get held(): T; }} struct S {{ m: Box<M>; }}"),
        crosses,
    );
    ok(&format!("{m} class Tag<T> {{}} struct S {{ m: Tag<M>; }}"));
    ok(&format!("{m} struct S {{ m: M[\"open\"]; }}"));
    // A lib's `type interface` is one to the struct that names it.
    let lib = text::parse("ir 1;\nlib maps;\ntype interface M { get open(): Str; }\n").unwrap();
    let ir = text::parse("ir 1;\nwith maps;\nstruct S { m: M; }\n").unwrap();
    let opts = Options {
        libs: std::slice::from_ref(&lib),
        ..Default::default()
    };
    let errors = validate::validate_with(&ir, opts).unwrap_err();
    assert!(
        errors[0].message.starts_with(
            "the lib `maps` declares `M` a `type interface`, which no value is, and `S` names it"
        ),
        "{errors:?}"
    );

    let point = "struct Point { x: f64; }
        enum Place { Point(Point); Str(str); }
        type interface Places { get from(): Point; get to(): Point?; }";
    ok(&format!("{point} on<K in keyof Places>(k: K);"));
    ok(&format!(
        "{point} on<K in keyof Places>(k: K, f: fn(Places[K] = Point?));
         any<K in keyof Places>(k: K): Places[K] = Any;
         arm<K in keyof Places>(k: K): Places[K] = Place?;
         from(): Places[\"from\"];"
    ));
    bad(
        &format!("{point} on<K in keyof Places>(k: K): Places[K] = Point;"),
        "a property is `Point?`, which `Point` isn't, nor has as an arm",
    );
    bad(
        &format!("{point} on<K in keyof Places>(k: K): Places[K] = f64?;"),
        "a property is `Point`, which `f64?` isn't, nor has as an arm",
    );
}

/// A struct has fields and no properties (§4): it is the map of no
/// `keyof` and of no index, itself or through an alias.
#[test]
fn a_struct_is_no_map() {
    let p = "struct Point { x: f64; y: f64; }
        type P = Point;
        interface M { get x(): f64; get at(): Point; }
        interface Rec { @js(index) at(key: str): Any?; }";
    let keyof = |m: &str| {
        format!("`K in keyof {m}`: `{m}` isn't a class or an interface, or a type parameter bounded by one")
    };
    bad(&format!("{p} f<K in keyof Point>(k: K);"), &keyof("Point"));
    bad(&format!("{p} f<K in keyof P>(k: K);"), &keyof("P"));
    let index = |t: &str, m: &str| {
        format!("`{t}`: `{m}` is a struct, which is no map: an index reads a property of a class or an interface")
    };
    bad(
        &format!("{p} f(): Point[\"x\"];"),
        &index("Point[\"x\"]", "Point"),
    );
    bad(&format!("{p} f(): P[\"x\"];"), &index("P[\"x\"]", "P"));
    bad(
        &format!("{p} f(): Point[\"none\"];"),
        &index("Point[\"none\"]", "Point"),
    );
    bad(
        &format!("{p} f<K in keyof M>(k: K): Point[K] = Any;"),
        &index("Point[K] = Any", "Point"),
    );
    bad(
        &format!("{p} f<K in keyof M>(k: K, at: fn(arr<Point[K][\"x\"] = f64>));"),
        &index("Point[K][\"x\"] = f64", "Point"),
    );
    bad(
        &format!("{p} struct Line {{ from: Point[\"x\"]; }}"),
        &index("Point[\"x\"]", "Point"),
    );
    // A property a lookup reads is a value, a struct among them, and an
    // argument is no more held to its parameter's bound than any is.
    ok(&format!(
        "{p} f<K in keyof M>(k: K): M[K] = Any; g(): M[\"at\"];
         class Store<T: Rec> {{ get<K in keyof T>(k: K): T[K] = Any; }}
         get points(): Store<Point>;"
    ));
}

/// A struct has no JS value (§4): no `instance` tests for one, and no
/// error arm constructs one.
#[test]
fn a_struct_is_no_class_of_a_test_or_of_a_new() {
    let p = "struct Point { x: f64; }\ntype P = Point;\nclass C {}\n";
    let names = |what: &str, s: &str| {
        format!("the `instance` of {what} names the struct `{s}`, which has no JS value to test")
    };
    bad(
        &format!("{p}enum E {{ @js(instance = Point) A(C); B(str); }}"),
        &names("arm `A`", "Point"),
    );
    bad(
        &format!("{p}enum E {{ @js(instance = Point) A(Point); B(str); }}"),
        &names("arm `A`", "Point"),
    );
    bad(
        &format!("{p}enum E {{ @js(instance = [x] | Point[x = 1]) A(C); B(str); }}"),
        &names("arm `A`", "Point"),
    );
    bad(
        &format!("{p}enum E {{ @js(instance = P) A(C); B(str); }}"),
        &names("arm `A`", "P"),
    );
    bad(
        &format!("{p}@js(instance = Point[kind = \"dot\"]) interface Dot {{ get kind(): str; }}"),
        &names("`Dot`", "Point"),
    );
    bad(
        &format!("{p}@js(instance = Point) class Dot {{}}"),
        &names("`Dot`", "Point"),
    );
    bad(
        &format!("{p}enum E extends err {{ @js(instance = Point) A(Str); }}"),
        &names("arm `A`", "Point"),
    );
    bad(
        &format!("{p}enum E extends err {{ @js(instance = TypeError, new = Point) A(Str); }}"),
        "the `new` of arm `A` names the struct `Point`, which has no constructor",
    );
    bad(
        &format!("{p}enum E extends err {{ @js(instance = TypeError, new = P) A(Str); }}"),
        "the `new` of arm `A` names the struct `P`, which has no constructor",
    );
    // An arm that holds a struct is told by its properties, as any object.
    ok(&format!(
        "{p}enum E {{ @js(instance = [x]) A(Point); @js(instance = [x: f64, y]) B(Point); C(str); }}"
    ));
    // A constructor's `new` is a path of JS names, and no IR path (§6).
    ok(&format!("{p}interface I {{ @js(new = Point) new(); }}"));
}

#[test]
fn js_call_validation() {
    ok("interface F { @js(call) call(x: f64): str throws; }");
    ok("interface F { @js(call) call(): f64; @js(call) call(x: str): f64; }");
    ok("class F { @js(call) call(...xs: arr<str>): f64; }");
    bad(
        "@js(call) f();",
        "`@js(call)` applies to an instance method of a class or interface",
    );
    bad(
        "class F { @js(call) static call(); }",
        "`@js(call)` applies to an instance method of a class or interface",
    );
    bad(
        "class F { @js(call) get x(): str; }",
        "`@js(call)` applies to an instance method of a class or interface",
    );
    bad(
        "export class F { @js(call) call(); }",
        "`@js(call)` applies to an import",
    );
    bad(
        "interface F { @js(call, name = \"go\") call(); }",
        "`@js(call)` calls its receiver directly, so it excludes `name`",
    );
    bad(
        "interface F { @js(call, index) call(i: u32): str; }",
        "`@js(call)` calls its receiver directly, so it excludes `index`",
    );
}
