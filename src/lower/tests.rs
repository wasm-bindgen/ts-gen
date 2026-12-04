use super::{lower_with, Lowered, Options};

fn ir(src: &str) -> String {
    ir_with(src, &Options::default())
}

fn strict_ir(src: &str) -> String {
    let opts = Options {
        strict_nullable: true,
        ..Default::default()
    };
    ir_with(src, &opts)
}

fn ir_with(src: &str, opts: &Options) -> String {
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    printed(&lower_with(&module, &gctx, opts))
}

/// The IR of `src` with the exports of a `--provides` file, `provides`.
fn ir_providing(src: &str, provides: &str) -> String {
    let (module, mut gctx) = crate::parse_source(src, None).unwrap();
    let path = std::env::temp_dir().join(format!("ts-gen-lower-{}.d.ts", std::process::id()));
    std::fs::write(&path, provides).unwrap();
    let provides = crate::provides::resolve(path.to_str().unwrap(), &module, &mut gctx).unwrap();
    let opts = Options {
        provides,
        ..Options::default()
    };
    printed(&lower_with(&module, &gctx, &opts))
}

fn printed(lowered: &Lowered) -> String {
    let text = ts_gen_abi::text::print(&lowered.ir);
    let back = ts_gen_abi::text::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(back, lowered.ir);
    if let Err(errors) = ts_gen_abi::validate::validate(&lowered.ir) {
        let errors: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
        panic!("{}\n{text}", errors.join("\n"));
    }
    for d in &lowered.diagnostics {
        println!("// {d}");
    }
    text
}

#[test]
fn smoke() {
    println!(
        "{}",
        ir(r#"
declare function foo(a: string): void;
declare namespace foo { function baz(): number; }
declare class Response extends Body { constructor(body?: string | null); readonly status: number; static json(x: any): Response; }
declare class Body { text(): Promise<string>; }
interface RequestInit { method?: string; signal?: AbortSignal | null; }
declare var REQ: RequestInit;
declare module "node:buffer" { export class Buffer { concat(b: Buffer): Buffer; } }
type Method = "GET" | "POST";
declare function go(m: Method, x: number | string): void;
interface KV {
  get(key: string): Promise<string | null>;
  get(key: string, type: "text"): Promise<string | null>;
  get(key: string, type: "json"): Promise<any>;
  get(key: string[], type: "text"): Promise<Map<string, string | null>>;
}
declare function f(a?: string, b?: number | null, c?: boolean): void;
"#)
    );
}

#[test]
fn a_promise_rejects_with_tw_rejects_and_throws_with_throws_beside_it() {
    let lowered = |tags: &str| {
        let doc = match tags {
            "" => String::new(),
            tags => format!("/** {} */", tags.replace("; ", "\n * ")),
        };
        let text = ir(&format!("{doc}\ndeclare function a(): Promise<boolean>;"));
        let member = text.lines().find(|l| l.starts_with("a(")).unwrap();
        member.to_string()
    };
    for (tags, member) in [
        ("", "a(): future<bool>;"),
        ("@throws {never}", "a(): future<bool, never>;"),
        ("@throws {TypeError}", "a(): future<bool, TypeErr>;"),
        ("@tw-rejects {never}", "a(): future<bool, never>;"),
        ("@tw-rejects {TypeError}", "a(): future<bool, TypeErr>;"),
        (
            "@throws {RangeError}; @tw-rejects {TypeError}",
            "a(): future<bool, TypeErr> throws RangeErr;",
        ),
        (
            "@tw-rejects {TypeError}; @throws {RangeError}",
            "a(): future<bool, TypeErr> throws RangeErr;",
        ),
        (
            "@throws {never}; @tw-rejects {TypeError}",
            "a(): future<bool, TypeErr>;",
        ),
        (
            "@throws {RangeError}; @tw-rejects {never}",
            "a(): future<bool, never> throws RangeErr;",
        ),
        (
            "@throws {never}; @tw-rejects {never}",
            "a(): future<bool, never>;",
        ),
        // Prose alone names no type.
        (
            "@throws when it fails; @tw-rejects later",
            "a(): future<bool>;",
        ),
    ] {
        assert_eq!(lowered(tags), member, "{tags}");
    }
}

#[test]
fn tw_rejects_reads_the_promise_the_ir_does() {
    let text = ir(r#"
type Later<T> = Promise<T[]>;
declare class Kv<T> {
  /** @tw-rejects {never} */
  like(): PromiseLike<string>;
  /** @tw-rejects {never} */
  aliased(): Later<T>;
  /** @tw-rejects {RangeError} */
  each<U>(f: (value: T) => U, limit?: number): Promise<U>;
  /** @tw-rejects {never} */
  maybe(): Promise<string> | undefined;
  /** @tw-rejects {never} */
  on: () => Promise<void>;
}
"#);
    for member in [
        "like(): future<str, never>;",
        "aliased(): future<arr<T>, never>;",
        "each<U>(f: fn(T) -> U): future<U, RangeErr>;",
        "each<U>(f: fn(T) -> U, limit: f64): future<U, RangeErr>;",
        "maybe(): future<str>? throws;",
        "get on(): fn() -> future<unit>;",
    ] {
        assert!(text.contains(member), "{member}\n{text}");
    }
}

#[test]
fn tw_rejects_is_ignored_where_no_promise_is_returned() {
    let src = r#"
interface Kv {
  /** @tw-rejects {TypeError} */
  size(): number;
  /** @tw-rejects {never} */
  readonly ready: Promise<void>;
}
/** @tw-rejects {never} */
declare const later: () => Promise<void>;
"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower(&module, &gctx);
    let text = ts_gen_abi::text::print(&lowered.ir);
    assert!(text.contains("size(): f64 throws;"), "{text}");
    assert!(text.contains("get ready(): future<unit>;"), "{text}");
    assert!(text.contains("later(): future<unit>;"), "{text}");
    let ignored = ["`Kv.Size`: `@tw-rejects` is ignored, as it doesn't return a `Promise`"];
    assert_eq!(lowered.diagnostics, ignored);
    assert_eq!(lowered.ignored_tags, ignored);
    let parsed: Vec<&str> = gctx
        .diagnostics
        .diagnostics
        .iter()
        .filter(|d| d.level == crate::util::diagnostics::DiagnosticLevel::Warning)
        .map(|d| d.message.as_str())
        .collect();
    assert_eq!(
        parsed,
        [
            "`@tw-rejects` on `ready` is ignored: only a function or a method takes it",
            "`@tw-rejects` on `later` is ignored: only a function or a method takes it",
        ]
    );
}

#[test]
fn unexported_module_class_is_an_interface() {
    let text = ir(r#"
declare module "m" {
  class Hidden { constructor(); static make(): Hidden; get secret(): string; }
  export class Shown { hidden(): Hidden; }
  export {};
}
"#);
    assert!(text.contains("interface Hidden {"), "{text}");
    assert!(!text.contains("make"), "{text}");
    assert!(text.contains("export { Shown };"), "{text}");
}

#[test]
fn a_unions_empties_join_a_types_own() {
    use super::types::with_empties;
    use ts_gen_abi::ir::Type as T;
    let foo = || T::named(["Foo"]);
    let q = |t| T::Nullable(Box::new(t), false);
    let bang = |t| T::Nullable(Box::new(t), true);
    for strict in [false, true] {
        assert_eq!(with_empties(foo(), false, false, strict), foo());
        assert_eq!(with_empties(foo(), true, false, strict), bang(foo()));
        assert_eq!(with_empties(foo(), false, true, strict), q(foo()));
    }
    assert_eq!(with_empties(foo(), true, true, false), q(foo()));
    assert_eq!(with_empties(foo(), true, true, true), bang(q(foo())));
    assert_eq!(with_empties(bang(foo()), false, true, false), q(foo()));
    assert_eq!(with_empties(bang(foo()), false, true, true), bang(q(foo())));
    assert_eq!(with_empties(q(foo()), true, false, false), q(foo()));
    assert_eq!(with_empties(q(foo()), true, false, true), bang(q(foo())));
    // `Any` holds both, so it never needs the two apart.
    assert_eq!(with_empties(T::Any, true, true, true), q(T::Any));
}

#[test]
fn any_holds_null_and_undefined() {
    let text = ir(r#"
interface Bag { value: any; nullable: unknown | null; missing?: any; }
declare function take(a: any | undefined, b?: unknown): void;
declare function lead(a?: any, b?: number): void;
"#);
    assert!(text.contains("get value(): Any;"), "{text}");
    assert!(text.contains("get nullable(): Any;"), "{text}");
    assert!(text.contains("set nullable(value: Any);"), "{text}");
    assert!(text.contains("get missing(): Any?;"), "{text}");
    assert!(text.contains("take(a: Any) throws;"), "{text}");
    assert!(text.contains("take(a: Any, b: Any) throws;"), "{text}");
    assert!(text.contains("lead(a: Any?, b: f64) throws;"), "{text}");
}

#[test]
fn split_interface_lowers_alike_wherever_its_var_falls() {
    let blocks = [
        "interface ME<T = any> extends Ev { readonly data: T; }",
        "interface ME<T = any> { more(): void; }",
    ];
    // The construct signature's own parameter binds the class's, under
    // either name, and is no type of its own.
    for var in [
        "declare var ME: { prototype: ME; new <T>(data: T): ME<T>; };",
        "declare var ME: { prototype: ME; new <U>(data: U): ME<U>; };",
    ] {
        for at in 0..=blocks.len() {
            let mut decls = blocks.to_vec();
            decls.insert(at, var);
            let src = format!("interface Ev {{}} {}", decls.join(" "));
            assert_eq!(
                ir(&src),
                "ir 1;

interface Ev {}

class ME<T = Any> extends Ev {
  new(data: T) throws;
  get data(): T;
  more() throws;
}
",
                "{src}"
            );
        }
    }
}

#[test]
fn a_provided_classes_type_parameters_are_any() {
    let text = ir_providing(
        "declare class Response {}",
        r#"
export declare class Slot<T, U extends Response = Response> {
  get(): T;
  later(): Promise<T>;
  either(): T | Promise<T>;
  set(value: T, other: U): void;
  list(): T[];
  readonly value: T;
  static of(value: T): T;
  static later(): Promise<T>;
  static either(): T | Promise<T>;
  static wrap<V>(value: V): Slot<V>;
}
"#,
    );
    let class = &text[text.find("export class Slot").unwrap()..];
    assert_eq!(
        class,
        "export class Slot {
  get(): Any throws;
  later(): future<Any>;
  either(): future<Any>;
  set(value: Any, other: Any) throws;
  list(): arr<Any> throws;
  get value(): Any;
  static of(value: Any): Any throws;
  static later(): future<Any>;
  static either(): future<Any>;
  static wrap<V>(value: V): Slot throws;
}
"
    );
}

#[test]
fn a_declaration_left_out_is_located_where_it_is_declared() {
    let (module, gctx) = crate::parse_source(
        r#"
interface Bag { empty: never; [key: symbol]: string; take(x: never): void; }
declare class Any { constructor(x: never); static none: never; }
declare const nothing: never;
declare namespace Deep { function refuse(x: never): void; }
declare class Merged {}
declare namespace Merged { const nothing: never; }
interface Stub {}
type Wrap = Stub;
declare const Wrap: { new (x: never): Stub };
type Other = string;
declare const Other: { new (): string };
declare module "m" { const _hidden: never; export { _hidden as shown }; }
"#,
        None,
    )
    .unwrap();
    let lowered = lower(&module, &gctx);
    let found: Vec<(Option<&str>, String, Option<&str>)> = lowered
        .unlowered
        .iter()
        .map(|u| {
            assert!(lowered.diagnostics.contains(&u.message), "{}", u.message);
            (
                u.owner.module.as_deref(),
                u.owner.path.join("."),
                u.name.as_deref(),
            )
        })
        .collect();
    let global = |path: &str, name| (None, path.to_string(), name);
    let expected = vec![
        global("Bag", Some("empty")),
        global("Bag", None),
        global("Bag", Some("take")),
        // A class is where the IR names it, a constructor `constructor`.
        global("Any_", Some("constructor")),
        global("Any_", Some("none")),
        global("", Some("nothing")),
        global("Deep", Some("refuse")),
        // A namespace's member folded into its class is the namespace's.
        global("Merged", Some("nothing")),
        // A construct signature is its variable's, not the type's it makes.
        global("", Some("Wrap")),
        global("", Some("Other")),
        // A module's is under its own name, not the one it's exported as.
        (Some("m"), String::new(), Some("_hidden")),
    ];
    assert_eq!(found, expected);
}

/// The member lines of `text` naming `name`, as `get …; set …;`.
fn accessors(text: &str, name: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| {
            l.starts_with(&format!("get {name}(")) || l.starts_with(&format!("set {name}("))
        })
        .collect();
    lines.join(" ")
}

const PROPERTY_EMPTIES: &str = r#"
declare class A {}
interface P {
  opt?: A;
  optNull?: A | null;
  optUndef?: A | undefined;
  optBoth?: A | null | undefined;
  reqNull: A | null;
  reqUndef: A | undefined;
  reqBoth: A | null | undefined;
}
"#;

#[test]
fn a_setter_is_not_called_for_undefined() {
    let text = ir(PROPERTY_EMPTIES);
    for (name, get, set) in [
        ("opt", "A?", "A"),
        ("optNull", "A?", "A"),
        ("optUndef", "A?", "A"),
        ("optBoth", "A?", "A"),
        ("reqNull", "A!", "A!"),
        ("reqUndef", "A?", "A"),
        ("reqBoth", "A?", "A"),
    ] {
        assert_eq!(
            accessors(&text, name),
            format!("get {name}(): {get}; set {name}(value: {set});"),
            "{text}"
        );
    }
}

#[test]
fn a_strict_setter_keeps_null() {
    let text = strict_ir(PROPERTY_EMPTIES);
    for (name, get, set) in [
        ("opt", "A?", "A"),
        ("optNull", "A?!", "A!"),
        ("optUndef", "A?", "A"),
        ("optBoth", "A?!", "A!"),
        ("reqNull", "A!", "A!"),
        ("reqUndef", "A?", "A"),
        ("reqBoth", "A?!", "A!"),
    ] {
        assert_eq!(
            accessors(&text, name),
            format!("get {name}(): {get}; set {name}(value: {set});"),
            "{text}"
        );
    }
}

/// A property is set as a trailing parameter of its type is passed.
#[test]
fn a_setter_takes_what_an_omittable_parameter_does() {
    let src = r#"
declare class WebSocket {}
declare class CSSNumericValue {}
type CSSNumberish = number | CSSNumericValue;
type Nullable<T> = T | null;
type MaybeSocket = WebSocket | null;
interface ResponseInit {
  webSocket?: WebSocket | null;
  aliased?: MaybeSocket;
  generic?: Nullable<WebSocket>;
  both: MaybeSocket | undefined;
  static?: null;
}
interface AnimationPlaybackEventInit {
  currentTime?: CSSNumberish | null;
}
declare class Holder {
  static shared?: WebSocket | null;
}
declare function webSocket(value?: WebSocket | null): void;
declare function aliased(value?: MaybeSocket): void;
declare function generic(value?: Nullable<WebSocket>): void;
declare function both(value: MaybeSocket | undefined): void;
declare function currentTime(value?: CSSNumberish | null): void;
"#;
    for (strict, socket, numberish) in [
        (false, "WebSocket", "union CSSNumberish"),
        (true, "WebSocket!", "union CSSNumberish!"),
    ] {
        let text = match strict {
            true => strict_ir(src),
            false => ir(src),
        };
        for name in ["webSocket", "aliased", "generic", "both"] {
            assert!(
                text.contains(&format!("set {name}(value: {socket});")),
                "{name}\n{text}"
            );
            assert!(
                text.contains(&format!("\n{name}(value: {socket}) throws;")),
                "{name}\n{text}"
            );
        }
        assert!(
            text.contains(&format!("static set shared(value: {socket});")),
            "{text}"
        );
        assert!(
            text.contains(&format!("set currentTime(value: {numberish});")),
            "{text}"
        );
        assert!(
            text.contains(&format!("\ncurrentTime(value: {numberish}) throws;")),
            "{text}"
        );
        // `null` alone is still its own arm.
        assert!(
            text.contains("@js(args = (null))\n  set static();"),
            "{text}"
        );
    }
}

/// A union's branch requiring `null` is written it, where every branch
/// leaving the property out lets not setting it stand for the empty.
#[test]
fn a_branch_requiring_null_keeps_its_setter() {
    let src = r#"
type Required = { kind: "image"; src?: string } | { kind: "blank"; src: null };
type Optional = { kind: "image"; src?: string } | { kind: "blank"; src?: null };
declare function cover(a: Required, b: Optional): void;
"#;
    for text in [ir(src), strict_ir(src)] {
        let required = text.split("interface Optional").next().unwrap();
        assert!(required.contains("set src(value: str!);"), "{text}");
    }
    let optional = |text: &str| text.split("interface Optional").nth(1).unwrap().to_string();
    assert!(optional(&ir(src)).contains("set src(value: str);"), "{src}");
    assert!(
        optional(&strict_ir(src)).contains("set src(value: str!);"),
        "{src}"
    );
}
