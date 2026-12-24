use super::{lower, lower_with, LibOptions, Lowered, Options};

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
    use std::hash::{Hash, Hasher};
    let (module, mut gctx) = crate::parse_source(src, None).unwrap();
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (src, provides).hash(&mut hash);
    let path = std::env::temp_dir().join(format!(
        "ts-gen-lower-{}-{:x}.d.ts",
        std::process::id(),
        hash.finish()
    ));
    std::fs::write(&path, provides).unwrap();
    let resolved = crate::provides::resolve(path.to_str().unwrap(), &module, &mut gctx);
    std::fs::remove_file(&path).unwrap();
    let opts = Options {
        provides: resolved.unwrap(),
        ..Options::default()
    };
    printed(&lower_with(&module, &gctx, &opts))
}

/// Whether `text` has each of `lines` as a line.
#[track_caller]
fn assert_lines(text: &str, lines: &[&str]) {
    for line in lines {
        assert!(text.lines().any(|l| l == *line), "no `{line}` in\n{text}");
    }
}

fn printed(lowered: &Lowered) -> String {
    assert_eq!(lowered.stray_tags, []);
    assert_eq!(lowered.redeclared, [""; 0]);
    text(lowered)
}

/// The IR's text, whatever tags lowering found to state nothing.
fn text(lowered: &Lowered) -> String {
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
fn a_promise_rejects_with_what_its_throws_names() {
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
        (
            "@throws {RangeError}; @throws {TypeError}",
            "a(): future<bool, RangeOrTypeErr>;",
        ),
        (
            "@throws {never}; @throws {TypeError}",
            "a(): future<bool, TypeErr>;",
        ),
        // Prose alone names no type.
        ("@throws when it fails", "a(): future<bool>;"),
        (
            "@throws {never}; @throws later",
            "a(): future<bool, never>;",
        ),
    ] {
        assert_eq!(lowered(tags), member, "{tags}");
    }
}

#[test]
fn throws_reads_the_promise_the_ir_does() {
    let text = ir(r#"
type Later<T> = Promise<T[]>;
declare class Kv<T> {
  /** @throws {never} */
  like(): PromiseLike<string>;
  /** @throws {never} */
  aliased(): Later<T>;
  /** @throws {RangeError} */
  each<U>(f: (value: T) => U, limit?: number): Promise<U>;
  /** @throws {RangeError} */
  maybe(): Promise<string> | undefined;
}
"#);
    for member in [
        "like(): future<str, never>;",
        "aliased(): future<arr<T>, never>;",
        "each<U>(f: fn(T) -> U): future<U, RangeErr>;",
        "each<U>(f: fn(T) -> U, limit: f64): future<U, RangeErr>;",
        "maybe(): future<str>? throws RangeErr;",
    ] {
        assert!(text.contains(member), "{member}\n{text}");
    }
}

#[test]
fn a_variable_is_set_where_js_assigns_it_and_throws_what_it_is_tagged() {
    let text = ir(r#"
/** @throws {RangeError} */
declare var guarded: number;
declare const fixed: number;
declare namespace Settings { let depth: number; }
declare module "m" {
  export let count: number;
  export var total: number;
  export namespace config { let depth: number; }
  export class Held {}
  export namespace Held { let limit: number; }
}
"#);
    assert_lines(
        &text,
        &[
            "get guarded(): f64 throws RangeErr;",
            "set guarded(value: f64);",
            "get fixed(): f64;",
            "  get depth(): f64;",
            "  set depth(value: f64);",
            "  get count(): f64;",
            "  get total(): f64;",
            "    get depth(): f64;",
            "    set depth(value: f64);",
            "    static set limit(value: f64);",
        ],
    );
    for unset in ["set fixed", "set count", "set total"] {
        assert!(!text.contains(unset), "{unset}\n{text}");
    }
    // A namespace assigned as the exports is the module, and a `@throws`
    // of no type is a doc.
    let text = ir(r#"
declare module "m" {
  namespace ns {
    /** @throws when detached */
    let depth: number;
  }
  export = ns;
}
"#);
    assert_lines(&text, &["  get depth(): f64;"]);
    assert!(!text.contains("set depth"), "{text}");
}

#[test]
fn a_leftover_tw_rejects_is_warned_of_once_and_dropped() {
    let src = r#"
interface Kv {
  /**
   * Reads a value.
   * @throws {RangeError} on a bad key
   * @tw-rejects {TypeError} when the read fails
   */
  get(key: string): Promise<string>;
  /** @tw-rejects {never} */
  readonly ready: Promise<void>;
}
/** A `@tw-rejects` in prose is prose. */
declare function size(): number;
"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let text = ts_gen_abi::text::print(&lower(&module, &gctx).ir);
    assert_lines(
        &text,
        &[
            "  /// Reads a value.",
            "  /// * `RangeError` — on a bad key",
            "  get(key: str): future<str, RangeErr>;",
            "  get ready(): future<unit>;",
        ],
    );
    assert!(!text.contains("when the read fails"), "{text}");
    let warned: Vec<(&str, u32)> = gctx
        .diagnostics
        .diagnostics
        .iter()
        .filter(|d| d.level == crate::util::diagnostics::DiagnosticLevel::Warning)
        .map(|d| (d.message.as_str(), d.location.as_ref().unwrap().line))
        .collect();
    let gone = "`@tw-rejects` is gone: `@throws` names what a `Promise` rejects with";
    assert_eq!(warned, [(gone, 6), (gone, 9)]);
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
fn a_blocks_own_namespace_is_apart_from_another_blocks() {
    let text = ir(r#"
declare module "m" {
  namespace N { interface Opts { a: string } function f(): void; }
  export namespace Out { function f(): void; }
  function a(o: N.Opts): void;
  export { a, N as M };
}
declare module "m" {
  namespace N { interface Opts { b: number } function g(): void; }
  export namespace Out { function g(): void; }
  function b(o: N.Opts): void;
  export { b, N };
}
"#);
    let count = |line: &str| text.lines().filter(|l| *l == line).count();
    assert_lines(
        &text,
        &[
            "  namespace N {",
            "  @js(name = \"N\")",
            "  namespace N2 {",
            "  a(o: N.Opts) throws;",
            "  b(o: N2.Opts) throws;",
            "  export { Out, a, N as M, b, N2 as N };",
        ],
    );
    // Each holds its own block's members, and the exported one both.
    assert_eq!(count("    interface Opts {"), 2, "{text}");
    assert_eq!(count("    f() throws;"), 2, "{text}");
    assert_eq!(count("    g() throws;"), 2, "{text}");
    assert_eq!(count("  namespace Out {"), 1, "{text}");
}

#[test]
fn a_slice_hint_states_how_a_list_crosses() {
    let lower = |hint: &str, ty: &str| {
        let text = ir(&format!(
            "/** @param v {hint} */\ndeclare function f(v: {ty}): void;"
        ));
        let members = text.lines().filter(|l| l.starts_with("f("));
        members.map(str::to_string).collect::<Vec<_>>()
    };
    let cases: [(&str, &str, &[&str]); 8] = [
        // The array a typed array's copy stands for, as the `Array` it is,
        // beside the enum.
        (
            "{@slice array}",
            "Uint8Array | number[]",
            &["f(v: FV) throws;", "f(v: arr<u8>) throws;"],
        ),
        // An `Array` of `i64` values, beside the enum and its `BigInt`
        // handles.
        (
            "{@slice array}",
            "BigInt64Array | bigint[]",
            &["f(v: FV) throws;", "f(v: arr<i64>) throws;"],
        ),
        // A list of numbers as a typed array: a copy, or a view.
        ("{@slice copy}", "number[]", &["f(v: f64[]) throws;"]),
        ("{@slice view}", "number[]", &["f(v: *f64[]) throws;"]),
        (
            "{@slice mut view}",
            "number[]",
            &["f(v: *mut f64[]) throws;"],
        ),
        (
            "{@slice copy}",
            "number[] | null",
            &["f(v: f64[]!) throws;"],
        ),
        // A typed array alone takes no `Array`, and a list of numbers is one.
        (
            "{@slice array}",
            "Uint8Array",
            &["f(v: Uint8Array) throws;"],
        ),
        ("{@slice array}", "number[]", &["f(v: arr<f64>) throws;"]),
    ];
    for (hint, ty, expected) in cases {
        assert_eq!(lower(hint, ty), expected, "{hint} on `{ty}`");
    }
    // Each of these is the hint's: without it the list crosses otherwise.
    for (hint, ty, expected) in &cases[..6] {
        assert_ne!(lower("", ty), *expected, "{hint} on `{ty}`");
    }
    // A list of anything else has one way to cross.
    for ty in ["string[]", "bigint[]"] {
        assert_eq!(lower("{@slice copy}", ty), lower("", ty), "`{ty}`");
    }
}

#[test]
fn a_slice_hint_on_a_property_states_how_its_constructor_takes_a_list() {
    let lower = |hint: &str, ty: &str| {
        let src = format!("interface O {{\n  /** {hint} */\n  v: {ty};\n}}");
        let (module, gctx) = crate::parse_source(&src, None).unwrap();
        let lowered = lower_with(&module, &gctx, &Options::default());
        let text = printed(&lowered);
        let line = |l: &&str| l.starts_with("set v(") || l.starts_with("new(");
        let members = text.lines().map(str::trim).filter(line);
        let members: Vec<String> = members.map(str::to_string).collect();
        (members, lowered.diagnostics.join("\n"))
    };
    let cases: [(&str, &str, &[&str]); 4] = [
        // A property is one field, whose setter takes what its getter
        // reads: no `Array` beside it.
        (
            "{@slice array}",
            "Uint8Array | number[]",
            &["new(v: OV);", "set v(value: OV);"],
        ),
        // Its setter takes what its getter reads.
        (
            "{@slice copy}",
            "number[]",
            &["new(v: f64[]);", "set v(value: arr<f64>);"],
        ),
        // A property keeps its value past the call, so nothing lends it a
        // view: the hint reads as a copy.
        (
            "{@slice view}",
            "number[]",
            &["new(v: f64[]);", "set v(value: arr<f64>);"],
        ),
        (
            "{@slice mut view}",
            "Uint8Array",
            &["new(v: Uint8Array);", "set v(value: Uint8Array);"],
        ),
    ];
    for (hint, ty, expected) in cases {
        let (members, warnings) = lower(hint, ty);
        assert_eq!(members, expected, "{hint} on `{ty}`");
        let warned = warnings.contains("`O.v`: `{@slice view}` on a property reads as a copy");
        assert_eq!(
            warned,
            hint.contains("view"),
            "{hint} on `{ty}`: {warnings}"
        );
    }
    for (hint, ty, expected) in &cases[1..3] {
        assert_ne!(lower("", ty).0, *expected, "{hint} on `{ty}`");
    }
}

#[test]
fn properties_under_a_class_like_parent_are_no_dictionary() {
    let src = "interface Fetcher { fetch(): void; }
        interface Stub extends Fetcher { readonly id: string; }
        interface Deep extends Stub { name?: string; }
        declare class Resource { constructor(id: string); }
        interface Handle extends Resource { label: string; }
        interface Base { a: string; }
        interface Child extends Base { b?: number; }";
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower_with(&module, &gctx, &Options::default());
    let text = printed(&lowered);
    let built = |name: &str| {
        let from = text.find(&format!("interface {name} ")).unwrap();
        let body = &text[from..];
        body[..body.find("\n}").unwrap()].contains("@js(object")
    };
    // An object the bridge builds would lack the parent's methods.
    for name in ["Stub", "Deep", "Handle"] {
        assert!(!built(name), "`{name}` is built in\n{text}");
    }
    for name in ["Base", "Child"] {
        assert!(built(name), "`{name}` isn't built in\n{text}");
    }
    assert_eq!(lowered.diagnostics, Vec::<String>::new());
}

#[test]
fn a_read_only_collection_is_the_collection() {
    let text =
        ir("declare function f(s: ReadonlySet<string>, m: ReadonlyMap<string, number>): void;");
    assert_lines(&text, &["f(s: Set<Str>, m: Map<Str, F64>) throws;"]);
    assert!(!text.contains("Readonly"), "{text}");
    // One the input declares is its own.
    let text = ir("interface ReadonlySet<T> { has(v: T): boolean }
        declare function f(s: ReadonlySet<string>): void;");
    assert_lines(&text, &["f(s: ReadonlySet<Str>) throws;"]);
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

class ME<T = Any> implements Ev {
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
    // A method's own `T` hides the class's, and no member reads a `T`
    // declared outside the class.
    for outer in ["", "interface T { outer: string; }"] {
        let text = ir_providing(
            &format!(
                "declare class Response {{}}
declare class Base<X> {{ base(): X; }}
{outer}"
            ),
            r#"
export declare class Slot<T, U extends Response = Response> extends Base<T> {
  get(): T;
  later(): Promise<T>;
  either(): T | Promise<T>;
  set(value: T, other: U): void;
  list(): T[];
  readonly value: T;
  map<T>(f: T): T;
  static of<T>(value: T): Slot<T>;
  static outer(): T;
  static wrap<V>(value: V): Slot<V>;
}
"#,
        );
        let class = &text[text.find("export class Slot").unwrap()..];
        assert_eq!(
            class,
            "export class Slot extends Base<Any> {
  get(): Any throws;
  later(): future<Any>;
  either(): future<Any>;
  set(value: Any, other: Any) throws;
  list(): arr<Any> throws;
  get value(): Any;
  map<T>(f: T): T throws;
  static of<T>(value: T): Slot throws;
  static outer(): Any throws;
  static wrap<V>(value: V): Slot throws;
}
"
        );
    }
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

/// A setter writes its property's type less `undefined`, which is said
/// by not calling it: `null` is a value it writes, in either mode.
#[test]
fn a_setter_writes_null_and_is_not_called_for_undefined() {
    for (strict, text) in [
        (false, ir(PROPERTY_EMPTIES)),
        (true, strict_ir(PROPERTY_EMPTIES)),
    ] {
        for (name, get, strict_get, set) in [
            ("opt", "A?", "A?", "A"),
            ("optNull", "A?", "A?!", "A!"),
            ("optUndef", "A?", "A?", "A"),
            ("optBoth", "A?", "A?!", "A!"),
            ("reqNull", "A!", "A!", "A!"),
            ("reqUndef", "A?", "A?", "A"),
            ("reqBoth", "A?", "A?!", "A!"),
        ] {
            let get = if strict { strict_get } else { get };
            assert_eq!(
                accessors(&text, name),
                format!("get {name}(): {get}; set {name}(value: {set});"),
                "strict: {strict}\n{text}"
            );
        }
    }
}

/// An alias's `null` is written too, where an omittable parameter of the
/// same type leaves it to the omission by default.
#[test]
fn a_setter_keeps_the_null_an_omittable_parameter_drops() {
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
        (false, "WebSocket", "CSSNumberish"),
        (true, "WebSocket!", "CSSNumberish!"),
    ] {
        let text = match strict {
            true => strict_ir(src),
            false => ir(src),
        };
        for name in ["webSocket", "aliased", "generic", "both"] {
            assert!(
                text.contains(&format!("set {name}(value: WebSocket!);")),
                "{name}\n{text}"
            );
            assert!(
                text.contains(&format!("\n{name}(value: {socket}) throws;")),
                "{name}\n{text}"
            );
        }
        assert!(
            text.contains("static set shared(value: WebSocket!);"),
            "{text}"
        );
        assert!(
            text.contains("set currentTime(value: CSSNumberish!);"),
            "{text}"
        );
        assert!(
            text.contains(&format!("\ncurrentTime(value: {numberish}) throws;")),
            "{text}"
        );
        // `null` alone is its own arm.
        assert!(
            text.contains("@js(args = (null))\n  set static();"),
            "{text}"
        );
    }
}

/// A discriminated union's merged setter writes the `null` of the branch
/// that has it.
#[test]
fn a_merged_setter_writes_a_branch_null() {
    let src = r#"
type Required = { kind: "image"; src?: string } | { kind: "blank"; src: null };
type Optional = { kind: "image"; src?: string } | { kind: "blank"; src?: null };
declare function cover(a: Required, b: Optional): void;
"#;
    for text in [ir(src), strict_ir(src)] {
        assert_eq!(text.matches("set src(value: str!);").count(), 2, "{text}");
    }
}

#[test]
fn a_methods_type_parameter_hides_a_lib_roots_defaulted_one() {
    let (module, gctx) = crate::parse_source(
        "interface Foo { f: number; }
declare class Box<T = Foo> {
  map<T>(f: T): T;
  nested<T>(cb: (x: T) => T): T;
  after(x: T): T;
}
interface IBox<T = Foo> { map<T>(f: T): T; after(x: T): T; }",
        None,
    )
    .unwrap();
    let opts = Options {
        lib: Some(LibOptions {
            name: "l".to_string(),
            roots: ["Box", "IBox", "Foo"].map(String::from).to_vec(),
        }),
        ..Options::default()
    };
    let text = printed(&lower_with(&module, &gctx, &opts));
    let roots = &text[text.find("class Box").unwrap()..];
    assert_eq!(
        roots,
        "class Box {
  map<T>(f: T): T throws;
  nested<T>(cb: fn(T) -> T): T throws;
  after(x: Foo): Foo throws;
}

interface IBox {
  map<T>(f: T): T throws;
  after(x: Foo): Foo throws;
}
"
    );
}

#[test]
fn a_provided_result_or_its_promise_is_a_future() {
    let text = ir_providing(
        "declare class Response {}
type Awaitable<T> = T | Promise<T>;
type Voidish = void | Promise<void>;",
        r#"
export function two(): Response | string | Promise<Response | string>;
export function nullable(): Response | null | Promise<Response | null>;
export function optional(): Response | undefined | Promise<Response | undefined>;
export function aliased(): Awaitable<Response>;
export function voidish(): Voidish;
export declare class Counter {
  two(): Response | string | Promise<Response | string>;
  nullable(): Response | null | Promise<Response | null>;
  static optional(): Response | undefined | Promise<Response | undefined>;
  aliased(): Awaitable<Response>;
  static voidish(): Voidish;
}
"#,
    );
    assert_lines(
        &text,
        &[
            "export two(): future<TwoResult>;",
            "export nullable(): future<Response!>;",
            "export optional(): future<Response?>;",
            "export aliased(): future<Response>;",
            "export voidish(): future<unit>;",
            "  two(): future<CounterTwoResult>;",
            "  nullable(): future<Response!>;",
            "  static optional(): future<Response?>;",
            "  aliased(): future<Response>;",
            "  static voidish(): future<unit>;",
        ],
    );
}

#[test]
fn an_aliased_result_is_read_where_its_alias_is_written() {
    let text = ir_providing(
        r#"
interface Thing { top: string; }
interface Other { other: string; }
declare namespace NS {
  interface Thing { x: number; }
  namespace Deep { interface Leaf { d: number; } }
  type Aw = Thing | Promise<Thing>;
  type Inner = Aw;
  type Mixed<T> = T | Promise<Thing>;
  type Each<T> = T | Promise<T>;
  type Default<T = Thing> = T | Promise<T>;
  type Qualified = NS.Thing | Promise<NS.Thing>;
  type Relative = Deep.Leaf | Promise<Deep.Leaf>;
  type List = Thing[] | Promise<Thing[]>;
  type Pair = [Thing, number] | Promise<[Thing, number]>;
  type Both = (Thing & Other) | Promise<Thing & Other>;
  type Thunk = (() => Thing) | Promise<() => Thing>;
  type Taker = ((thing: Thing) => void) | Promise<(thing: Thing) => void>;
  type Outside = [Other[], (other: Other) => Other] | Promise<[Other[], (other: Other) => Other]>;
}
declare module "mod" {
  export interface Item { n: number; }
  export type ItemAw = Item | Promise<Item>;
}
"#,
        r#"
import { ItemAw } from "mod";
export function named(): NS.Aw;
export function inner(): NS.Inner;
export function mixed(): NS.Mixed<Thing>;
export function each(): NS.Each<NS.Thing>;
export function imported(): ItemAw;
export function defaulted(): NS.Default;
export function qualified(): NS.Qualified;
export function relative(): NS.Relative;
export function list(): NS.List;
export function pair(): NS.Pair;
export function both(): NS.Both;
export function thunk(): NS.Thunk;
export function taker(): NS.Taker;
export function outside(): NS.Outside;
export declare class C {
  named(): NS.Aw;
  inner(): NS.Inner;
  static mixed(): NS.Mixed<Thing>;
  static imported(): ItemAw;
  each(): NS.Each<Thing>;
}
"#,
    );
    // `Thing`, `Deep` and `Item` are the alias's own where it's written,
    // and not what the `--provides` file names so: the union stays as
    // declared, and one over type parameters names them from the root.
    assert_lines(
        &text,
        &[
            "export named(): NS.Aw throws;",
            "export inner(): NS.Aw throws;",
            "export mixed(): MixedResult throws;",
            "export each(): future<NS.Thing>;",
            "export imported(): \"mod\".ItemAw throws;",
            "export defaulted(): Default throws;",
            "export qualified(): future<NS.Thing>;",
            "export relative(): NS.Relative throws;",
            "export list(): NS.List throws;",
            "export pair(): NS.Pair throws;",
            "export both(): NS.Both throws;",
            "export thunk(): NS.Thunk throws;",
            "export taker(): NS.Taker throws;",
            "export outside(): future<(arr<Other>, fn(Other) -> Other)>;",
            "  named(): NS.Aw throws;",
            "  inner(): NS.Aw throws;",
            "  static mixed(): CMixedResult throws;",
            "  static imported(): \"mod\".ItemAw throws;",
            "  each(): future<Thing>;",
            "  Thing(.NS.Thing);",
            "  Future(future<.NS.Thing>);",
        ],
    );
}

#[test]
fn an_alias_over_a_type_level_construct_stays_a_union() {
    let text = ir_providing(
        "declare class Response {}
interface Thing { top: string; }
interface M { a: string; b: number; }
declare const thing: Thing;
type Typed = typeof thing | Promise<typeof thing>;
type Picked<T> = (T extends string ? Thing : T) | Promise<T extends string ? Thing : T>;
type Keys<T> = keyof T | Promise<keyof T>;
type Top<T> = T[\"top\"] | Promise<T[\"top\"]>;
type Flags<T> = { [K in keyof T]: boolean } | Promise<{ [K in keyof T]: boolean }>;
type KeyList<T> = (keyof T)[] | Promise<(keyof T)[]>;
type Val<K extends keyof M> = M[K] | Promise<M[K]>;
type Tpl<T extends string> = `a${T}` | Promise<`a${T}`>;
type KeyDefault<T, K = keyof T> = T | Promise<T>;
type TopDefault<T = Thing[\"top\"]> = T | Promise<T>;
type TplDefault<T = `a${string}`> = T | Promise<T>;
type FlagsDefault<T = { [K in keyof Thing]: boolean }> = T | Promise<T>;
type ObjectDefault<T = { a: number }> = T | Promise<T>;
type UnknownDefault<T = unknown> = T | Promise<T>;
type EmptyDefault<T = {}> = T | Promise<T>;",
        "export function typed(): Typed;
export function picked(): Picked<string>;
export function keys(): Keys<Thing>;
export function top(): Top<Thing>;
export function flags(): Flags<Thing>;
export function keyList(): KeyList<Thing>;
export function val(): Val<\"a\">;
export function tpl(): Tpl<\"b\">;
export function keyDefault(): KeyDefault<Response>;
export function topDefault(): TopDefault<Response>;
export function tplDefault(): TplDefault<Response>;
export function flagsDefault(): FlagsDefault<Response>;
export function objectDefault(): ObjectDefault<Response>;
export function unknownDefault(): UnknownDefault<Response>;
export function emptyDefault(): EmptyDefault<Response>;",
    );
    // So does one with such a default, whether or not the argument is given.
    assert_lines(
        &text,
        &[
            "export typed(): Typed throws;",
            "export picked(): Picked throws;",
            "export keys(): Keys throws;",
            "export top(): Top throws;",
            "export flags(): Flags throws;",
            "export keyList(): KeyList throws;",
            "export val(): Val throws;",
            "export tpl(): Tpl throws;",
            "export keyDefault(): KeyDefaultResult throws;",
            "export topDefault(): TopDefaultResult throws;",
            "export tplDefault(): TplDefaultResult throws;",
            "export flagsDefault(): FlagsDefaultResult throws;",
            "export objectDefault(): ObjectDefaultResult throws;",
            "enum Picked {",
            "enum KeyDefaultResult {",
            "export unknownDefault(): future<Response>;",
            "export emptyDefault(): future<Response>;",
        ],
    );
}

#[test]
fn an_alias_of_its_argument_nests_in_itself_as_a_result() {
    let aliases = "interface X { x: number; }
type Awaitable<T> = T | Promise<T>;
type Wrap<T> = T; type Pass<T> = Wrap<T>; type Twice<T> = Wrap<Wrap<T>>;";
    for result in [
        "Wrap<Wrap<Awaitable<X>>>",
        "Pass<Pass<Awaitable<X>>>",
        "Twice<Twice<Awaitable<X>>>",
    ] {
        let text = ir_providing(
            aliases,
            &format!(
                "export function f(): {result};
export declare class C {{ m(): {result}; static s(): {result}; }}"
            ),
        );
        assert_lines(
            &text,
            &[
                "export f(): future<X>;",
                "  m(): future<X>;",
                "  static s(): future<X>;",
            ],
        );
    }
}

#[test]
fn a_circular_alias_result_is_any() {
    let aliases = "type A = B; type B = A; type Self = Self;
type Grow<T> = Grow<T[]>; type GA<T> = GB<T[]>; type GB<T> = GA<T>;
type Wrap<T> = T; type W = Wrap<W>; type WG<T> = Wrap<WG<T[]>>;";
    for result in ["A", "Self", "Grow<string>", "GA<string>", "W", "WG<string>"] {
        let text = ir_providing(
            aliases,
            &format!(
                "export function f(): {result};
export declare class C {{ m(): {result}; static s(): {result}; }}"
            ),
        );
        assert_lines(
            &text,
            &[
                "export f(): Any throws;",
                "  m(): Any throws;",
                "  static s(): Any throws;",
            ],
        );
    }
}

const UNION_DECLS: &str = r#"
declare class Blob {}
declare class Stream<T = any> {}
interface Fields { a?: number; }
interface Other { b?: number; }
type Whole = Blob | Fields | string | number | boolean | symbol | object;
type Generic = Stream<string> | string;
type Lists = string[] | number[];
"#;

fn union_ir(src: &str) -> String {
    ir(&format!("{UNION_DECLS}{src}"))
}

#[test]
fn an_inline_union_parameter_is_its_enum() {
    let text = union_ir(
        r#"
type Pair = Blob | string;
declare function inline(x: Blob | number): void;
declare function nullable(x?: Blob | number | null): void;
declare function named(x: Pair): void;
declare function spelled(x: Blob | string): void;
"#,
    );
    assert_lines(
        &text,
        &[
            "inline(x: InlineX) throws;",
            "nullable(x: NullableX) throws;",
            "named(x: Pair) throws;",
            // Written out, an alias's union is its use's own enum.
            "spelled(x: SpelledX) throws;",
        ],
    );
    for name in ["InlineX", "NullableX"] {
        assert_eq!(enum_arms(&text, name), ["Blob(Blob);", "F64(f64);"]);
    }
    for name in ["Pair", "SpelledX"] {
        assert_eq!(enum_arms(&text, name), ["Blob(Blob);", "Str(str);"]);
    }
}

#[test]
fn a_union_alias_of_primitives_and_classes_is_a_parameter_s_type() {
    let text = union_ir(
        r#"
type Shapes = Fields | Other;
type Bytes = ArrayBuffer | ArrayBufferView | string;
declare function whole(x: Whole): void;
declare function optional(x?: Whole): void;
declare function nullable(x: Whole | null): void;
declare function shapes(x: Shapes): void;
declare function bytes(x: Bytes): void;
"#,
    );
    assert!(text.contains("\nwhole(x: Whole) throws;"), "{text}");
    assert!(text.contains("\noptional(x: Whole) throws;"), "{text}");
    assert!(text.contains("\nnullable(x: Whole!) throws;"), "{text}");
    assert!(text.contains("\nshapes(x: Shapes) throws;"), "{text}");
    assert!(text.contains("\nbytes(x: Bytes) throws;"), "{text}");
    assert_eq!(enum_arms(&text, "Bytes"), ["Buffer(buffer);", "Str(str);"]);
}

#[test]
fn an_overload_that_is_an_arm_of_anothers_enum_is_left_to_derive() {
    let text = ir(r#"
type Whole = Blob | string;
declare class K {
  f(x: Whole): void;
  f(x: string): void;
  f(x: number): void;
}
"#);
    let f: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("f("))
        .collect();
    assert_eq!(f, ["f(x: Whole) throws;", "f(x: f64) throws;"], "{text}");
}

#[test]
fn an_overload_of_a_class_a_buffer_takes_stays() {
    let text = ir(r#"
declare class K {
  g(x: ArrayBuffer | ArrayBufferView): void;
  g(x: ArrayBuffer): void;
}
"#);
    let g: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("g("))
        .collect();
    assert_eq!(
        g,
        ["g(x: buffer) throws;", "g(x: ArrayBuffer) throws;"],
        "{text}"
    );
}

#[test]
fn a_default_states_a_union_alias_over_the_parameters_before_it() {
    let text = ir(r#"
interface Incoming<H = unknown> { host?: H; }
interface Init { cache?: string; }
type CfProperties<H = unknown> = Incoming<H> | Init;
type OneOf<T> = T | number[];
declare class Request<Meta = unknown, Cf = CfProperties<Meta>> { cf?: Cf; }
type RequestInfo<Meta = unknown, Cf = CfProperties<Meta>> = Request<Meta, Cf> | string;
declare function fetch(input: RequestInfo, other: Request<string>): Request;
declare function one(of: OneOf<string>): OneOf<Init>;
"#);
    assert_lines(
        &text,
        &[
            "class Request<Meta = Any, Cf = CfProperties> {",
            // A use that leaves a default out writes it with the arguments
            // before it in place, and the alias names its defaults alone.
            "fetch(input: RequestInfo, other: Request<Str, FetchOther>): Request<Any, CfProperties> throws;",
            "one(of: OneOf): OneResult throws;",
        ],
    );
    for (name, arms) in [
        (
            "CfProperties",
            ["Incoming(.Incoming<Any>);", "Init(.Init);"],
        ),
        ("FetchOther", ["Incoming(.Incoming<Str>);", "Init(.Init);"]),
        (
            "RequestInfo",
            ["Request(.Request<Any, CfProperties>);", "Str(str);"],
        ),
        ("OneOf", ["Str(str);", "F64Array(arr<f64>);"]),
        ("OneResult", ["F64Array(arr<f64>);", "Init(Init);"]),
    ] {
        assert_eq!(enum_arms(&text, name), arms, "{name}");
    }
}

#[test]
fn a_union_alias_with_any_other_arm_is_a_parameter_s_type() {
    let text = union_ir(
        r#"
type Listy = string[] | string;
type Callback = (() => void) | string;
type Nested = Whole | Stream;
type Tagged = "a" | "b" | Blob;
type Big = Blob | bigint;
declare function generic(x: Generic): void;
declare function listy(x: Listy): void;
declare function callback(x: Callback): void;
declare function nested(x: Nested): void;
declare function tagged(x: Tagged): void;
declare function big(x: Big): void;
"#,
    );
    assert!(text.contains("\ngeneric(x: Generic) throws;"), "{text}");
    assert!(text.contains("\nlisty(x: Listy) throws;"), "{text}");
    assert!(text.contains("\ncallback(x: Callback) throws;"), "{text}");
    assert!(text.contains("\nnested(x: Nested) throws;"), "{text}");
    assert!(text.contains("\ntagged(x: Tagged) throws;"), "{text}");
    assert!(text.contains("\nbig(x: Big) throws;"), "{text}");
}

#[test]
fn a_union_alias_beside_other_arms_is_an_arm_of_its_enum() {
    let text = union_ir(
        r#"
declare function expanded(x: Generic | Blob): void;
declare function whole(x: Whole | Other): void;
"#,
    );
    assert!(text.contains("\nexpanded(x: ExpandedX) throws;"), "{text}");
    assert!(text.contains("\nwhole(x: WholeX) throws;"), "{text}");
    assert_eq!(
        enum_arms(&text, "ExpandedX"),
        ["Generic(Generic);", "Blob(Blob);"]
    );
    assert_eq!(
        enum_arms(&text, "WholeX"),
        ["Whole(Whole);", "Other(Other);"]
    );
}

#[test]
fn a_union_of_arms_the_bridge_cant_tell_apart_is_a_parameter_s_type() {
    let text = union_ir(
        r#"
type Streams = Stream<string> | Stream<number>;
declare function lists(x: Lists): void;
declare function streams(x: Streams): void;
interface Table { [key: string]: string | number; }
"#,
    );
    assert!(text.contains("\nlists(x: Lists) throws;"), "{text}");
    assert!(text.contains("\nstreams(x: Streams) throws;"), "{text}");
    assert!(text.contains("at(key: str): TableAtResult?;"), "{text}");
    assert!(
        text.contains("setAt(key: str, value: TableValue);"),
        "{text}"
    );
    for name in ["TableAtResult", "TableValue"] {
        assert_eq!(enum_arms(&text, name), ["Str(str);", "F64(f64);"]);
    }
}

#[test]
fn a_setter_takes_a_union_as_a_parameter_does() {
    let text = union_ir(
        r#"
interface Bag { whole: Whole; generic?: Generic | null; lists: Lists; inline: Blob | number; }
"#,
    );
    assert!(text.contains("set whole(value: Whole);"), "{text}");
    assert!(text.contains("set generic(value: Generic!);"), "{text}");
    assert!(text.contains("set lists(value: Lists);"), "{text}");
    assert!(text.contains("set inline(value: BagInline);"), "{text}");
    assert_eq!(enum_arms(&text, "BagInline"), ["Blob(Blob);", "F64(f64);"]);
}

/// The IR of the typed-array uses, with the unions spelled as given.
fn typed_array_ir(floats: &str, bigs: &str, clamped: &str) -> String {
    ir(&format!(
        r#"
type Float32List = Float32Array | number[];
type BigInt64List = BigInt64Array | bigint[];
type ClampedList = Uint8ClampedArray | number[];
type Float16List = Float16Array | number[];
type Views = Int32Array | Uint32Array;
declare function read(): Float32List;
declare function readBig(): BigInt64List;
declare function readClamped(): ClampedList;
declare function plain(v: {floats}): void;
declare function nullable(v: {floats} | null): void;
declare function optional(v?: {floats}): void;
declare function beside(v: {floats} | string): void;
declare function excluded(v: Exclude<{floats} | string, string>): void;
declare function both(a: {floats}, b: {floats}): void;
declare function big(v: {bigs}): void;
declare function clamped(v: {clamped}): void;
declare function nested(v: ({floats})[], f: (v: {floats}) => void): void;
declare function views(v: Views): void;
declare function half(v: Float16List): void;
interface Bag {{ field: {floats}; maybe?: {floats} | null; set only(v: {floats}); }}
"#
    ))
}

#[test]
fn a_typed_array_union_is_its_enum() {
    let alias = typed_array_ir("Float32List", "BigInt64List", "ClampedList");
    let inline = typed_array_ir(
        "Float32Array | number[]",
        "BigInt64Array | bigint[]",
        "Uint8ClampedArray | number[]",
    );
    // A write is an enum either way, as a read is: the alias's, or the
    // use's of the union in place.
    assert_lines(&alias, WRITTEN_OUT);
    for text in [&alias, &inline] {
        assert!(!text.contains("f32[]") && !text.contains("i64[]"), "{text}");
    }
    assert_lines(
        &alias,
        &[
            "read(): Float32List throws;",
            "clamped(v: ClampedList) throws;",
            "nested(v: arr<Float32List>, f: fn(Float32List)) throws;",
            "  get field(): Float32List;",
            "  get maybe(): Float32List?;",
        ],
    );
    assert_lines(
        &inline,
        &[
            "read(): Float32List throws;",
            "clamped(v: ClampedV) throws;",
            "nested(v: arr<NestedV>, f: fn(NestedF)) throws;",
            "  get field(): BagField;",
            "  get maybe(): BagMaybe?;",
        ],
    );
}

/// The lines [`typed_array_ir`] writes of its aliases: the enum a read of
/// the union is, and no typed array's copy, which a language derives
/// itself (IR.md §11).
const WRITTEN_OUT: &[&str] = &[
    "plain(v: Float32List) throws;",
    "nullable(v: Float32List!) throws;",
    "optional() throws;",
    "optional(v: Float32List) throws;",
    "beside(v: BesideV) throws;",
    "excluded(v: Float32List) throws;",
    "both(a: Float32List, b: Float32List) throws;",
    "big(v: BigInt64List) throws;",
    // An alias of classes alone is still passed whole.
    "views(v: Views) throws;",
    "half(v: Float16List) throws;",
    "  set field(value: Float32List);",
    "  set maybe(value: Float32List!);",
    "  set only(value: Float32List);",
];

/// A read of the union written in place is an enum of its own.
#[test]
fn a_typed_array_alias_is_the_enum_of_its_union_in_place() {
    let text = ir("type Float32List = Float32Array | number[];
declare function plain(v: Float32List): void;
declare function read(): Float32Array | number[];
");
    assert_lines(
        &text,
        &[
            "plain(v: Float32List) throws;",
            "read(): ReadResult throws;",
            "enum Float32List {",
            "enum ReadResult {",
        ],
    );
}

/// So is one a namespace names as a lib utility; the alias it holds, a
/// union over type parameters, isn't.
#[test]
fn a_typed_array_alias_named_as_a_utility_is_declared() {
    let text = ir("type Float32List = Float32Array | number[];
declare namespace N {
  type Exclude<T, U> = T | U | number[];
  function plain(v: Exclude<Float32List, string>): void;
  function read(): Exclude<Float32List, string>;
}
");
    assert_lines(
        &text,
        &[
            "  plain(v: PlainV) throws;",
            "  read(): ReadResult throws;",
            "enum Float32List {",
        ],
    );
    assert!(!text.contains("Exclude"), "{text}");
}

#[test]
fn a_union_of_literals_is_its_enum() {
    let text = union_ir(
        r#"
type Method = "GET" | "POST";
type Open = "a" | "b" | (string & {});
declare function method(x: Method): void;
declare function open(x: Open): void;
"#,
    );
    assert!(text.contains("\nmethod(x: Method) throws;"), "{text}");
    assert!(text.contains("\nopen(x: Open) throws;"), "{text}");
    assert_eq!(
        enum_arms(&text, "Method"),
        [r#"@js("GET") GET;"#, r#"@js("POST") POST;"#]
    );
    assert_eq!(
        enum_arms(&text, "Open"),
        [r#"@js("a") A;"#, r#"@js("b") B;"#, "@fallback Other(Str);"]
    );
}

#[test]
fn a_union_lists_its_arms_as_it_is_written() {
    let text = union_ir(
        r#"
type Sized = number | "auto" | Blob;
interface El {
  hidden: boolean | "until-found";
  mixed: Blob | "x" | number | "y";
  flag: "on" | true | string[] | false;
}
declare function b(x: 1 | string): void;
declare function sized(x: Sized): void;
"#,
    );
    assert_lines(
        &text,
        &[
            "  get hidden(): ElHidden;",
            "  get mixed(): ElMixed;",
            "  get flag(): ElFlag;",
            "b(x: BX) throws;",
        ],
    );
    assert_eq!(
        enum_arms(&text, "ElHidden"),
        ["Bool(bool);", r#"@js("until-found") UntilFound;"#]
    );
    assert_eq!(
        enum_arms(&text, "ElMixed"),
        [
            "Blob(Blob);",
            r#"@js("x") X;"#,
            "F64(f64);",
            r#"@js("y") Y;"#
        ]
    );
    // Both boolean literals are one `bool`, where the first is written.
    assert_eq!(
        enum_arms(&text, "ElFlag"),
        [r#"@js("on") On;"#, "Bool(bool);", "StrArray(arr<str>);"]
    );
    // A widened literal is its primitive's arm, where it's written.
    assert_eq!(enum_arms(&text, "BX"), ["F64(f64);", "Str(str);"]);
    assert_eq!(
        enum_arms(&text, "Sized"),
        ["F64(f64);", r#"@js("auto") Auto;"#, "Blob(Blob);"]
    );
}

#[test]
fn two_number_arms_read_as_the_first_written() {
    let (module, gctx) = crate::parse_source(
        r#"
interface Tagged { /** @tw-abi u32 */ n: number; }
declare function first(): 1 | Tagged["n"];
declare function last(): Tagged["n"] | 1;
"#,
        None,
    )
    .unwrap();
    let lowered = lower(&module, &gctx);
    let text = printed(&lowered);
    assert_lines(
        &text,
        &["first(): FirstResult throws;", "last(): LastResult throws;"],
    );
    assert_eq!(enum_arms(&text, "FirstResult"), ["F64(f64);", "U32(u32);"]);
    assert_eq!(enum_arms(&text, "LastResult"), ["U32(u32);", "F64(f64);"]);
    // The bridge tests both as numbers, so this is the one read the
    // place of a widened literal decides.
    for (member, arm) in [("first", "F64"), ("last", "U32")] {
        let read = format!("`{member}()`: the result reads");
        let as_arm = format!("each reads as `{arm}`");
        assert!(
            lowered
                .diagnostics
                .iter()
                .any(|d| d.starts_with(&read) && d.ends_with(&as_arm)),
            "{:#?}",
            lowered.diagnostics
        );
    }
}

#[test]
fn a_boolean_literal_beside_its_primitive_isnt_an_arm() {
    let text = union_ir(
        r#"
type Flag = boolean | Blob;
interface El {
  flag: Flag;
  b: true | Blob | false | boolean;
}
"#,
    );
    // The arm is the primitive's, where the primitive is written, so the
    // union isn't `Flag`, which lists `boolean` first.
    assert_lines(&text, &["  get flag(): Flag;", "  get b(): ElB;"]);
    assert_eq!(enum_arms(&text, "Flag"), ["Bool(bool);", "Blob(Blob);"]);
    assert_eq!(enum_arms(&text, "ElB"), ["Blob(Blob);", "Bool(bool);"]);
}

/// Number literals beside `number` are an open set, as string literals
/// beside `string` are: each an arm, and `number` the `@fallback` that
/// takes every other number, as a box. A literal that is no integer is
/// an arm too.
#[test]
fn number_literals_beside_number_are_an_open_set() {
    let text = union_ir(
        r#"
type Status = 200 | 404 | number;
type Step = 0.5 | 1 | number;
interface El {
  status: Status;
  n: 1 | Blob | number;
  code(): 200 | number;
}
declare function send(code: 200 | 404 | number): void;
interface Pair {
  first: 200 | number;
  second: 200 | number;
}
"#,
    );
    assert_eq!(
        enum_arms(&text, "Status"),
        ["200;", "404;", "@fallback Other(F64);"]
    );
    assert_eq!(
        enum_arms(&text, "Step"),
        ["0.5;", "1;", "@fallback Other(F64);"]
    );
    assert_eq!(
        enum_arms(&text, "ElN"),
        ["1;", "Blob(Blob);", "@fallback Other(F64);"]
    );
    assert_lines(&text, &["  code(): ElCodeResult throws;"]);
    assert_eq!(
        enum_arms(&text, "ElCodeResult"),
        ["200;", "@fallback Other(F64);"]
    );
    assert_eq!(
        accessors(&text, "first"),
        "get first(): PairFirst; set first(value: PairFirst);"
    );
    // A parameter of them is one value of the set, as an alias's.
    assert_lines(&text, &["send(code: SendCode) throws;"]);
    assert!(!text.contains("widens"), "{text}");
}

/// Only one arm can take what no other's test takes, so beside both
/// `string` and `number`, each with literals of its own, each is a tested
/// arm after the literals. Beside one primitive with literals of its own,
/// that one is the `@fallback`, and the other is a tested arm.
#[test]
fn literals_beside_string_and_number_are_tested_arms() {
    let text = union_ir(
        r#"
type Both = number | string | "a" | 1;
type Strs = "a" | string | number;
type Nums = 1 | number | string;
"#,
    );
    assert_eq!(
        enum_arms(&text, "Both"),
        ["1;", "F64(f64);", "@js(\"a\") A;", "Str(str);"]
    );
    assert_eq!(
        enum_arms(&text, "Strs"),
        ["@js(\"a\") A;", "F64(f64);", "@fallback Other(Str);"]
    );
    assert_eq!(
        enum_arms(&text, "Nums"),
        ["1;", "Str(str);", "@fallback Other(F64);"]
    );
}

#[test]
fn a_union_written_in_another_order_is_another_type() {
    let text = union_ir(
        r#"
interface El { p: "auto" | Blob; q: Blob | "auto"; }
"#,
    );
    assert_eq!(accessors(&text, "p"), "get p(): ElP; set p(value: ElP);");
    assert_eq!(accessors(&text, "q"), "get q(): ElQ; set q(value: ElQ);");
    assert_eq!(
        enum_arms(&text, "ElP"),
        [r#"@js("auto") Auto;"#, "Blob(Blob);"]
    );
    assert_eq!(
        enum_arms(&text, "ElQ"),
        ["Blob(Blob);", r#"@js("auto") Auto;"#]
    );
}

#[test]
fn an_aliass_arms_keep_their_place_in_a_union_naming_it() {
    let text = union_ir(
        r#"
type Level = "low" | "high";
type Inner = string | Blob;
interface El {
  level: Blob | Level | "off" | "low";
  nested: number | Inner | boolean;
}
"#,
    );
    assert_lines(
        &text,
        &[
            "  get level(): ElLevel;",
            "  set level(value: ElLevel);",
            "  get nested(): ElNested;",
        ],
    );
    // A literal alias beside another type is an arm where it's written,
    // and a literal it already holds isn't an arm again.
    assert_eq!(
        enum_arms(&text, "ElLevel"),
        ["Blob(Blob);", "Level(Level);", r#"@js("off") Off;"#]
    );
    assert_eq!(
        enum_arms(&text, "ElNested"),
        ["F64(f64);", "Inner(Inner);", "Bool(bool);"]
    );
}

#[test]
fn an_open_sets_str_is_its_last_arm() {
    let text = union_ir(
        r#"
interface El { open: string | "a" | Blob | "b"; }
"#,
    );
    assert_lines(&text, &["  get open(): ElOpen;"]);
    assert_eq!(
        enum_arms(&text, "ElOpen"),
        [
            r#"@js("a") A;"#,
            "Blob(Blob);",
            r#"@js("b") B;"#,
            "@fallback Other(Str);",
        ]
    );
}

#[test]
fn a_buffer_is_listed_where_its_first_class_is_written() {
    let text = union_ir(
        r#"
declare class Box<T> { value: T; }
interface El { tag: "none" | ArrayBufferView | string[] | ArrayBuffer; }
declare function boxed(): Box<ArrayBufferView | ArrayBuffer>;
"#,
    );
    assert_lines(
        &text,
        &["  get tag(): ElTag;", "boxed(): Box<BoxedResult> throws;"],
    );
    assert_eq!(
        enum_arms(&text, "ElTag"),
        [
            r#"@js("none") None;"#,
            "Buffer(buffer);",
            "StrArray(arr<str>);"
        ]
    );
    assert_eq!(
        enum_arms(&text, "BoxedResult"),
        [
            "ArrayBuffer(ArrayBuffer);",
            "ArrayBufferView(ArrayBufferView);"
        ]
    );
}

#[test]
fn a_buffer_alias_beside_its_classes_is_one_buffer() {
    let text = union_ir(
        r#"
type Bytes = ArrayBuffer | ArrayBufferView;
interface El { data: Bytes | ArrayBufferView | string | ArrayBuffer; }
declare function whole(): ArrayBuffer | Bytes | ArrayBufferView;
"#,
    );
    assert_lines(&text, &["  get data(): ElData;", "whole(): buffer throws;"]);
    assert_eq!(enum_arms(&text, "ElData"), ["Buffer(buffer);", "Str(str);"]);
}

/// Uses of one union in one owner are an enum each, named for the use.
#[test]
fn uses_of_one_union_in_one_owner_are_an_enum_each() {
    let text = ir(
        "interface Mail { to: string | string[]; cc: string | string[]; bcc: string | string[] }",
    );
    assert_lines(
        &text,
        &[
            "  get to(): MailTo;",
            "  get cc(): MailCc;",
            "  get bcc(): MailBcc;",
        ],
    );
    assert_eq!(enums(&text), ["MailTo", "MailCc", "MailBcc"], "{text}");
}

/// Uses of one union under one name are an enum per owner.
#[test]
fn uses_of_one_union_under_one_name_are_an_enum_per_owner() {
    let text = ir(r#"
interface Embed { pooling: "mean" | "cls" }
interface Rerank { pooling: "mean" | "cls" }"#);
    let embed = "get pooling(): EmbedPooling; set pooling(value: EmbedPooling);";
    let rerank = "get pooling(): RerankPooling; set pooling(value: RerankPooling);";
    assert_eq!(accessors(&text, "pooling"), format!("{embed} {rerank}"));
    assert_eq!(enums(&text), ["EmbedPooling", "RerankPooling"], "{text}");
}

/// Nothing links the uses of one union: `text` is no enum with its
/// owner's `queries`, nor that with `B`'s of its name, however the two
/// are ordered.
#[test]
fn no_owner_and_no_name_links_the_uses_of_one_union() {
    let a = "interface A { text: string | string[]; queries: string | string[] }";
    let b = "interface B { queries: string | string[] }";
    for src in [format!("{a}\n{b}"), format!("{b}\n{a}")] {
        let text = ir(&src);
        assert_lines(
            &text,
            &[
                "  get text(): AText;",
                "  get queries(): AQueries;",
                "  get queries(): BQueries;",
            ],
        );
        assert_eq!(enums(&text).len(), 3, "{text}");
    }
}

/// Uses of one union that share no owner and no name are an enum each.
#[test]
fn uses_sharing_no_owner_and_no_name_are_two_enums() {
    let text = ir("
interface Mail { to: string | string[] }
interface Kv { keys: string | string[] }");
    assert_lines(&text, &["  get to(): MailTo;", "  get keys(): KvKeys;"]);
    assert_eq!(enums(&text), ["MailTo", "KvKeys"], "{text}");
    assert_eq!(enum_arms(&text, "MailTo"), enum_arms(&text, "KvKeys"));
}

/// Uses of one union are one enum where they ask for one name, and a use
/// that asks for another is another enum.
#[test]
fn uses_are_one_enum_only_where_they_ask_for_one_name() {
    let text = ir("interface Mail { to: string | string[] }");
    assert_eq!(enums(&text), ["MailTo"], "{text}");
    let text = ir("interface Kv {
  get(keys: string | string[]): void;
  delete(keys: string | string[]): void;
}");
    assert_eq!(enums(&text), ["KvKeys"], "{text}");
    let text = ir("interface Mail { to: string | string[]; cc: string | string[] }");
    assert_eq!(enums(&text), ["MailTo", "MailCc"], "{text}");
}

/// An enum is named after its owner, whatever another owner's is named
/// and whatever its arms.
#[test]
fn an_enum_is_named_after_its_owner() {
    let text = ir(r#"
interface Reader { mode: "text" | "bytes" }
interface Writer { mode: "append" | "truncate" }"#);
    assert_eq!(enums(&text), ["ReaderMode", "WriterMode"], "{text}");
    let text = ir("
interface EmailAttachmentInline { content: string | number }
interface EmailAttachmentFile { content: string | number }
interface Message { content: string | string[] }");
    assert_eq!(
        enums(&text),
        [
            "EmailAttachmentInlineContent",
            "EmailAttachmentFileContent",
            "MessageContent"
        ],
        "{text}"
    );
}

/// A function owns its result as it does its parameters, and one union
/// in both is an enum of each.
#[test]
fn a_function_s_result_and_parameter_of_one_union_are_an_enum_each() {
    let text = ir("
declare function levels(values: (string | number)[]): (string | number)[];
declare function fetchOne(): string | number[];");
    assert_lines(
        &text,
        &[
            "levels(values: arr<LevelsValues>): arr<LevelsResult> throws;",
            "fetchOne(): FetchOneResult throws;",
        ],
    );
    assert_eq!(
        enums(&text),
        ["LevelsValues", "LevelsResult", "FetchOneResult"],
        "{text}"
    );
}

/// A named set of string literals beside another type is an arm naming
/// it. With literals alone it is listed in place.
#[test]
fn a_named_set_of_literals_beside_another_type_is_an_arm() {
    let text = ir(r#"
type Mode = "fast" | "slow";
declare function mixed(): Mode | number;
declare function more(): Mode | "x" | number | "fast";
declare function flat(): Mode | "x";"#);
    assert_eq!(
        enum_arms(&text, "MixedResult"),
        ["Mode(Mode);", "F64(f64);"]
    );
    assert_eq!(
        enum_arms(&text, "MoreResult"),
        ["Mode(Mode);", "@js(\"x\") X;", "F64(f64);"]
    );
    assert_eq!(
        enum_arms(&text, "FlatResult"),
        [
            "@js(\"fast\") Fast;",
            "@js(\"slow\") Slow;",
            "@js(\"x\") X;"
        ]
    );
}

/// An enum names no type parameter, so arms that differ only by one are
/// the one arm, and a union of one arm is that arm, taken whole.
#[test]
fn arms_that_differ_by_a_type_parameter_are_one_arm() {
    let text = ir("
declare function either<T, U>(x: T | U): void;
declare function mixed<T, U>(z: T | U | string): void;");
    assert_lines(
        &text,
        &[
            "either<T, U>(x: Any) throws;",
            "mixed<T, U>(z: MixedZ) throws;",
        ],
    );
    assert_eq!(enums(&text), ["MixedZ"], "{text}");
    assert_eq!(enum_arms(&text, "MixedZ"), ["Str(str);", "Any(Any);"]);
    let src = "declare function mixed<T>(z: T | string): void;";
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    assert_eq!(
        lower(&module, &gctx).diagnostics,
        ["`mixed.z`: the arm `T` of a union reads as `Any`"]
    );
}

/// A union written with the arms of an alias is no use of the alias: it
/// is named as any other, however many aliases have its arms.
#[test]
fn a_union_of_an_alias_s_arms_is_its_use_s_own_enum() {
    let text = ir("
type Body = string | Blob;
declare class Blob {}
interface Mail { content: string | Blob }
declare function send(payload: string | Blob): void;");
    assert_lines(
        &text,
        &[
            "  get content(): MailContent;",
            "send(payload: SendPayload) throws;",
        ],
    );
    assert_eq!(
        enums(&text),
        ["Body", "MailContent", "SendPayload"],
        "{text}"
    );
    let text = ir("
type Body = string | Blob;
type Part = string | Blob;
declare class Blob {}
interface Mail { content: string | Blob }");
    assert_eq!(enums(&text), ["Body", "Part", "MailContent"], "{text}");
    // Nor is it the enum an alias with type parameters names for its
    // defaults.
    let text = ir("
declare class Cell<T = unknown> { value: T }
type Either<T = unknown> = Cell<T> | string;
declare function one(e: Either): void;
declare function two(x: Cell | string): void;");
    assert_lines(&text, &["one(e: Either) throws;", "two(x: TwoX) throws;"]);
    assert_eq!(enums(&text), ["Either", "TwoX"], "{text}");
}

/// Enums named for their arms are the one enum of those arms, whatever
/// their owners.
#[test]
fn enums_named_for_their_arms_are_one_enum_of_those_arms() {
    let text = ir("
interface Mail { to: string | (string | number)[] }
interface Kv { keys: boolean | (string | number)[] }");
    assert_lines(&text, &["  get to(): MailTo;", "  get keys(): KvKeys;"]);
    assert_eq!(enums(&text), ["StrOrF64", "MailTo", "KvKeys"], "{text}");
}

/// A union alias with type parameters names the enum of its default
/// arguments; a use with others is named as a union written there.
#[test]
fn a_generic_union_alias_names_the_enum_of_its_defaults_alone() {
    let text = ir("
declare class Request<M = unknown> { meta: M }
type Info<M = unknown> = Request<M> | string;
declare function fetch(input: Info): void;
declare function refetch(again: Info<Request>): void;");
    assert_lines(
        &text,
        &[
            "fetch(input: Info) throws;",
            "refetch(again: RefetchAgain) throws;",
        ],
    );
    assert_eq!(enums(&text), ["Info", "RefetchAgain"], "{text}");
}

/// The arms of the enum `name` in `text`, as written in it.
#[track_caller]
fn enum_arms(text: &str, name: &str) -> Vec<String> {
    let head = format!("enum {name} ");
    let mut lines = text.lines().skip_while(|l| !l.starts_with(&head));
    assert!(lines.next().is_some(), "no `enum {name}` in\n{text}");
    lines
        .take_while(|l| *l != "}")
        .map(|l| l.trim().to_string())
        .collect()
}

#[test]
fn a_throws_enum_tests_a_subclass_before_its_parent() {
    let text = ir(r#"
declare class Base {}
declare class Derived extends Base {}
/** @throws {Base | Derived} */
declare function f(): void;
"#);
    assert_eq!(
        enum_arms(&text, "DerivedOrBaseErr"),
        [
            "@js(instance = Derived) Derived(Str);",
            "@js(instance = Base) Base(Str);"
        ]
    );
}

#[test]
fn an_interface_is_tested_by_its_literal_properties() {
    let text = ir(r#"
declare class Shape {}
interface Square extends Shape { readonly sides: 4; }
interface Red extends Square { readonly color: "red"; }
interface Sub extends Red {}
interface Ok { kind: "ok"; value: string; }
interface Either { kind: "a" | "b"; done: false; note?: "x"; }
interface Wide { a: 1 | 2 | 3; b: "x" | "y"; c: true; }
interface NotFound extends Error { readonly name: "NotFound"; }
interface Plain { kind: string; }
interface Dashed { "a-b": 1; }
interface Consts { readonly A: 1; readonly B: 2; readonly C: 3; readonly D: 4; readonly on: true; readonly type: "consts"; }
declare function f(a: Square, b: Red, c: Sub, d: Ok, e: Either, g: Wide, h: NotFound, i: Plain, j: Dashed, k: Consts): void;
"#);
    let tests: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with("@js(instance"))
        .collect();
    assert_eq!(
        tests,
        [
            "@js(instance = Shape[sides = 4])",
            "@js(instance = Square[color = \"red\"])",
            "@js(instance = Red)",
            "@js(instance = [kind = \"ok\"])",
            "@js(instance = [kind = \"a\", done = false] | [kind = \"b\", done = false])",
            // Past four alternatives, only the single literals are read.
            "@js(instance = [c = true])",
            "@js(instance = Error[name = \"NotFound\"])",
            // Past four properties, a string is read before a boolean
            // before a number.
            "@js(instance = [type = \"consts\", on = true, A = 1, B = 2])",
        ]
    );
    assert_lines(&text, &["interface Plain {", "interface Dashed {"]);
}

#[test]
fn a_discriminated_union_is_tested_by_each_branch() {
    let text = ir(r#"
type Result = { ok: true; kind: "value"; value: string } | { ok: false; kind: "error"; error: string };
type Many = { t: "a" } | { t: "b" } | { t: "c" } | { t: "d" } | { t: "e" };
declare function f(): Result;
declare function g(): Many;
"#);
    assert_lines(
        &text,
        &["@js(instance = [ok = true, kind = \"value\"] | [ok = false, kind = \"error\"])"],
    );
    assert_eq!(text.matches("instance").count(), 1, "{text}");
}

#[test]
fn a_union_of_tested_interfaces_is_a_union_of_them() {
    let text = union_ir(
        r#"
interface Ok { kind: "ok"; }
interface Fail { kind: "fail"; }
declare function send(outcome: Ok | Fail): void;
declare function result(): Ok | Fail;
"#,
    );
    assert_lines(
        &text,
        &[
            "@js(instance = [kind = \"ok\"])",
            "@js(instance = [kind = \"fail\"])",
            "send(outcome: SendOutcome) throws;",
            "result(): ResultKind throws;",
        ],
    );
    for name in ["SendOutcome", "ResultKind"] {
        assert_eq!(enum_arms(&text, name), ["Ok(Ok);", "Fail(Fail);"], "{name}");
    }
}

#[test]
fn a_throws_arm_passes_its_class_the_properties_it_is_tested_by() {
    let text = ir(r#"
declare class DOMException extends Error {
  constructor(message?: string, name?: string);
  readonly name: string;
  readonly code: number;
}
declare class Coded extends Error {
  constructor(message?: string, options?: object, code?: number, cause?: Error);
  readonly code: number;
}
declare class Bare extends Error {
  constructor(message?: string);
}
interface AbortError extends DOMException { readonly name: "AbortError"; }
interface TimeoutError extends AbortError { readonly code: 23; }
interface Seven extends Coded { readonly code: 7; }
interface Tagged extends Bare { readonly tag: true; }
/** @throws {DOMException | TimeoutError | AbortError | Seven | Tagged} */
declare function f(): void;
"#);
    let arms = text
        .lines()
        .filter(|l| l.ends_with("(Str);"))
        .map(str::trim)
        .collect::<Vec<_>>();
    assert_eq!(
        arms,
        [
            // The class is the one the test reads first: `args` pass
            // the properties tested that its constructor takes by name.
            "@js(instance = TimeoutError, args = ($payload, \"AbortError\")) TimeoutError(Str);",
            "@js(instance = AbortError, args = ($payload, \"AbortError\")) AbortError(Str);",
            "@js(instance = DOMException) DOMException(Str);",
            "@js(instance = Seven, args = ($payload, undefined, 7)) Seven(Str);",
            "@js(instance = Tagged) Tagged(Str);",
        ]
    );
}

#[test]
fn an_exports_parameter_names_its_union_alias() {
    let text = ir_providing(
        UNION_DECLS,
        r#"
export declare function generic(x: Generic): void;
"#,
    );
    assert!(
        text.contains("\nexport generic(x: Generic) throws;"),
        "{text}"
    );
}

/// A `with` lib's union alias is a parameter's type as one build has it.
#[test]
fn a_with_libs_union_alias_is_taken_as_one_build_takes_it() {
    let decls = "declare class Blob {}
declare class Stream<T> {}
type Whole = Blob | string;
type Generic = Stream<string> | string;
declare class Sink { write(x: Whole): void; send(x: Generic): void; }
";
    let uses = "declare function whole(x: Whole): void;
declare function nullable(x: Whole | null): void;
declare function generic(x: Generic): void;
declare function beside(x: Whole | Sink): void;
declare function expanded(x: Generic | Blob): void;
interface Bag { whole: Whole; generic: Generic; }
";
    let single = ir(&format!("{decls}{uses}"));
    let (module, gctx) = crate::parse_source(decls, None).unwrap();
    let opts = Options {
        lib: Some(LibOptions {
            name: "l".to_string(),
            roots: ["Blob", "Stream", "Sink"].map(String::from).to_vec(),
        }),
        ..Options::default()
    };
    let lib = lower_with(&module, &gctx, &opts);
    assert_lines(&printed(&lib), &["enum Whole {", "enum Generic {"]);
    let (module, gctx) = crate::parse_source(uses, None).unwrap();
    let opts = Options {
        with: vec![lib.ir],
        ..Options::default()
    };
    let split = ts_gen_abi::text::print(&lower_with(&module, &gctx, &opts).ir);
    for text in [single, split] {
        assert_lines(
            &text,
            &[
                "whole(x: Whole) throws;",
                "nullable(x: Whole!) throws;",
                "generic(x: Generic) throws;",
                "beside(x: BesideX) throws;",
                "expanded(x: ExpandedX) throws;",
                "  set whole(value: Whole);",
                "  set generic(value: Generic);",
            ],
        );
    }
}

/// A `with` lib's typed-array alias is written as one build writes it,
/// whether the lib reads the alias or only writes it.
#[test]
fn a_with_libs_typed_array_alias_is_written_as_one_build_writes_it() {
    let uses = "declare function plain(v: Float32List): void;
declare function nullable(v: Float32List | null): void;
declare function optional(v?: Float32List): void;
declare function beside(v: Float32List | Date): void;
declare function outer(v: Outer): void;
declare function whole(v: Views): void;
declare function mode(v: Mode): void;
declare function read(): Float32List;
interface Bag { field: Float32List; maybe?: Float32List; set only(v: Float32List); }
";
    // The uses' members, the same lines in either build.
    let members = |text: &str| {
        let from = text.find("plain(").unwrap();
        let to = from + text[from..].find("\n}\n").unwrap();
        text[from..to].to_string()
    };
    for sink in [
        "write(v: Float32List): void; all(v: Outer): void; views(v: Views): void; mode(v: Mode): void;",
        "read(): Float32List; all(): Outer; views(v: Views): void; mode(): Mode;",
    ] {
        let decls = format!(
            "type Float32List = Float32Array | number[];
type Outer = Float32List | string;
type Views = Int32Array | Uint32Array;
type Mode = Float32Array | number[] | \"auto\";
declare class Sink {{ {sink} }}
"
        );
        let single = ir(&format!("{decls}{uses}"));
        let (module, gctx) = crate::parse_source(&decls, None).unwrap();
        let opts = Options {
            lib: Some(LibOptions {
                name: "l".to_string(),
                roots: vec!["Sink".to_string()],
            }),
            ..Options::default()
        };
        let lib = lower_with(&module, &gctx, &opts);
        assert_lines(
            &printed(&lib),
            &["enum Float32List {", "enum Outer {"],
        );
        let (module, gctx) = crate::parse_source(uses, None).unwrap();
        let opts = Options {
            with: vec![lib.ir],
            ..Options::default()
        };
        let split = ts_gen_abi::text::print(&lower_with(&module, &gctx, &opts).ir);
        assert_eq!(members(&single), members(&split), "{sink}");
        assert_lines(
            &split,
            &[
                "with l;",
                "plain(v: Float32List) throws;",
                "nullable(v: Float32List!) throws;",
                "outer(v: Outer) throws;",
                "whole(v: Views) throws;",
                "mode(v: Mode) throws;",
                "read(): Float32List throws;",
                "  get field(): Float32List;",
                "  set field(value: Float32List);",
                "  set maybe(value: Float32List);",
                "  set only(value: Float32List);",
            ],
        );
    }
}

#[test]
fn a_value_named_as_a_type_takes_its_lower_camel_name() {
    let text = ir("
interface Cloudflare { version: string; }
declare const Cloudflare: Cloudflare;
interface URL { href: string; }
declare const URL: URL;
interface Make { made: boolean; }
declare function Make(n: number): Make;
type Filter = ((n: number) => number) | { accept(n: number): number };
declare var Filter: { readonly SKIP: string };
declare function walk(filter: Filter): void;
");
    assert_lines(
        &text,
        &[
            "interface Cloudflare {",
            "@js(name = \"Cloudflare\")",
            "get cloudflare(): Cloudflare;",
            "@js(name = \"URL\")",
            "get url(): URL;",
            "@js(name = \"Make\")",
            "make(n: f64): Make throws;",
            "enum Filter {",
            "@js(name = \"Filter\")",
            "get filter(): Filter2;",
            "@js(name = \"Filter\")",
            "set filter(value: Filter2);",
        ],
    );
    for value in ["get Cloudflare(", "get URL(", "Make(", "get Filter("] {
        assert!(!text.lines().any(|l| l.starts_with(value)), "{text}");
    }
}

#[test]
fn a_renamed_value_is_numbered_past_a_taken_name() {
    let text = ir("
interface Env { name: string; }
declare const Env: Env;
declare const env: string;
interface Ctx { id: number; }
interface ctx { id: number; }
declare const Ctx: Ctx;
interface lower { id: number; }
declare const lower: lower;
interface Api { id: number; }
declare const Api: Api;
declare namespace api { function call(): void; }
");
    assert_lines(
        &text,
        &[
            "get env(): str;",
            "@js(name = \"Env\")",
            "get env2(): Env;",
            "@js(name = \"Ctx\")",
            "get ctx2(): Ctx;",
            "@js(name = \"lower\")",
            "get lower2(): lower;",
            "@js(name = \"Api\")",
            "get api2(): Api;",
            "namespace api {",
        ],
    );
}

#[test]
fn a_getter_and_setter_of_one_value_take_one_name() {
    let text = ir("
interface Config { depth: number; }
declare var Config: Config;
");
    let at = text.find("@js(name = \"Config\")").expect(&text);
    assert!(
        text[at..].starts_with(
            "@js(name = \"Config\")\nget config(): Config;\n@js(name = \"Config\")\nset config(value: Config);\n"
        ),
        "{text}"
    );
}

#[test]
fn a_value_is_renamed_in_the_scope_that_declares_its_type() {
    let text = ir("
declare namespace shapes {
  interface Thing { id: number; }
  const Thing: Thing;
  const Other: Thing;
}
declare const Thing: string;
declare module \"m\" {
  export interface Item { id: number; }
  export const Item: Item;
}
interface Space { id: number; }
declare namespace Space { function make(): Space; }
");
    assert_lines(
        &text,
        &[
            "  @js(name = \"Thing\")",
            "  get thing(): Thing;",
            "  get Other(): Thing;",
            "get Thing(): str;",
            "  @js(name = \"Item\")",
            "  get item(): Item;",
            "  export { Item };",
            "interface Space {",
            "namespace Space {",
            "  make(): Space throws;",
        ],
    );
}

#[test]
fn a_provided_value_named_as_a_type_takes_its_lower_camel_name() {
    let text = ir_providing(
        "
interface Reply { text: string; }
declare const Counter: number;
",
        "
export declare function Reply(text: string): Reply;
export declare class Counter { constructor(); }
export declare const api: { Reply(text: string): Reply };
",
    );
    assert_lines(
        &text,
        &[
            "@js(name = \"Reply\")",
            "export reply(text: str): Reply throws;",
            "  Reply(text: str): Reply throws;",
            "@js(name = \"Counter\")",
            "get counter(): f64;",
            "export class Counter {",
        ],
    );
}

#[test]
fn every_alias_is_declared() {
    let text = ir(r#"
type Id = string;
type Pair<A, B = string> = [A, B];
declare class Point { x: number; }
type Origin = Point;
interface Box<T> { value: T; }
type Ids = Box<Id>;
declare namespace Geo {
  type Path = Point[];
  function path(): Path;
}
declare function list(): Id[];
"#);
    for decl in [
        "\ntype Id = str;\n",
        "\ntype Pair<A, B = str> = (A, B);\n",
        "\ntype Origin = Point;\n",
        "\ntype Ids = Box<Str>;\n",
        "\n  type Path = arr<Point>;\n",
    ] {
        assert!(text.contains(decl), "{decl:?} is missing from\n{text}");
    }
    // A use reads through the alias, as before.
    assert!(text.contains("list(): arr<str> throws;"), "{text}");
    assert!(text.contains("path(): arr<Point> throws;"), "{text}");
}

#[test]
fn a_path_is_rooted_past_a_declared_alias_alone() {
    let text = ir(r#"
declare class Point { x: number; }
declare class Size { w: number; }
declare class Color { c: number; }
type Origin = Point;
type Extent = Size;
type Paint = Color;
declare namespace Geo {
  type Point = [number, number];
  // It isn't declared, so it doesn't shadow the class.
  type Size<T> = T extends string ? number : boolean;
  type Color = string | number;
  function origin(): Origin;
  function extent(): Extent;
  function paint(): Paint;
}
"#);
    assert!(text.contains("\n  type Point = (f64, f64);\n"), "{text}");
    assert!(text.contains("origin(): .Point throws;"), "{text}");
    assert!(text.contains("extent(): Size throws;"), "{text}");
    assert!(text.contains("\n  enum Color {\n"), "{text}");
    assert!(text.contains("paint(): .Color throws;"), "{text}");
}

#[test]
fn a_global_is_rooted_past_an_alias_of_its_name() {
    let text = ir(r#"
type Dict = Record<string, number>;
type Counts = Record<number, number>;
declare namespace Scoped {
  type Record = boolean;
  type NumberRecord = boolean;
  function dict(): Dict;
  function counts(): Counts;
}
declare module "m" {
  export type Record<T> = T[];
  export function dict(): Dict;
}
"#);
    assert_eq!(
        text.matches("dict(): .Record<F64> throws;").count(),
        2,
        "{text}"
    );
    assert!(
        text.contains("counts(): .NumberRecord<F64> throws;"),
        "{text}"
    );
    assert!(text.contains("\n  type Record<T> = arr<T>;\n"), "{text}");
}

#[test]
fn a_provided_class_is_rooted_past_an_alias_of_its_name() {
    let (module, mut gctx) = crate::parse_source(
        r#"
type Shared = Registry;
declare namespace Scoped {
  type Registry = string;
  function shared(): Shared;
}
"#,
        None,
    )
    .unwrap();
    let side = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/side/export-class.d.ts"
    );
    let mut provides = crate::provides::resolve(side, &module, &mut gctx).unwrap();
    provides.fns.clear();
    provides.classes.retain(|c| c.decl.name == "Registry");
    let opts = Options {
        provides,
        ..Options::default()
    };
    let text = printed(&lower_with(&module, &gctx, &opts));
    assert!(text.contains("shared(): .Registry throws;"), "{text}");
    assert!(text.contains("\n  type Registry = str;\n"), "{text}");
}

/// An alias, and a namespace of aliases alone, are type exports: the
/// function of the alias's name that isn't lowered exports no value.
#[test]
fn an_alias_is_exported_as_a_type() {
    let text = ir(r#"
declare module "m" {
  export namespace Types { type Id = string; }
  export function Dropped(x: never): void;
  export type Dropped = number;
  export function kept(): Types.Id;
}
"#);
    assert!(text.contains("\n    type Id = str;\n"), "{text}");
    assert!(text.contains("\n  type Dropped = f64;\n"), "{text}");
    assert!(text.contains("export { kept, Types, Dropped };"), "{text}");
}

#[test]
fn function_aliases_naming_each_other_are_declared_together() {
    // `Ping` would add the lib's `Map`, so `Pong`, which names it, has no
    // declaration either, whichever is written first.
    for src in [
        "type Ping = (pong: Pong, seen: Map<string, string>) => void;
         type Pong = (ping: Ping) => void;",
        "type Pong = (ping: Ping) => void;
         type Ping = (pong: Pong, seen: Map<string, string>) => void;",
    ] {
        let text = ir(src);
        assert!(!text.contains("type "), "{text}");
        let text = ir(&format!(
            "{src} declare function seen(): Map<string, string>;"
        ));
        assert!(
            text.contains("type Ping = fn(Pong, Map<Str, Str>);"),
            "{text}"
        );
        assert!(text.contains("type Pong = fn(Ping);"), "{text}");
    }
}

#[test]
fn a_value_naming_its_aliass_class_is_dropped() {
    let lowered = {
        let (module, gctx) = crate::parse_source(
            "
interface DOMMatrix { a: number; }
declare var DOMMatrix: { prototype: DOMMatrix; new(): DOMMatrix };
declare class Rect { constructor(); }
type SVGMatrix = DOMMatrix;
declare var SVGMatrix: typeof DOMMatrix;
declare namespace svg {
  type Box = Rect;
  const Box: typeof Rect;
}
type Other = DOMMatrix;
declare var Other: typeof Rect;
type Proto = DOMMatrix;
declare const Proto: { prototype: DOMMatrix };
type Listed = DOMMatrix[];
declare var Listed: typeof DOMMatrix;
declare var Lone: typeof DOMMatrix;
",
            None,
        )
        .unwrap();
        lower(&module, &gctx)
    };
    let text = printed(&lowered);
    assert_lines(
        &text,
        &[
            "type SVGMatrix = DOMMatrix;",
            "  type Box = Rect;",
            "type Other = DOMMatrix;",
            "@js(name = \"Other\")",
            "get other(): Any;",
            "set other(value: Any);",
            "get proto(): Proto2;",
            "type Listed = arr<DOMMatrix>;",
            "get listed(): Any;",
            "get Lone(): Any;",
        ],
    );
    for value in ["SVGMatrix(", "svgMatrix(", "Box(", "box("] {
        assert!(!text.contains(value), "`{value}` in\n{text}");
    }
    let dropped: Vec<(String, Option<&str>)> = lowered
        .unlowered
        .iter()
        .map(|u| (u.owner.path.join("."), u.name.as_deref()))
        .collect();
    assert_eq!(
        dropped,
        [
            (String::new(), Some("SVGMatrix")),
            ("svg".to_string(), Some("Box"))
        ]
    );
    let typeofs = |name: &str| {
        let at = format!("`{name}`: `typeof query` has no IR type");
        lowered.diagnostics.iter().any(|d| d.starts_with(&at))
    };
    assert!(
        typeofs("Lone") && !typeofs("SVGMatrix"),
        "{:#?}",
        lowered.diagnostics
    );
}

#[test]
fn a_value_keeps_its_accessors_where_its_alias_is_left_out() {
    // The lib's `Blob` has the alias's name, so there is no alias to
    // stand for the value.
    let (module, gctx) = crate::parse_source("declare class Blob { size: number; }", None).unwrap();
    let opts = Options {
        lib: Some(LibOptions {
            name: "l".to_string(),
            roots: vec!["Blob".to_string()],
        }),
        ..Options::default()
    };
    let lib = lower_with(&module, &gctx, &opts);
    let (module, gctx) = crate::parse_source(
        "
declare class Mine { constructor(); }
type Blob = Mine;
declare var Blob: typeof Mine;
",
        None,
    )
    .unwrap();
    let opts = Options {
        with: vec![lib.ir],
        ..Options::default()
    };
    let lowered = lower_with(&module, &gctx, &opts);
    let text = ts_gen_abi::text::print(&lowered.ir);
    assert!(!text.contains("type Blob"), "{text}");
    assert_lines(&text, &["get Blob(): Any;", "set Blob(value: Any);"]);
    assert!(lowered.unlowered.is_empty(), "{:?}", lowered.unlowered);
}

/// The types `text` declares that `src` doesn't, and that nothing else of
/// `text` names.
fn unnamed(text: &str, src: &str) -> Vec<String> {
    fn words(s: &str) -> Vec<&str> {
        s.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .filter(|w| !w.is_empty())
            .collect()
    }
    let (named, source) = (words(text), words(src));
    let sources = |n: &str| {
        source.windows(2).any(|w| {
            w[1] == n && matches!(w[0], "class" | "interface" | "type" | "enum" | "namespace")
        })
    };
    let declared = text.lines().filter_map(|l| match words(l).as_slice() {
        ["enum" | "class" | "interface", name, ..] => Some(*name),
        _ => None,
    });
    declared
        .filter(|n| !sources(n) && named.iter().filter(|w| w == &n).count() == 1)
        .map(String::from)
        .collect()
}

/// The enums `text` declares.
fn enums(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|l| l.trim_start().strip_prefix("enum "))
        .filter_map(|l| l.split(' ').next())
        .collect()
}

#[test]
fn a_lookup_states_the_class_its_values_extend() {
    let src = "declare class HTMLElement {}
declare class HTMLAnchorElement extends HTMLElement {}
declare class HTMLDivElement extends HTMLElement {}
declare class Event {}
declare class CloseEvent extends Event {}
declare class MessageEvent extends Event {}
interface HTMLElementTagNameMap { a: HTMLAnchorElement; div: HTMLDivElement; }
interface WebSocketEventMap { close: CloseEvent; error: Event; message: MessageEvent; open: Event; }
interface Document {
  createElement<K extends keyof HTMLElementTagNameMap>(tagName: K): HTMLElementTagNameMap[K];
}
interface WebSocket {
  addEventListener<K extends keyof WebSocketEventMap>(type: K, listener: (this: WebSocket, ev: WebSocketEventMap[K]) => any): void;
}";
    let text = ir(src);
    assert_lines(
        &text,
        &[
            "  createElement<K in keyof HTMLElementTagNameMap>(tagName: K): HTMLElementTagNameMap[K] = HTMLElement throws;",
            "  addEventListener<K in keyof WebSocketEventMap>(type: K, listener: fn(WebSocketEventMap[K] = Event) -> Any) throws;",
        ],
    );
    assert_eq!(enums(&text), [""; 0], "{text}");
}

/// What a lookup by a key left open reads as: the one type its
/// properties are, an open map's value, any value for no property, and
/// otherwise the enum of them, named for the map and declared beside it.
#[test]
fn a_lookup_states_what_its_properties_are() {
    let text = ir(r#"
declare class Signal {}
declare class Halt {}
interface Same { a: Signal; b: Signal }
interface Open { [key: string]: Halt }
interface None {}
interface SignalMap { abort: Signal; halt: Halt; later?: Signal | null; label: "a" | "b" }
declare function same<K extends keyof Same>(k: K): Same[K];
declare function open<K extends keyof Open>(k: K): Open[K];
declare function none<K extends keyof None>(k: K): None[K];
declare function on<K extends keyof SignalMap>(k: K, handler: (v: SignalMap[K]) => void): SignalMap[K];
declare namespace inner {
  function again<K extends keyof SignalMap>(k: K): SignalMap[K];
}"#);
    assert_lines(
        &text,
        &[
            "same<K in keyof Same>(k: K): Same[K] = Signal throws;",
            "open<K in keyof Open>(k: K): Open[K] = Halt throws;",
            "none<K in keyof None>(k: K): None[K] = Any throws;",
            "on<K in keyof SignalMap>(k: K, handler: fn(SignalMap[K] = SignalMapKind?)): SignalMap[K] = SignalMapKind? throws;",
            "  again<K in keyof SignalMap>(k: K): SignalMap[K] = .SignalMapKind? throws;",
        ],
    );
    assert_eq!(
        enum_arms(&text, "SignalMapKind"),
        [
            "Signal(Signal);",
            "Halt(Halt);",
            "SignalMapLabel(SignalMapLabel);"
        ]
    );
    assert_eq!(enums(&text), ["SignalMapLabel", "SignalMapKind"], "{text}");
}

/// An interface that extends a class is told from it by the required
/// properties it adds, each tested for being there in any object, so a
/// union of the two reads both: the interface's arm first, however it's
/// written.
#[test]
fn an_interface_is_told_from_its_class_by_what_it_adds() {
    let src = r#"
declare abstract class R2Object { readonly key: string; size: number; }
interface R2ObjectBody extends R2Object {
  readonly body: string;
  readonly key: string;
  readonly bodyUsed: boolean;
  etag?: string;
  range: string | undefined;
  uploaded: Date | null;
  "x-custom": string;
  text(): Promise<string>;
}
interface Wide extends R2Object { a: string; b: string; c: string; d: string; e: string }
type Maybe<T> = T | undefined;
type Etag = Maybe<string>;
type Name = string;
interface Loose<T, K extends string> extends R2Object {
  any: any;
  unknown: unknown;
  held: T;
  etag: Etag;
  both: Etag & Name;
  named: Name;
  keyed: K;
  cond: T extends string ? string : undefined;
  query: typeof R2Object;
}
interface CodedError extends Error { name: string; message: string; code: number }
interface Named { name: string }
interface Nick extends Named { nick: string }
declare class R2Bucket {
  get(key: string): Promise<R2ObjectBody | R2Object | null>;
  put(value: R2ObjectBody | R2Object): void;
  head(key: string): R2Object | R2ObjectBody | string;
}"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower_with(&module, &gctx, &Options::default());
    let text = printed(&lowered);
    // Not what the class declares, what may be absent or empty, a name
    // that is no identifier, or a method.
    assert_lines(
        &text,
        &[
            "@js(instance = [body, bodyUsed])",
            // Four are read, as of literals.
            "@js(instance = [a, b, c, d])",
            // What may hold `null` or `undefined` isn't required: `any`,
            // `unknown`, a type parameter, an alias of such a type, and a
            // type that isn't evaluated, which reads as `any`.
            "@js(instance = [named, keyed])",
            // A standard error's own aren't added.
            "@js(instance = [code])",
            // One that extends nothing is any object, and one that
            // extends it is told from it the same way.
            "interface Named {",
            "@js(instance = [nick])",
        ],
    );
    assert!(!text.contains("instance = Named"), "{text}");
    // Each of its values is the class's, so its arm is listed first.
    assert!(
        text.contains(
            "enum R2BucketGetResult {\n  R2ObjectBody(R2ObjectBody);\n  R2Object(R2Object);\n}"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "enum R2BucketHeadResult {\n  R2ObjectBody(R2ObjectBody);\n  R2Object(R2Object);\n  Str(str);\n}"
        ),
        "{text}"
    );
    let warnings: Vec<String> = lowered.diagnostics.iter().map(|d| d.to_string()).collect();
    assert!(
        !warnings.iter().any(|w| w.contains("told apart")),
        "{warnings:#?}"
    );
}

/// Through the interfaces between: one that adds nothing has no test of
/// its own, and one that extends it is still told from the class.
#[test]
fn an_interface_is_told_from_the_class_an_interface_it_extends_does() {
    let src = r#"
declare class Shape { readonly sides: number; }
interface Solid extends Shape {}
interface Cube extends Solid { readonly volume: number }
interface Box extends Cube { readonly lid: boolean }
interface Crate extends Box {}
declare namespace shop {
  interface Carton extends Solid { readonly flaps: number }
}
declare function pick(): Shape | Cube | Box | shop.Carton | Crate;"#;
    let text = ir(src);
    assert_lines(
        &text,
        &[
            "interface Solid extends Shape {}",
            "@js(instance = [volume])",
            // An interface with a test is the parent it's tested as.
            "@js(instance = Cube[lid])",
            "@js(instance = Box)",
            "  @js(instance = [flaps])",
        ],
    );
    assert!(
        text.contains(
            "enum PickResult {\n  Box(Box);\n  Crate(Crate);\n  Cube(Cube);\n  Carton(shop.Carton);\n  Shape(Shape);\n}"
        ),
        "{text}"
    );
    // One that adds nothing to an interface with a test has that test.
    let lowered = {
        let (module, gctx) = crate::parse_source(src, None).unwrap();
        lower_with(&module, &gctx, &Options::default())
    };
    let warnings: Vec<String> = lowered.diagnostics.iter().map(|d| d.to_string()).collect();
    assert_eq!(
        warnings,
        ["`pick()`: the result reads `Shape | Cube | Box | shop.Carton | Crate`, whose arms `Box` and `Crate` can't be told apart (`[volume, lid]`): each reads as `Box`"]
    );
}

/// The properties an interface adds are ones an object of another class
/// may have too, so its arm follows that class's, an array's and a
/// function's, however the union is written: a `Response` has a `body`.
#[test]
fn an_interface_told_by_what_it_adds_follows_the_arms_of_other_classes() {
    let src = r#"
declare class Base { readonly key: string; }
declare class Response { readonly body: string; readonly bodyUsed: boolean; }
interface Body extends Base { readonly body: string; readonly bodyUsed: boolean; }
interface Named extends Base { name: string; length: number; }
interface Later extends Base { then: number; }
interface Sized extends Base { byteLength: number; }
declare function a(): Body | Response;
declare function b(): Response | Body;
declare function c(): Named | (() => void);
declare function d(): Named | string[];
declare function e(): Later | Promise<string>;
declare function f(): Sized | Uint8Array;
declare function g(): Sized | ArrayBuffer | Base;
declare function h(): Body | Response | Base | string;"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower_with(&module, &gctx, &Options::default());
    let text = printed(&lowered);
    for (name, arms) in [
        ("A", "Response(Response);\n  Body(Body);"),
        ("B", "Response(Response);\n  Body(Body);"),
        ("C", "Fn(fn());\n  Named(Named);"),
        ("D", "StrArray(arr<str>);\n  Named(Named);"),
        ("E", "Future(future<str>);\n  Later(Later);"),
        ("F", "Uint8Array(Uint8Array);\n  Sized(Sized);"),
        // Still ahead of the class its own values are of.
        (
            "G",
            "ArrayBuffer(ArrayBuffer);\n  Sized(Sized);\n  Base(Base);",
        ),
        (
            "H",
            "Response(Response);\n  Body(Body);\n  Base(Base);\n  Str(str);",
        ),
    ] {
        let decl = format!("enum {name}Result {{\n  {arms}\n}}");
        assert!(text.contains(&decl), "no `{decl}` in\n{text}");
    }
    let warnings: Vec<String> = lowered.diagnostics.iter().map(|d| d.to_string()).collect();
    assert!(
        !warnings.iter().any(|w| w.contains("told apart")),
        "{warnings:#?}"
    );
}

/// An interface that extends a class and an interface with a test has
/// that interface's test, wherever the class is written in `extends`:
/// what extends it names it, and it is one with a test to name.
#[test]
fn an_interface_over_a_class_and_a_tested_interface_has_the_test_of_the_interface() {
    let src = r#"
declare class Base { readonly key: string; }
interface Tagged { readonly kind: "ok"; }
interface Combo extends Base, Tagged {}
interface ComboChild extends Combo {}
interface Other extends Tagged, Base {}
interface OtherChild extends Other {}
interface Adds extends Base, Tagged { readonly extra: number; }
interface AddsChild extends Adds { readonly more: number; }
interface Lit extends Base, Tagged { readonly sort: "lit"; }
declare function combo(): Combo | Base;
declare function child(): Base | ComboChild;
declare function adds(): Tagged | AddsChild | Adds;"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower_with(&module, &gctx, &Options::default());
    let text = printed(&lowered);
    for decl in [
        "@js(instance = Tagged)\ninterface Combo extends Base, Tagged {}",
        "@js(instance = Combo)\ninterface ComboChild extends Combo {}",
        "@js(instance = Tagged)\ninterface Other extends Tagged, Base {}",
        "@js(instance = Other)\ninterface OtherChild extends Other {}",
        "@js(instance = Tagged[extra])\ninterface Adds extends Base, Tagged {",
        "@js(instance = Adds[more])\ninterface AddsChild extends Adds {",
        // A literal makes it an instance of the class, as it was.
        "@js(instance = Base[sort = \"lit\"])\ninterface Lit extends Base, Tagged {",
        "enum ComboResult {\n  Combo(Combo);\n  Base(Base);\n}",
        "enum ChildResult {\n  ComboChild(ComboChild);\n  Base(Base);\n}",
        "enum AddsResult {\n  AddsChild(AddsChild);\n  Adds(Adds);\n  Tagged(Tagged);\n}",
    ] {
        assert!(text.contains(decl), "no `{decl}` in\n{text}");
    }
    let warnings: Vec<String> = lowered.diagnostics.iter().map(|d| d.to_string()).collect();
    let of_arms = |w: &&String| w.contains("told apart") || w.contains("reads as `");
    assert_eq!(warnings.iter().filter(of_arms).count(), 0, "{warnings:#?}");
}

/// An error arm is constructed with the arguments of a class its
/// interface's test names. An interface told by what it adds names no
/// class, so one that extends it is constructed with the message alone.
#[test]
fn an_error_told_through_an_interface_that_names_no_class_takes_the_message_alone() {
    let src = r#"
declare class CustomError extends Error {
  constructor(message: string, name?: string);
  readonly name: string;
}
interface SubErr extends CustomError { readonly code: number; }
interface Denied extends SubErr { readonly name: "Denied"; }
interface Direct extends CustomError { readonly name: "Direct"; }
interface Mid extends Direct {}
/** @throws {Denied} */
declare function a(): void;
/** @throws {Direct} */
declare function b(): void;
/** @throws {Mid} */
declare function c(): void;"#;
    assert_lines(
        &ir(src),
        &[
            "@js(instance = [code])",
            "@js(instance = SubErr[name = \"Denied\"])",
            "  @js(instance = Denied) Denied(Str);",
            "  @js(instance = Direct, args = ($payload, \"Direct\")) Direct(Str);",
            "  @js(instance = Mid, args = ($payload, \"Direct\")) Mid(Str);",
        ],
    );
}

/// An interface told by a literal is listed ahead of a class its values
/// are of, which its test doesn't name: one it extends through an
/// interface with no test, or through one told by what it adds. Beside
/// another class it stays where it's written.
#[test]
fn an_interface_told_by_a_literal_is_read_ahead_of_the_class_it_extends() {
    let src = r#"
declare class Base { readonly key: string; }
declare class Response { readonly ok: boolean; }
interface Mid extends Base {}
interface Far extends Mid { readonly kind: "far"; }
interface StreamError extends Error { readonly code: number; readonly statusCode: number; }
interface InternalError extends StreamError { name: "InternalError"; }
declare function a(): Base | Far;
declare function b(): Error | InternalError;
declare function c(): InternalError | Response;
declare function d(): Response | InternalError;"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower_with(&module, &gctx, &Options::default());
    let text = printed(&lowered);
    for (name, arms) in [
        ("A", "Far(Far);\n  Base(Base);"),
        ("B", "InternalError(InternalError);\n  Error(Error);"),
        ("C", "InternalError(InternalError);\n  Response(Response);"),
        ("D", "Response(Response);\n  InternalError(InternalError);"),
    ] {
        let decl = format!("enum {name}Result {{\n  {arms}\n}}");
        assert!(text.contains(&decl), "no `{decl}` in\n{text}");
    }
    let warnings: Vec<String> = lowered.diagnostics.iter().map(|d| d.to_string()).collect();
    let of_arms = |w: &&String| w.contains("told apart") || w.contains("reads as `");
    assert_eq!(warnings.iter().filter(of_arms).count(), 0, "{warnings:#?}");
}

/// An interface that extends one with no test, which is any object, is
/// told from it by the required properties it adds, as it is from a
/// class: its arm is listed first, however the union is written, and
/// the two are read. One that adds none can't be, and is warned of.
#[test]
fn an_interface_is_told_from_an_interface_it_extends_by_what_it_adds() {
    let src = r#"
interface A { readonly key: string; }
interface B extends A { readonly body: string; note?: string; }
interface C extends B { readonly lid: boolean; }
interface Same extends A { readonly key: string; note?: string; text(): string; }
declare namespace lib { interface Base { id: number } }
interface Far extends lib.Base { far: number; id: number }
declare function ba(): B | A;
declare function ab(): A | B | null;
declare function cba(): A | B | C;
declare function same(): Same | A;
declare function put(value: B | A): void;"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower_with(&module, &gctx, &Options::default());
    let text = printed(&lowered);
    assert_lines(
        &text,
        &[
            "interface A {",
            "@js(instance = [body])",
            // An interface with a test is named by the one that adds to it.
            "@js(instance = B[lid])",
            "interface Same extends A {",
            "@js(instance = [far])",
        ],
    );
    for (name, arms) in [
        ("Ba", "B(B);\n  A(A);"),
        ("Ab", "B(B);\n  A(A);"),
        ("Cba", "C(C);\n  B(B);\n  A(A);"),
        ("Same", "Same(Same);\n  A(A);"),
    ] {
        let decl = format!("enum {name}Result {{\n  {arms}\n}}");
        assert!(text.contains(&decl), "no `{decl}` in\n{text}");
    }
    let warnings: Vec<String> = lowered.diagnostics.iter().map(|d| d.to_string()).collect();
    let told: Vec<&String> = warnings
        .iter()
        .filter(|w| w.contains("told apart"))
        .collect();
    assert_eq!(
        told,
        ["`same()`: the result reads `Same | A`, whose arms `Same` and `A` can't be told apart (an object): each reads as `Same`"]
    );
}

/// An interface told by a literal among several is listed after one told
/// by one of them alone, which takes its values of that literal: a read
/// is warned of the alternative that is never read as the arm it's for.
#[test]
fn an_alternative_an_earlier_arm_takes_is_warned_of() {
    let src = r#"
interface ResponseInputItemMessage { role: "user" | "assistant"; content: string; }
interface EasyInputMessage { role: "user"; content: string; }
interface Base { readonly key: string; }
interface Body extends Base { readonly body: string; }
declare class Shape { readonly sides: number; }
interface Solid extends Shape { readonly volume: number; }
interface Wide extends Base { readonly x: number; }
interface Narrow extends Base { readonly x: number; readonly y: number; }
declare function send(item: ResponseInputItemMessage | EasyInputMessage): void;
declare function read(): ResponseInputItemMessage | EasyInputMessage;
declare function list(): Promise<Array<EasyInputMessage | ResponseInputItemMessage> | null>;
declare function body(): Body | Base;
declare function solid(): Shape | Solid;
declare function narrow(): Wide | Narrow;
declare function beside(): Body | Wide;"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower_with(&module, &gctx, &Options::default());
    let text = printed(&lowered);
    assert!(
        text.contains(
            "enum ReadResult {\n  EasyInputMessage(EasyInputMessage);\n  ResponseInputItemMessage(ResponseInputItemMessage);\n}"
        ),
        "{text}"
    );
    let warnings: Vec<String> = lowered.diagnostics.iter().map(|d| d.to_string()).collect();
    // A read alone, through a promise and an array too, and not an
    // interface ahead of what it extends, nor a narrower test ahead of a
    // wider one, nor tests that share no value.
    assert_eq!(
        warnings,
        [
            "`read()`: the result reads `ResponseInputItemMessage | EasyInputMessage`, whose arm `ResponseInputItemMessage` reads as `EasyInputMessage` where its `role` is \"user\"",
            "`list()`: the result reads `EasyInputMessage | ResponseInputItemMessage`, whose arm `ResponseInputItemMessage` reads as `EasyInputMessage` where its `role` is \"user\"",
        ]
    );
}

/// The IR of `src` and the warnings of arms a read can't tell apart.
fn arms_ir(src: &str) -> (String, Vec<String>) {
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower_with(&module, &gctx, &Options::default());
    let text = printed(&lowered);
    let of_arms = |w: &String| w.contains("told apart") || w.contains("whose arm ");
    let warnings = lowered.diagnostics.iter().map(|d| d.to_string());
    (text, warnings.filter(of_arms).collect())
}

/// The arms of the enum `name` in `text`, each as its line.
#[track_caller]
fn arms_of<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let head = format!("enum {name} {{\n");
    let Some(at) = text.find(&head) else {
        panic!("no `enum {name}` in\n{text}")
    };
    let body = text[at + head.len()..].lines().map(str::trim);
    body.take_while(|l| *l != "}").collect()
}

/// The pair workers-types declares: every role of the narrower message
/// is one of the wider's, so its arm, listed first, would take the
/// wider's messages of those roles. It requires its content to be a
/// list, which the wider doesn't, so in the enum its arm is tested for
/// that too, and a message with a string for content is the wider's.
#[test]
fn an_arm_is_told_from_a_later_one_by_the_kind_of_a_property() {
    let src = r#"
type ResponseInputMessageContentList = Array<{ text: string }>;
interface EasyInputMessage {
  content: string | ResponseInputMessageContentList;
  role: "user" | "assistant" | "system" | "developer";
  type?: "message";
}
interface ResponseInputItemMessage {
  content: ResponseInputMessageContentList;
  role: "user" | "system" | "developer";
  status?: "in_progress" | "completed";
  type?: "message";
}
interface ResponseOutputMessage { id: string; type: "output"; }
type ResponseInputItem = EasyInputMessage | ResponseInputItemMessage | ResponseOutputMessage;
declare function read(): ResponseInputItem;
declare function other(): ResponseInputItemMessage | EasyInputMessage;
declare function send(item: ResponseInputItemMessage | EasyInputMessage): void;
declare function put(item: EasyInputMessage | ResponseInputItemMessage): void;
declare function list(): Promise<Array<EasyInputMessage | ResponseInputItemMessage> | null>;
declare function message(): ResponseInputItemMessage;"#;
    let (text, warnings) = arms_ir(src);
    let told = "@js(instance = ResponseInputItemMessage[content: arr]) ResponseInputItemMessage(ResponseInputItemMessage);";
    let wider = "EasyInputMessage(EasyInputMessage);";
    assert_eq!(
        arms_of(&text, "ResponseInputItem"),
        [told, wider, "ResponseOutputMessage(ResponseOutputMessage);"]
    );
    // The same test wherever the union is written, in either order, and
    // where it is only written to.
    for name in ["OtherResult", "SendItem", "PutItem", "ListResult"] {
        assert_eq!(arms_of(&text, name), [told, wider], "{name}");
    }
    // The interface's own test is as it was: it is the arm's that asks
    // more, in the enums that hold both.
    assert_lines(
        &text,
        &[
            r#"@js(instance = [role = "user"] | [role = "system"] | [role = "developer"])"#,
            r#"@js(instance = [role = "user"] | [role = "assistant"] | [role = "system"] | [role = "developer"])"#,
            "message(): ResponseInputItemMessage throws;",
        ],
    );
    assert_eq!(warnings, [] as [&str; 0]);
}

/// The arm's test is the enum's alone to state, so the order its arms
/// were listed in before it is the order they are listed in with it.
#[test]
fn an_arm_told_by_a_kind_stays_where_it_is_listed() {
    let src = r#"
interface Wide { role: "user" | "assistant"; content: string | string[]; }
interface Narrow { role: "user"; content: string[]; }
interface Tagged { role: "user"; type: "tagged"; content: string; }
declare class Blob { readonly size: number; }
declare function a(): Wide | Narrow;
declare function b(): Wide | Blob | Narrow | Tagged | string;"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower_with(&module, &gctx, &Options::default());
    let text = printed(&lowered);
    let told = "@js(instance = Narrow[content: arr]) Narrow(Narrow);";
    assert_eq!(arms_of(&text, "AResult"), [told, "Wide(Wide);"]);
    // `Tagged` narrows `Narrow`'s own test and stays ahead of it, though
    // it doesn't narrow the arm's.
    assert_eq!(
        arms_of(&text, "BResult"),
        [
            "Tagged(Tagged);",
            told,
            "Wide(Wide);",
            "Blob(Blob);",
            "Str(str);"
        ]
    );
    let mut again = lowered.ir.clone();
    let warnings = super::order::arms(&mut again, &[]);
    assert_eq!(again, lowered.ir);
    assert_eq!(warnings, [] as [&str; 0]);
    // Nor is there more to tell on a second pass.
    super::refine::arms(&mut again, &[]);
    assert_eq!(again, lowered.ir);
}

/// What the later arm declares of the property decides: it tells the
/// two apart where the later may hold another kind of value there, or
/// none.
#[test]
fn a_property_tells_arms_apart_where_the_later_arm_may_hold_another_kind() {
    let narrow = r#"interface Narrow { role: "user"; content: string[]; }"#;
    let told = "@js(instance = Narrow[content: arr]) Narrow(Narrow);";
    for (wide, tells) in [
        // It declares no such property.
        ("", true),
        // Optional, nullable, or of another kind too.
        ("content?: string[];", true),
        ("content: string[] | null;", true),
        ("content: string[] | undefined;", true),
        ("content: string | string[];", true),
        ("content: string;", true),
        // Any value, as written or as a type that isn't evaluated reads.
        ("content: any;", true),
        ("content: unknown;", true),
        ("content: Blob extends string ? string[] : never;", true),
        // An array or a tuple of whatever element is the one kind.
        ("content: string[];", false),
        ("content: number[];", false),
        ("content: [string, number];", false),
        ("content: readonly string[];", false),
        ("content: List;", false),
        ("content: string[] | number[];", false),
        // An object may be an array.
        ("content: Blob;", false),
        ("content: { length: number };", false),
        // It declares it only as a method, which is no array.
        ("content(): string[];", true),
    ] {
        let src = format!(
            "{narrow}\ntype List = Array<string>;\ndeclare class Blob {{ readonly size: number; }}\n\
             interface Wide {{ role: \"user\" | \"assistant\"; {wide} }}\n\
             declare function read(): Wide | Narrow;"
        );
        let (text, mut warnings) = arms_ir(&src);
        warnings.retain(|w| w.starts_with("`read()`"));
        let arms = arms_of(&text, "ReadResult");
        match tells {
            true => {
                assert_eq!(arms, [told, "Wide(Wide);"], "{wide}");
                assert_eq!(warnings, [] as [&str; 0], "{wide}");
            }
            false => {
                assert_eq!(arms, ["Narrow(Narrow);", "Wide(Wide);"], "{wide}");
                assert_eq!(
                    warnings,
                    ["`read()`: the result reads `Wide | Narrow`, whose arm `Wide` reads as `Narrow` where its `role` is \"user\""],
                    "{wide}"
                );
            }
        }
    }
}

/// A class's instance may be an array, as a test takes it
/// (`instance::excludes`), and so may an interface's value, which is any
/// object: the IR names neither as extending `Array`. An arm isn't told
/// by its array from a later arm that holds one of those alone.
#[test]
fn an_array_isnt_told_from_an_object_that_may_be_one() {
    let told = "@js(instance = Narrow[content: arr]) Narrow(Narrow);";
    for (wide, tells) in [
        ("content: StringList;", false),
        ("content: MyArr;", false),
        ("content: TemplateStringsArray;", false),
        ("content: RegExpMatchArray;", false),
        ("content: MyArr | StringList;", false),
        ("content: Blob;", false),
        ("content: { length: number };", false),
        ("content: ArrayBuffer;", false),
        ("content: Uint8Array;", false),
        // A string is none, nor is a function or a promise.
        ("content: string | MyArr;", true),
        ("content: () => void;", true),
        ("content: Promise<string[]>;", true),
    ] {
        let src = format!(
            "interface StringList extends Array<string> {{ extra: number }}\n\
             declare class MyArr extends Array<string> {{}}\n\
             declare class Blob {{ readonly size: number; }}\n\
             interface Narrow {{ role: \"user\"; content: string[]; }}\n\
             interface Wide {{ role: \"user\" | \"assistant\"; {wide} }}\n\
             declare function read(): Wide | Narrow;"
        );
        let (text, mut warnings) = arms_ir(&src);
        warnings.retain(|w| w.starts_with("`read()`"));
        let arms = arms_of(&text, "ReadResult");
        match tells {
            true => {
                assert_eq!(arms, [told, "Wide(Wide);"], "{wide}");
                assert_eq!(warnings, [] as [&str; 0], "{wide}");
            }
            false => {
                assert_eq!(arms, ["Narrow(Narrow);", "Wide(Wide);"], "{wide}");
                assert_eq!(warnings.len(), 1, "{wide}: {warnings:#?}");
            }
        }
    }
    // A string is told from each of them: no object is one.
    let src = r#"
declare class MyArr extends Array<string> {}
interface Narrow { role: "user"; content: string; }
interface Wide { role: "user" | "assistant"; content: MyArr; }
declare function read(): Wide | Narrow;"#;
    let (text, warnings) = arms_ir(src);
    assert_eq!(
        arms_of(&text, "ReadResult"),
        [
            "@js(instance = Narrow[content: str]) Narrow(Narrow);",
            "Wide(Wide);"
        ]
    );
    assert_eq!(warnings, [] as [&str; 0]);
}

/// The earlier arm's property is one it requires, of one kind a test can
/// ask for: the first such, in the order it declares them, that the
/// later arm doesn't hold to that kind.
#[test]
fn the_property_is_the_first_the_earlier_arm_requires_of_one_kind() {
    let wide = r#"interface Wide { role: "user" | "assistant"; }"#;
    for (narrow, kind) in [
        ("content: string;", Some("content: str")),
        ("content: `id-${string}`;", Some("content: str")),
        ("content: \"a\" | string;", Some("content: str")),
        ("content: Text;", Some("content: str")),
        ("content: number;", Some("content: f64")),
        ("content: Level;", Some("content: f64")),
        ("content: boolean;", Some("content: bool")),
        ("content: bigint;", Some("content: bigint")),
        ("content: string[];", Some("content: arr")),
        ("content: [string, number];", Some("content: arr")),
        ("content: string[] | [number];", Some("content: arr")),
        ("readonly content: string;", Some("content: str")),
        ("get content(): string;", Some("content: str")),
        // Not one it may lack, or that may be empty.
        ("content?: string;", None),
        ("content: string | null;", None),
        ("content: string | undefined;", None),
        // Not one of two kinds, or of any.
        ("content: string | number;", None),
        ("content: string | string[];", None),
        ("content: string | 1;", None),
        ("content: any;", None),
        ("content: unknown;", None),
        ("content: Blob extends string ? string : never;", None),
        // Not an object's: a class may have no value to test by, and
        // an interface has none.
        ("content: Blob;", None),
        ("content: { text: string };", None),
        ("content: Uint8Array;", None),
        ("content: () => void;", None),
        ("content: Promise<string>;", None),
        ("content: symbol;", None),
        // Not a method, nor a property no test can name.
        ("content(): string;", None),
        ("\"content-type\": string;", None),
        // The first that tells, as declared.
        (
            "id?: string; any: unknown; n: number; content: string;",
            Some("n: f64"),
        ),
        (
            "note: string | number; content: string; n: number;",
            Some("content: str"),
        ),
    ] {
        let src = format!(
            "{wide}\ntype Text = string;\ndeclare enum Level {{ Low = 1, High = 2 }}\n\
             declare class Blob {{ readonly size: number; }}\n\
             interface Narrow {{ role: \"user\"; {narrow} }}\n\
             declare function read(): Wide | Narrow;"
        );
        let (text, mut warnings) = arms_ir(&src);
        warnings.retain(|w| w.starts_with("`read()`"));
        let arms = arms_of(&text, "ReadResult");
        match kind {
            Some(kind) => {
                let told = format!("@js(instance = Narrow[{kind}]) Narrow(Narrow);");
                assert_eq!(arms, [told.as_str(), "Wide(Wide);"], "{narrow}");
                assert_eq!(warnings, [] as [&str; 0], "{narrow}");
            }
            None => {
                assert_eq!(arms, ["Narrow(Narrow);", "Wide(Wide);"], "{narrow}");
                assert_eq!(warnings.len(), 1, "{narrow}: {warnings:#?}");
            }
        }
    }
}

/// An enum of an `i64` or `u64` carrier is checked as a bigint or as a
/// number, as the scalar is: an arm isn't asked for either alone, and a
/// later arm that holds one isn't told from a number.
#[test]
fn a_value_read_from_a_bigint_or_a_number_is_of_no_one_kind() {
    for (first, later) in [
        ("limit: Limit;", "limit: string;"),
        ("limit: number;", "limit: Limit;"),
        ("limit: bigint;", "limit: Limit;"),
        ("limit: number;", "/** @tw-abi i64 */ limit: bigint;"),
        ("/** @tw-abi u64 */ limit: bigint;", "limit: string;"),
    ] {
        let src = format!(
            "declare enum Limit {{ Max = 5000000000, Min = 1 }}\n\
             interface Capped {{ tag: \"a\"; {first} }}\n\
             interface Open {{ tag: \"a\" | \"b\"; {later} }}\n\
             declare function read(): Capped | Open;"
        );
        let (text, warnings) = arms_ir(&src);
        assert_lines(&text, &["enum Limit: i64 {"]);
        assert_eq!(
            arms_of(&text, "ReadResult"),
            ["Capped(Capped);", "Open(Open);"],
            "{first} {later}"
        );
        assert_eq!(
            warnings,
            ["`read()`: the result reads `Capped | Open`, whose arm `Open` reads as `Capped` where its `tag` is \"a\""],
            "{first} {later}"
        );
    }
}

/// An accessor whose setter takes another type than its getter gives is
/// two methods (IR.md §6), and its getter still reads the property: a
/// test reads what the getter gives, on the arm it tells and on the
/// later arm, and what is warned of is what the arms are left with.
#[test]
fn an_accessor_that_is_no_field_is_read_as_its_getter_reads() {
    let pair = "get p(): string; set p(v: string | number);";
    let warned = "`read()`: the result reads `Narrow | Wide`, whose arm `Wide` reads as `Narrow` where its `tag` is \"a\"";
    for (narrow, wide, told) in [
        (pair, "p: number;", true),
        (pair, "p: any;", true),
        ("p: string;", pair, false),
        (pair, pair, false),
    ] {
        let src = format!(
            "interface Narrow {{ tag: \"a\"; {narrow} }}\n\
             interface Wide {{ tag: \"a\" | \"b\"; {wide} }}\n\
             declare function read(): Narrow | Wide;"
        );
        let (text, warnings) = arms_ir(&src);
        assert_lines(&text, &[r#"  @js(getter, name = "p")"#, "  getP(): str;"]);
        let arms = arms_of(&text, "ReadResult");
        match told {
            true => {
                let told = "@js(instance = Narrow[p: str]) Narrow(Narrow);";
                assert_eq!(arms, [told, "Wide(Wide);"], "{narrow} {wide}");
                assert_eq!(warnings, [] as [&str; 0], "{narrow} {wide}");
            }
            false => {
                assert_eq!(arms, ["Narrow(Narrow);", "Wide(Wide);"], "{narrow} {wide}");
                assert_eq!(warnings, [warned], "{narrow} {wide}");
            }
        }
    }
}

/// An enum's unit `@fallback` takes whatever value none of its arms
/// does, so a property of the enum is of no one kind, whatever its
/// literals are, and a later arm that holds one isn't held to theirs.
#[test]
fn an_enum_with_a_unit_fallback_is_of_no_one_kind() {
    let ir = |narrow: &str, wide: &str| {
        let src = format!(
            "ir 1;\n\
             enum Mode {{ @js(\"a\") A; @js(\"b\") B; @fallback Other; }}\n\
             enum Closed {{ @js(\"a\") A; @js(\"b\") B; }}\n\
             @js(instance = [tag = \"a\"]) interface Narrow {{ get tag(): str; get mode(): {narrow}; }}\n\
             @js(instance = [tag = \"a\"] | [tag = \"b\"]) interface Wide {{ get tag(): str; get mode(): {wide}; }}\n\
             enum Read {{ Narrow(Narrow); Wide(Wide); }}\n\
             read(): Read;\n"
        );
        let mut ir = ts_gen_abi::text::parse(&src).unwrap();
        ts_gen_abi::validate::validate(&ir).unwrap();
        super::refine::arms(&mut ir, &[]);
        ts_gen_abi::text::print(&ir)
    };
    let told = "@js(instance = Narrow[mode: str]) Narrow(Narrow);";
    let untold = "Narrow(Narrow);";
    for (narrow, wide, first) in [
        ("Closed", "f64", told),
        ("Mode", "f64", untold),
        ("str", "Closed", untold),
        ("str", "Mode", told),
    ] {
        let text = ir(narrow, wide);
        assert_eq!(
            arms_of(&text, "Read"),
            [first, "Wide(Wide);"],
            "{narrow} {wide}"
        );
    }
}

/// A property of a type parameter may hold anything: it is no kind of
/// the earlier arm's, and the later arm's isn't known for another.
#[test]
fn a_type_parameters_property_tells_no_arms_apart() {
    let src = r#"
interface Narrow<T> { role: "user"; content: T; }
interface Listed<T> { role: "user"; content: T[]; }
interface Wide<T> { role: "user" | "assistant"; content: T; }
interface Open { role: "user" | "assistant"; content: string | string[]; }
declare function a(): Open | Narrow<string[]>;
declare function b(): Wide<string> | Listed<string>;
declare function c(): Open | Listed<string>;"#;
    let (text, warnings) = arms_ir(src);
    assert_eq!(
        arms_of(&text, "AResult"),
        ["Narrow(Narrow<Arr<str>>);", "Open(Open);"]
    );
    assert_eq!(
        arms_of(&text, "BResult"),
        ["Listed(Listed<Str>);", "Wide(Wide<Str>);"]
    );
    // An array of one is an array.
    assert_eq!(
        arms_of(&text, "CResult"),
        [
            "@js(instance = Listed[content: arr]) Listed(Listed<Str>);",
            "Open(Open);"
        ]
    );
    assert_eq!(
        warnings,
        [
            "`a()`: the result reads `Open | Narrow<Arr<str>>`, whose arm `Open` reads as `Narrow` where its `role` is \"user\"",
            "`b()`: the result reads `Wide<Str> | Listed<Str>`, whose arm `Wide` reads as `Listed` where its `role` is \"user\"",
        ]
    );
}

/// Each alternative the earlier arm takes is told by a property of its
/// own, and the arm asks for them all: once for one that tells several.
/// Where one of them has none the arm is left as it was, so that what
/// it still takes is warned of.
#[test]
fn an_arm_is_told_from_every_alternative_it_takes_or_from_none() {
    let src = r#"
interface Narrow { role: "user" | "system"; content: string[]; n: number; }
interface Wide { role: "user" | "assistant" | "system"; content: string | string[]; }
interface Counted { role: "user" | "tool"; content: string[]; n?: number; }
interface Same { role: "user" | "other"; content: string[]; n: number; }
declare function one(): Wide | Narrow;
declare function two(): Wide | Narrow | Counted;
declare function none(): Wide | Narrow | Same;
declare function alone(): Narrow | Same;"#;
    let (text, warnings) = arms_ir(src);
    // Both of the alternatives it takes of `Wide` by its content.
    assert_eq!(
        arms_of(&text, "OneResult"),
        [
            "@js(instance = Narrow[content: arr]) Narrow(Narrow);",
            "Wide(Wide);"
        ]
    );
    // `Counted` holds its content to a list too, and is told by `n`:
    // the properties in the order the arm declares them. What it no
    // longer takes of `Counted` is `Wide`'s to take, which has no
    // property of one kind to be told by.
    assert_eq!(
        arms_of(&text, "TwoResult"),
        [
            "@js(instance = Narrow[content: arr, n: f64]) Narrow(Narrow);",
            "Wide(Wide);",
            "Counted(Counted);"
        ]
    );
    // `Same` requires what it does, so nothing tells the two, and a test
    // that asked for a list would hide that from the warning.
    assert_eq!(
        arms_of(&text, "NoneResult"),
        ["Narrow(Narrow);", "Wide(Wide);", "Same(Same);"]
    );
    assert_eq!(
        arms_of(&text, "AloneResult"),
        ["Narrow(Narrow);", "Same(Same);"]
    );
    assert_eq!(
        warnings,
        [
            "`two()`: the result reads `Wide | Narrow | Counted`, whose arm `Counted` reads as `Wide` where its `role` is \"user\"",
            "`none()`: the result reads `Wide | Narrow | Same`, whose arm `Wide` reads as `Narrow` where its `role` is \"user\"",
            "`none()`: the result reads `Wide | Narrow | Same`, whose arm `Wide` reads as `Narrow` where its `role` is \"system\"",
            "`none()`: the result reads `Wide | Narrow | Same`, whose arm `Same` reads as `Narrow` where its `role` is \"user\"",
            "`alone()`: the result reads `Narrow | Same`, whose arm `Same` reads as `Narrow` where its `role` is \"user\"",
        ]
    );
}

/// Arms of one test can't be told apart, and the first of them is left
/// as it is: asking it for a kind would read the others where they hold
/// another, and say nothing of where they don't.
#[test]
fn an_arm_of_a_test_another_shares_is_told_by_no_kind() {
    let src = r#"
interface First { role: "user"; content: string[]; }
interface Second { role: "user"; content: string[]; }
interface Wide { role: "user" | "assistant"; content: string; }
declare function read(): First | Second | Wide;"#;
    let (text, warnings) = arms_ir(src);
    assert_eq!(
        arms_of(&text, "ReadResult"),
        ["First(First);", "Second(Second);", "Wide(Wide);"]
    );
    assert_eq!(
        warnings,
        [
            "`read()`: the result reads `First | Second | Wide`, whose arms `First` and `Second` can't be told apart (`[role = \"user\"]`): each reads as `First`",
            "`read()`: the result reads `First | Second | Wide`, whose arm `Wide` reads as `First` where its `role` is \"user\"",
        ]
    );
}

/// The property is one the arm's interface declares or inherits, and
/// the later arm's is read the same way. What the arm holds is its
/// interface however it is named: through an alias, in a namespace or a
/// module, or of a `with` lib.
#[test]
fn an_arms_properties_are_those_of_what_it_holds() {
    let src = r#"
interface Base { content: string[]; }
interface Narrow extends Base { role: "user"; }
interface Wide { role: "user" | "assistant"; content: string | string[]; }
interface Held { content: string[]; }
interface Under extends Held { role: "user" | "assistant"; }
type Alias = Narrow;
declare namespace ns {
  interface Inner { role: "user"; content: string[]; }
  function inner(): Inner | Wide;
}
declare module "pkg" {
  interface Packed { role: "user"; content: string[]; }
  interface Loose { role: "user" | "assistant"; content: string; }
  export function packed(): Packed | Loose;
}
declare function inherited(): Wide | Narrow;
declare function confined(): Under | Narrow;
declare function aliased(): Wide | Alias;
declare function nullable(): Wide | Narrow | null;
declare function outer(): ns.Inner | Wide;"#;
    let (text, warnings) = arms_ir(src);
    let told = "@js(instance = Narrow[content: arr]) Narrow(Narrow);";
    assert_eq!(arms_of(&text, "InheritedResult"), [told, "Wide(Wide);"]);
    // The later arm inherits the list too.
    assert_eq!(
        arms_of(&text, "ConfinedResult"),
        ["Narrow(Narrow);", "Under(Under);"]
    );
    assert_eq!(arms_of(&text, "AliasedResult"), [told, "Wide(Wide);"]);
    // An empty is the use's, and no arm.
    assert_lines(&text, &["nullable(): NullableResult! throws;"]);
    assert_eq!(arms_of(&text, "NullableResult"), [told, "Wide(Wide);"]);
    assert_eq!(
        arms_of(&text, "InnerResult"),
        [
            "@js(instance = Inner[content: arr]) Inner(Inner);",
            "Wide(Wide);"
        ]
    );
    assert_eq!(
        arms_of(&text, "OuterResult"),
        [
            "@js(instance = ns.Inner[content: arr]) Inner(ns.Inner);",
            "Wide(Wide);"
        ]
    );
    assert_eq!(
        arms_of(&text, "PackedResult"),
        [
            "@js(instance = Packed[content: arr]) Packed(Packed);",
            "Loose(Loose);"
        ]
    );
    assert_eq!(
        warnings,
        ["`confined()`: the result reads `Under | Narrow`, whose arm `Under` reads as `Narrow` where its `role` is \"user\""]
    );
    // A `with` lib's interfaces, in the IR that reads them.
    let decls = r#"
interface Narrow { role: "user"; content: string[]; }
interface Wide { role: "user" | "assistant"; content: string | string[]; }"#;
    let (module, gctx) = crate::parse_source(decls, None).unwrap();
    let opts = Options {
        lib: Some(LibOptions {
            name: "l".to_string(),
            roots: ["Narrow", "Wide"].map(String::from).to_vec(),
        }),
        ..Options::default()
    };
    let lib = lower_with(&module, &gctx, &opts);
    let opts = Options {
        with: vec![lib.ir],
        ..Options::default()
    };
    let (module, gctx) =
        crate::parse_source("declare function read(): Wide | Narrow;", None).unwrap();
    let lowered = lower_with(&module, &gctx, &opts);
    let text = ts_gen_abi::text::print(&lowered.ir);
    assert_eq!(arms_of(&text, "ReadResult"), [told, "Wide(Wide);"]);
    assert_eq!(lowered.diagnostics, [] as [&str; 0]);
}

/// A union alias that is an arm is tested by its own arms, in its place
/// (IR.md §8): its enum is another's to share, so an arm of it is told
/// only from the arms listed with it there.
#[test]
fn a_nested_enums_arm_is_told_from_its_own_enums_arms_alone() {
    let src = r#"
interface Narrow { role: "user"; content: string[]; }
interface Wide { role: "user" | "assistant"; content: string | string[]; }
interface Other { role: "user" | "tool"; content: string; }
type Inner = Narrow | Other;
type Told = Narrow | Wide;
declare class Blob { readonly size: number; }
declare function nested(): Inner | Wide | Blob;
declare function told(): Told | Blob;
declare function inner(): Inner;"#;
    let (text, _) = arms_ir(src);
    assert_eq!(
        arms_of(&text, "Inner"),
        [
            "@js(instance = Narrow[content: arr]) Narrow(Narrow);",
            "Other(Other);"
        ]
    );
    assert_eq!(
        arms_of(&text, "Told"),
        [
            "@js(instance = Narrow[content: arr]) Narrow(Narrow);",
            "Wide(Wide);"
        ]
    );
    assert_eq!(
        arms_of(&text, "NestedResult"),
        ["Inner(Inner);", "Wide(Wide);", "Blob(Blob);"]
    );
    assert_eq!(arms_of(&text, "ToldResult"), ["Told(Told);", "Blob(Blob);"]);
}

/// An error's arm has the test its `@throws` gives it, and none is
/// added to it.
#[test]
fn an_error_arm_keeps_its_own_test() {
    let src = r#"
interface Narrow extends Error { name: "A"; detail: string[]; }
interface Wide extends Error { name: "A" | "B"; }
/** @throws {Narrow | Wide} */
declare function run(): void;
declare function read(): Narrow | Wide;"#;
    let (text, _) = arms_ir(src);
    assert_eq!(
        arms_of(&text, "NarrowOrWideErr extends err"),
        [
            "@js(instance = Narrow) Narrow(Str);",
            "@js(instance = Wide) Wide(Str);"
        ]
    );
    // The same two as a value are told apart.
    assert_eq!(
        arms_of(&text, "ReadResult"),
        [
            "@js(instance = Narrow[detail: arr]) Narrow(Narrow);",
            "Wide(Wide);"
        ]
    );
}

/// A property of literals that the interface's test doesn't read, which
/// reads four, is of the kind its literals are.
#[test]
fn a_literal_the_test_doesnt_read_is_of_its_kind() {
    let tags = r#"a: "a"; b: "b"; c: "c";"#;
    for (content, kind) in [(r#""x" | "y""#, "str"), ("1 | 2", "f64"), ("true", "bool")] {
        let src = format!(
            "interface Narrow {{ role: \"user\"; {tags} content: {content}; }}\n\
             interface Wide {{ role: \"user\" | \"assistant\"; {tags} }}\n\
             declare function read(): Wide | Narrow;"
        );
        let (text, warnings) = arms_ir(&src);
        let told = format!("@js(instance = Narrow[content: {kind}]) Narrow(Narrow);");
        assert_eq!(arms_of(&text, "ReadResult"), [told.as_str(), "Wide(Wide);"]);
        assert_eq!(warnings, [] as [&str; 0], "{content}");
    }
}

/// Two interfaces that add the same properties to a class have one test,
/// in whatever order each declares them, and the first takes the values
/// of both.
#[test]
fn interfaces_that_add_the_same_properties_are_warned_of() {
    let src = r#"
declare class C { readonly key: string; }
interface A extends C { x: number; y: number; }
interface B extends C { y: number; x: number; }
interface Wide extends C { x: number; }
declare function f(): A | B | C;
declare function g(): Wide | A | C;"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower_with(&module, &gctx, &Options::default());
    let text = printed(&lowered);
    assert_lines(&text, &["@js(instance = [x, y])", "@js(instance = [y, x])"]);
    // A narrower test is listed first, and read.
    assert!(
        text.contains("enum GResult {\n  A(A);\n  Wide(Wide);\n  C(C);\n}"),
        "{text}"
    );
    let warnings: Vec<String> = lowered.diagnostics.iter().map(|d| d.to_string()).collect();
    assert_eq!(
        warnings,
        ["`f()`: the result reads `A | B | C`, whose arms `A` and `B` can't be told apart (`[x, y]`): each reads as `A`"]
    );
}

/// Whether an interface is tested is decided once for each, so a long
/// chain of them, and one where each extends two of the level before,
/// lower in the time of their number.
#[test]
fn a_chain_and_a_diamond_of_interfaces_are_each_decided_once() {
    let mut src = String::from(
        "declare class Base { readonly key: string; }\n\
         interface I0 extends Base { p0: number }\n\
         interface A0 extends Base { a0: number }\n\
         interface B0 extends Base { b0: number }\n\
         interface X0 { x0: number }\n\
         interface Y0 { y0: number }\n",
    );
    for n in 1..40 {
        let up = n - 1;
        src += &format!("interface I{n} extends I{up} {{ p{n}: number }}\n");
    }
    for n in 1..12 {
        let up = n - 1;
        for (a, b) in [("A", "B"), ("X", "Y")] {
            let (la, lb) = (a.to_lowercase(), b.to_lowercase());
            src += &format!("interface {a}{n} extends {a}{up}, {b}{up} {{ {la}{n}: number }}\n");
            src += &format!("interface {b}{n} extends {a}{up}, {b}{up} {{ {lb}{n}: number }}\n");
        }
    }
    src += "declare function f(): I39 | Base;\n\
            declare function g(): A11 | B11 | Base;\n\
            declare function h(): X11 | Y11;\n";
    let start = std::time::Instant::now();
    let text = ir(&src);
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
    assert_lines(
        &text,
        &[
            "@js(instance = [p0])",
            // Past any depth a walk would stop at.
            "@js(instance = I38[p39])",
            "@js(instance = A10[a11])",
            "@js(instance = A10[b11])",
            // With no class under them, the first of each has no test.
            "interface X0 {",
            "@js(instance = [x1])",
            "@js(instance = X10[x11])",
            "@js(instance = X10[y11])",
        ],
    );
    assert!(
        text.contains("enum FResult {\n  I39(I39);\n  Base(Base);\n}"),
        "{text}"
    );
    assert!(
        text.contains("enum GResult {\n  A11(A11);\n  B11(B11);\n  Base(Base);\n}"),
        "{text}"
    );
}

/// An interface that adds no required property to the class it extends
/// has no test of its own: it is tested as any object, after the class,
/// whose arm takes each of its values. The read warns of it.
#[test]
fn an_interface_arm_its_class_takes_is_warned_of() {
    let src = r#"
declare class Shape { readonly sides: number; }
interface Solid extends Shape { readonly sides: number; volume?: number; area(): number }
interface Dense extends Solid {}
declare class Other {}
interface Named { name: string }
declare class Shapes {
  get(): Promise<Solid | Shape | null>;
  dense(): Dense | Shape;
  other(): Other | Solid;
  put(value: Solid | Shape): void;
  find(): Shape | Named;
}"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower_with(&module, &gctx, &Options::default());
    let text = printed(&lowered);
    assert_lines(&text, &["interface Solid extends Shape {"]);
    assert!(!text.contains("instance"), "{text}");
    // The class is still listed first.
    assert!(
        text.contains("enum ShapesGetResult {\n  Shape(Shape);\n  Solid(Solid);\n}"),
        "{text}"
    );
    let warnings: Vec<String> = lowered.diagnostics.iter().map(|d| d.to_string()).collect();
    let told: Vec<&String> = warnings
        .iter()
        .filter(|w| w.contains("told apart"))
        .collect();
    // Not of another class's arm, of a write, or of an interface that
    // extends no class.
    assert_eq!(told.len(), 2, "{warnings:#?}");
    assert!(
        told[0].contains(
            "`Shapes#get()`: the result reads `Solid | Shape`, whose arms `Shape` and `Solid` can't be told apart (`Shape`): each reads as `Shape`"
        ),
        "{}",
        told[0]
    );
    assert!(
        told[1].contains(
            "`Shapes#dense()`: the result reads `Dense | Shape`, whose arms `Shape` and `Dense` can't be told apart (`Shape`): each reads as `Shape`"
        ),
        "{}",
        told[1]
    );
}

/// A lookup's enum warns of the arms a read can't tell apart, as any
/// union read does: in a result, and in what a callback is called with,
/// through an alias too.
#[test]
fn a_lookup_s_enum_warns_of_arms_a_read_cant_tell_apart() {
    let src = r#"
interface A { a: string }
interface B { b: string }
interface Shapes { one: A; two: B }
type Listener<E> = (event: E) => void;
declare function read<K extends keyof Shapes>(k: K): Shapes[K];
declare function write<K extends keyof Shapes>(k: K, value: Shapes[K]): void;
declare function on<K extends keyof Shapes>(k: K, listener: Listener<Shapes[K]>): void;"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower_with(&module, &gctx, &Options::default());
    let warnings: Vec<String> = lowered.diagnostics.iter().map(|d| d.to_string()).collect();
    let told: Vec<&String> = warnings
        .iter()
        .filter(|w| w.contains("told apart"))
        .collect();
    assert_eq!(told.len(), 2, "{warnings:#?}");
    assert!(
        told[0].contains(
            "`read(K)`: the result reads `ShapesKind`, whose arms `A` and `B` can't be told apart"
        ),
        "{}",
        told[0]
    );
    assert!(
        told[1].contains("parameter `listener` reads `ShapesKind`"),
        "{}",
        told[1]
    );
}

/// The enum of a chain is named for the properties it reads too, the one
/// alias of its arms names it in its place, and a taken name is numbered
/// unless it is an enum of those arms.
#[test]
fn a_lookup_s_enum_is_named_for_its_map_and_properties() {
    let text = ir(r#"
declare class A {}
declare class B {}
interface Models { one: { inputs: A; outputs: string }; two: { inputs: B; outputs: number } }
type AOrB = A | B;
interface Taken { a: A; b: string }
declare class TakenKind {}
declare function run<K extends keyof Models>(k: K, inputs: Models[K]["inputs"]): Models[K]["outputs"];
declare function take<K extends keyof Taken>(k: K): Taken[K];
interface PSame { a: B; b: string }
interface P { same: B | string }
declare function look<K extends keyof PSame>(k: K): PSame[K];"#);
    assert_lines(
        &text,
        &[
            r#"run<K in keyof Models>(k: K, inputs: Models[K]["inputs"] = AOrB): Models[K]["outputs"] = ModelsOutputsKind throws;"#,
            "take<K in keyof Taken>(k: K): Taken[K] = TakenKind2 throws;",
            "  get same(): PSameKind;",
            "look<K in keyof PSame>(k: K): PSame[K] = PSameKind throws;",
        ],
    );
    assert_eq!(
        enum_arms(&text, "ModelsOutputsKind"),
        ["Str(str);", "F64(f64);"]
    );
    assert_eq!(enum_arms(&text, "TakenKind2"), ["A(A);", "Str(str);"]);
}

/// A lib's map has its enum where the lookup is written. A file's own
/// `keyof` of a lib's interface is `str` to the parser, so this is the
/// pass on an IR as a producer of one could state it.
#[test]
fn a_lookup_over_a_lib_s_map_declares_its_enum_where_it_is_written() {
    let lib = ts_gen_abi::text::parse(
        "ir 1;\nlib l;\n\nclass Signal {}\n\nclass Halt {}\n\ninterface SignalMap {\n  get abort(): Signal;\n  get halt(): Halt;\n}\n",
    )
    .unwrap();
    let mut ir = ts_gen_abi::text::parse(
        "ir 1;\nwith l;\n\non<K in keyof SignalMap>(k: K): SignalMap[K];\n\nmodule \"m\" {\n  on<K in keyof SignalMap>(k: K): SignalMap[K];\n}\n",
    )
    .unwrap();
    let warnings = super::tops::state(&mut ir, &[lib], &[], Default::default());
    assert_eq!(warnings, [""; 0]);
    let text = ts_gen_abi::text::print(&ir);
    assert_lines(
        &text,
        &[
            "on<K in keyof SignalMap>(k: K): SignalMap[K] = SignalMapKind;",
            "  on<K in keyof SignalMap>(k: K): SignalMap[K] = SignalMapKind2;",
            "enum SignalMapKind {",
            "  enum SignalMapKind2 {",
        ],
    );
}

#[test]
fn a_union_over_a_lookup_that_is_written_as_overloads_has_no_enum() {
    let src = "declare class Event {}
declare class FetchEvent extends Event {}
declare class ScheduledEvent extends Event {}
declare class QueueEvent<Body = unknown> extends Event {}
type WorkerGlobalScopeEventMap = { fetch: FetchEvent; scheduled: ScheduledEvent; queue: QueueEvent; };
type EventListener<EventType extends Event = Event> = (event: EventType) => void;
interface EventListenerObject<EventType extends Event = Event> { handleEvent(event: EventType): void; }
type EventListenerOrEventListenerObject<EventType extends Event = Event> =
  | EventListener<EventType>
  | EventListenerObject<EventType>;
declare function addEventListener<Type extends keyof WorkerGlobalScopeEventMap>(
  type: Type,
  handler: EventListenerOrEventListenerObject<WorkerGlobalScopeEventMap[Type]>,
): void;";
    let text = ir(src);
    assert_lines(
        &text,
        &[
            "addEventListener<Type in keyof WorkerGlobalScopeEventMap>(type: Type, handler: EventListener<WorkerGlobalScopeEventMap[Type] = Event>) throws;",
            "addEventListener<Type in keyof WorkerGlobalScopeEventMap>(type: Type, handler: EventListenerObject<WorkerGlobalScopeEventMap[Type] = Event>) throws;",
            // The source's alias is declared where it's written, and its
            // union alias over a type parameter not at all.
            "type EventListener<EventType = Event> = fn(EventType);",
        ],
    );
    assert!(
        !text.contains("EventListenerOrEventListenerObject"),
        "{text}"
    );
    assert_eq!(enums(&text), [""; 0], "{text}");
}

#[test]
fn a_dropped_bounds_union_has_no_enum_and_its_lib_types_no_stub() {
    let src = "interface Crypto {
  getRandomValues<T extends Int8Array | Uint8Array | BigInt64Array>(buffer: T): T;
}";
    let text = ir(src);
    assert_eq!(
        text,
        "ir 1;

interface Crypto {
  getRandomValues<T>(buffer: T): T throws;
}
"
    );
    // A lib type that is named elsewhere keeps its stub.
    let text = ir(&format!("{src}\ndeclare function f(a: Uint8Array): void;"));
    assert_eq!(unnamed(&text, src), [""; 0], "{text}");
    assert_lines(&text, &["class Uint8Array {}"]);
}

#[test]
fn a_replaced_overloads_union_has_no_enum() {
    let src = "declare class Response {}
interface AutoRagAiSearchRequest { query: string; }
interface AutoRagAiSearchResponse { response: string; }
declare abstract class AutoRAG {
  aiSearch(params: AutoRagAiSearchRequest): Promise<AutoRagAiSearchResponse>;
  aiSearch(params: AutoRagAiSearchRequest): Promise<AutoRagAiSearchResponse | Response>;
}";
    let text = ir(src);
    assert_lines(
        &text,
        &["  aiSearch(params: AutoRagAiSearchRequest): future<AutoRagAiSearchResponse>;"],
    );
    assert_eq!(enums(&text), [""; 0], "{text}");
    // So has a union that only such a union names.
    let nested = "declare class A {} declare class B {} declare class D {}
declare class C { s(p: string): Promise<A>; s(p: string): Promise<(A | B)[] | D>; }";
    let text = ir(nested);
    assert_eq!(enums(&text), [""; 0], "{text}");
    // The same union where the IR writes it is the enum of its use.
    let text = ir(&format!(
        "{src}\ndeclare function either(): AutoRagAiSearchResponse | Response;"
    ));
    assert_lines(&text, &["either(): EitherResult throws;"]);
    assert_eq!(enums(&text), ["EitherResult"], "{text}");
}

#[test]
fn a_buffer_keeps_the_stubs_of_its_two_classes() {
    // The derived variants of `put` take each class as itself (IR.md §7).
    let text = ir("declare function put(data: ArrayBuffer | ArrayBufferView): void;");
    assert_eq!(
        text,
        "ir 1;

put(data: buffer) throws;

class ArrayBuffer {}

interface ArrayBufferView {}
"
    );
}

#[test]
fn a_declaration_of_the_sources_stays_with_nothing_naming_it() {
    let src = "declare class Unused {}
interface Options { a?: string; }
type Mode = \"a\" | \"b\";
type Either = Unused | Options;
declare function f<T extends Either>(x: T): T;
declare class C { s(p: string): Promise<void>; s(p: string): Promise<Mode>; }";
    let text = ir(src);
    assert_lines(
        &text,
        &[
            "class Unused {}",
            "interface Options {",
            "f<T>(x: T): T throws;",
            "  s(p: str): future<unit>;",
            "enum Either {",
            "enum Mode {",
        ],
    );
}

#[test]
fn a_lib_name_the_libs_declaration_drops_has_no_stub() {
    let std = ts_gen_abi::text::parse(crate::STD_IR).unwrap();
    let src =
        "interface FormDataIterator<T> extends IteratorObject<T, BuiltinIteratorReturn, unknown> {
  [Symbol.iterator](): FormDataIterator<T>;
}
declare function entries(): FormDataIterator<WeakRef<object>>;";
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let opts = Options {
        with: vec![std],
        ..Options::default()
    };
    let lowered = lower_with(&module, &gctx, &opts);
    let checks = ts_gen_abi::validate::Options {
        libs: &opts.with,
        ..Default::default()
    };
    ts_gen_abi::validate::validate_with(&lowered.ir, checks).unwrap();
    let text = ts_gen_abi::text::print(&lowered.ir);
    assert_lines(
        &text,
        &[
            "interface FormDataIterator<T> extends IteratorObject<T> {",
            // A lib type std doesn't declare is stubbed where it's named.
            "class WeakRef<T> {}",
        ],
    );
    assert_eq!(unnamed(&text, src), [""; 0], "{text}");
}

/// A lib declares a union alias over type parameters as one enum at their
/// defaults (LOWERING.md, "Lib IRs"), so a use's arguments are dropped,
/// with one warning per use as written. A union the input writes is its
/// own enum, whatever lib enum has its arms.
#[test]
fn a_lib_enum_is_named_without_arguments_and_joins_no_union_of_the_input() {
    let src = r#"declare class Walker {
  step(): IteratorResult<string>;
  again(): IteratorResult<string>;
  both(): IteratorResult<string, number>;
  feed(r: IteratorResult<number>): void;
  bare(): IteratorResult<any>;
  named: Intl.DurationFormatStyle;
  written: "long" | "short" | "narrow" | "digital";
}
type Mine = IteratorResult<boolean>;"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let opts = Options {
        with: vec![ts_gen_abi::text::parse(crate::STD_IR).unwrap()],
        ..Options::default()
    };
    let lowered = lower_with(&module, &gctx, &opts);
    let checks = ts_gen_abi::validate::Options {
        libs: &opts.with,
        ..Default::default()
    };
    ts_gen_abi::validate::validate_with(&lowered.ir, checks).unwrap();
    let text = ts_gen_abi::text::print(&lowered.ir);
    assert_lines(
        &text,
        &[
            "  step(): IteratorResult throws;",
            "  again(): IteratorResult throws;",
            "  both(): IteratorResult throws;",
            "  feed(r: IteratorResult) throws;",
            "  bare(): IteratorResult throws;",
            "  get named(): Intl.DurationFormatStyle;",
            "  get written(): WalkerWritten;",
            "type Mine = IteratorResult;",
            "enum WalkerWritten {",
        ],
    );
    assert!(!text.contains("enum IteratorResult"), "{text}");
    let dropped = |args: &str| {
        format!(
            "`IteratorResult<{args}>`: the lib `std` declares `IteratorResult` as an enum, which takes no type arguments, so they are dropped"
        )
    };
    assert_eq!(
        lowered.diagnostics,
        [
            dropped("Str"),
            dropped("Str, F64"),
            dropped("F64"),
            dropped("Bool")
        ]
    );
}

/// A lib states a union alias over type parameters whether or not it
/// reads it, so an input against the lib has the enum to name.
#[test]
fn a_lib_declares_a_generic_union_alias_at_its_defaults() {
    let src = "interface Box<T> { value: T }
type OneOf<T> = Box<T> | number[];
type Unread<T = string> = Box<T> | string;
declare function read(): OneOf<boolean>;";
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let opts = Options {
        lib: Some(LibOptions {
            name: "mylib".into(),
            roots: ["Box", "OneOf", "Unread", "read"]
                .map(String::from)
                .to_vec(),
        }),
        ..Options::default()
    };
    let lib = lower_with(&module, &gctx, &opts);
    ts_gen_abi::validate::validate(&lib.ir).unwrap();
    let text = ts_gen_abi::text::print(&lib.ir);
    assert_lines(
        &text,
        &[
            "enum OneOf {",
            "  Box(.Box<Any>);",
            "  F64Array(arr<f64>);",
            "enum Unread {",
            "  Box(.Box<str>);",
        ],
    );
    let src = "declare function a(x: OneOf<string>): Unread<number>;";
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let opts = Options {
        with: vec![lib.ir],
        ..Options::default()
    };
    let lowered = lower_with(&module, &gctx, &opts);
    assert_lines(
        &ts_gen_abi::text::print(&lowered.ir),
        &["a(x: OneOf): Unread throws;"],
    );
    assert!(
        lowered
            .diagnostics
            .iter()
            .all(|d| d.contains("are dropped")),
        "{:?}",
        lowered.diagnostics
    );
}

#[test]
fn a_type_named_for_its_spelling_is_declared_where_it_is_written() {
    let text = ir(r#"
declare class A {}
interface D { a: A; b?: A }
declare function g(a: NonNullable<"a" | "b.c" | null>): void;
declare function f(a: Promise<(...rest: Partial<D>[]) => A>): void;
declare namespace N {
  function g(a: NonNullable<"x" | "y/z" | null>): void;
  interface HelloWorldBinding { get(): Promise<{ value: string; ms?: number }>; }
}
declare module "m" {
  export function g(a: NonNullable<"p" | "q:r" | null>): void;
}
"#);
    assert!(!text.contains(".\""), "a rooted name in\n{text}");
    assert_lines(
        &text,
        &[
            // An evaluated union is named for where it's used.
            "g(a: GA) throws;",
            "f(a: future<fn(...arr<PartialD>) -> A>) throws;",
            "interface PartialD {",
            "  g(a: GA) throws;",
            "    get(): future<PromiseValueStringMsNumber>;",
            "  interface PromiseValueStringMsNumber {",
            "enum GA {",
            "  @js(\"b.c\") BC;",
            "  enum GA {",
            "    @js(\"y/z\") YZ;",
            "    @js(\"q:r\") QR;",
        ],
    );
}

/// The interfaces `text` declares.
fn interfaces(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|l| l.strip_prefix("interface "))
        .filter_map(|l| l.split(' ').next())
        .collect()
}

#[test]
fn an_evaluated_shape_is_declared_once_for_every_declaration_that_writes_it() {
    let src = "declare class A {}
interface D { a: A; b?: A }
declare function f(x: Partial<D>): void;
declare function g(): Partial<D>[];
declare function h(): Promise<Partial<D>>;
type S = () => Partial<D>;
declare class C {
  lead(x: () => Partial<D>): void;
  lead_s(x: S): void;
}
interface I { p: Partial<D>[]; q: A; }
declare function k(): I[\"q\"];";
    let text = ir(src);
    assert_lines(
        &text,
        &[
            "f(x: PartialD) throws;",
            "g(): arr<PartialD> throws;",
            "h(): future<PartialD>;",
            "  lead(x: fn() -> PartialD) throws;",
            "  lead_s(x: S) throws;",
            "  get p(): arr<PartialD>;",
            "k(): A throws;",
            "type S = fn() -> PartialD;",
        ],
    );
    // `I` is only indexed.
    assert_eq!(interfaces(&text), ["D", "PartialD"], "{text}");
    assert!(text.contains("\ntype interface I {"), "{text}");
}

#[test]
fn a_property_read_by_index_leaves_no_type_of_the_others() {
    let types = "declare class A {}
interface D { a: A; b?: A }";
    let holder = "interface I { p: Partial<D>[]; inline: { x: string }[]; q: A; }";
    let reader = "declare function k(): I[\"q\"];";
    for src in [
        format!("{types}\n{holder}\n{reader}"),
        format!("{types}\n{reader}\n{holder}"),
    ] {
        let text = ir(&src);
        assert_lines(
            &text,
            &[
                "  get p(): arr<PartialD>;",
                "  get inline(): arr<IInline>;",
                "k(): A throws;",
            ],
        );
        assert_eq!(unnamed(&text, &src), [""; 0], "{text}");
    }
    // The reader's own instantiation of the other properties.
    let src = format!(
        "{types}
interface Box<T> {{ p: {{ v: T }}[]; q: {{ w: T }}; }}
declare function k(): Box<string>[\"q\"];"
    );
    let text = ir(&src);
    assert_lines(&text, &["k(): BoxQ2 throws;"]);
    assert_eq!(
        interfaces(&text),
        ["D", "BoxP<T>", "BoxQ<T>", "BoxQ2"],
        "{text}"
    );
    assert!(text.contains("\ntype interface Box<T> {"), "{text}");
}

/// The IR of `uses`, each `$` in it written as `ty`.
fn spelled(uses: &str, ty: &str) -> String {
    ir(&format!(
        "
type Id<T> = T;
type Opt<T> = T | undefined;
type Nul<T> = T | null;
declare class Box<T = unknown, U = T | undefined> {{ t: T; u: U }}
{}",
        uses.replace('$', ty)
    ))
}

#[test]
fn an_instantiation_holding_no_value_lowers_as_written_out() {
    let sealed = "interface Sealed { label: string; seal: $ }";
    let text = spelled(sealed, "Opt<never>");
    assert_eq!(text, spelled(sealed, "never | undefined"));
    assert!(!text.contains("seal"), "{text}");

    let boxed = "declare function f(b: $): void;";
    let text = spelled(boxed, "Box<undefined>");
    assert_eq!(
        text,
        spelled(boxed, "Box<undefined, undefined | undefined>")
    );
    assert_lines(&text, &["f(b: Box<unit, unit>) throws;"]);

    let uses = [
        "interface I { p: $; q?: $ }",
        "interface I { [key: string]: $ }",
        "declare function f(a: $, b: string): void;",
        "declare function f(a?: $): void;",
        "declare function f(): $;",
        "declare function f(): Promise<$>;",
        "declare function f(a: Array<$>, b: [$, string], c: (x: $) => $): void;",
        "declare function f(b: Box<$>, c: Box<string, $>): void;",
    ];
    let spellings = [
        ("Id<undefined>", "undefined"),
        ("Id<void>", "void"),
        ("Opt<undefined>", "undefined | undefined"),
        ("Opt<void>", "void | undefined"),
        ("Opt<never>", "never | undefined"),
        ("Opt<Opt<undefined>>", "undefined"),
        ("Nul<undefined>", "undefined | null"),
        ("Nul<void>", "void | null"),
        ("Opt<undefined> | string", "undefined | string"),
    ];
    for uses in uses {
        for (instantiated, written) in spellings {
            assert_eq!(
                spelled(uses, instantiated),
                spelled(uses, written),
                "`{instantiated}` in `{uses}`"
            );
        }
    }
}

/// Literals written in place are the alias of them in their own
/// container, as an element and as an argument, so a bound holds them
/// however they're written.
#[test]
fn literals_in_place_are_their_container_s_alias() {
    let text = ir(r#"
declare namespace T {
  type TimeUnit = "hour" | "minute";
  interface Rounding<U extends "day" | TimeUnit> { unit?: U }
  interface Stepped<S extends "hour" | "minute"> extends Rounding<S> { step?: S }
  function time(options: Rounding<TimeUnit>): void;
  function again(options: Rounding<"hour" | "minute">): void;
}"#);
    assert_lines(
        &text,
        &[
            "  interface Rounding<U in (.HourOrMinuteOrDay, TimeUnit)> {",
            "  interface Stepped<S in (TimeUnit)> extends Rounding<S> {",
            "  again(options: Rounding<TimeUnit>) throws;",
        ],
    );
    assert_eq!(enums(&text), ["TimeUnit", "HourOrMinuteOrDay"], "{text}");
}

#[test]
fn a_literal_argument_is_its_enum_wherever_its_declaration_is_written() {
    let decl = r#"interface Opts<U extends "a" | "b"> { kind: U }"#;
    let uses = r#"declare function useB(o: Opts<"b">): void;
interface Holds { held: Opts<"a"> }"#;
    let (before, after) = (
        ir(&format!("{uses}\n{decl}")),
        ir(&format!("{decl}\n{uses}")),
    );
    for text in [&before, &after] {
        assert_lines(
            text,
            &[
                "useB(o: Opts<B>) throws;",
                "  get held(): Opts<A>;",
                "interface Opts<U in (AOrB, B, A)> {",
            ],
        );
    }
    let mut lines: Vec<Vec<&str>> = [&before, &after].map(|t| t.lines().collect()).into();
    lines.iter_mut().for_each(|l| l.sort());
    assert_eq!(lines[0], lines[1]);
}

#[test]
fn an_in_bound_lists_a_union_once_however_it_is_written() {
    let text = ir(r#"
type TimeUnit = "hour" | "minute";
type Plural<T extends "day" | TimeUnit> = T | { day: "days"; hour: "hours"; minute: "minutes" }[T];
interface Rounding<U extends "day" | TimeUnit> { smallestUnit?: Plural<U> }
interface Stepped<S extends "hour" | "minute"> extends Rounding<S> { step?: S }
declare function time(options: Rounding<TimeUnit>): void;
declare function again(options: Rounding<Exclude<"day" | TimeUnit, "day">>): void;
declare function minute(options: Rounding<"minute" | "hour">): void;
declare function step(options: Stepped<"hour">): void;"#);
    // The same literals in another order are another union.
    assert_lines(
        &text,
        &[
            "interface Rounding<U in (HourOrMinuteOrDay, TimeUnit, MinuteOrHour, Hour)> {",
            "  type PluralU = match U { HourOrMinuteOrDay => DayOrHourOrMinuteOrDaysOrHoursOrMinutes, TimeUnit => HourOrMinuteOrHoursOrMinutes, MinuteOrHour => HourOrMinuteOrHoursOrMinutes, Hour => HourOrHours };",
            "interface Stepped<S in (TimeUnit, Hour)> extends Rounding<S> {",
            "again(options: Rounding<TimeUnit>) throws;",
            "minute(options: Rounding<MinuteOrHour>) throws;",
        ],
    );
    assert_eq!(
        enum_arms(&text, "HourOrMinuteOrDay"),
        [
            r#"@js("hour") Hour;"#,
            r#"@js("minute") Minute;"#,
            r#"@js("day") Day;"#,
        ]
    );
    assert_eq!(
        enum_arms(&text, "MinuteOrHour"),
        [r#"@js("minute") Minute;"#, r#"@js("hour") Hour;"#]
    );
    assert_eq!(
        enum_arms(&text, "HourOrMinuteOrHoursOrMinutes"),
        [
            r#"@js("hour") Hour;"#,
            r#"@js("minute") Minute;"#,
            r#"@js("hours") Hours;"#,
            r#"@js("minutes") Minutes;"#,
        ]
    );
    assert_eq!(
        enum_arms(&text, "HourOrHours"),
        [r#"@js("hour") Hour;"#, r#"@js("hours") Hours;"#]
    );
}

#[test]
fn a_literal_of_symbols_alone_names_its_enum_by_its_use_and_them() {
    let text = ir(r#"
declare function accept(type: ""): void;
declare function accept(type: "*"): void;
declare function accept(type: "<="): void;
interface Sym { op?: "+" }"#);
    assert_lines(
        &text,
        &[
            "accept(type: TypeEmpty) throws;",
            "accept(type: TypeStar) throws;",
            "accept(type: TypeLtEq) throws;",
            "  set op(value: SymOp);",
        ],
    );
    assert_eq!(enum_arms(&text, "TypeEmpty"), [r#"@js("") Empty;"#]);
    assert_eq!(enum_arms(&text, "TypeLtEq"), [r#"@js("<=") LtEq;"#]);
    assert_eq!(enum_arms(&text, "SymOp"), [r#"@js("+") Plus;"#]);
}

#[test]
fn a_setter_of_no_value_is_reported_once() {
    let src = "interface Sink { set drain(value: never); label: string; gone: never }";
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower(&module, &gctx);
    let messages: Vec<&str> = lowered
        .unlowered
        .iter()
        .map(|u| u.message.as_str())
        .collect();
    assert_eq!(
        messages,
        [
            "`Sink.drain`: a setter of `never` takes no value, so it is not lowered",
            "`Sink.gone: never` holds no value, so it is not lowered",
        ]
    );
    for m in messages {
        assert!(lowered.diagnostics.iter().any(|d| d == m), "{m}");
    }
}

/// The constructors of `name` in `text`, each as its `@js` line and its
/// signature.
fn constructors(text: &str, name: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let head = format!("interface {name}");
    let start = lines
        .iter()
        .position(|l| l.starts_with(&head) && l[head.len()..].starts_with([' ', '<']))
        .unwrap_or_else(|| panic!("no `{head}` in\n{text}"));
    let body = lines[start + 1..].iter().take_while(|l| **l != "}");
    let body: Vec<&str> = body.map(|l| l.trim()).collect();
    let news = body
        .iter()
        .enumerate()
        .filter(|(_, l)| l.starts_with("new"));
    news.map(|(i, l)| format!("{} {l}", body[i - 1])).collect()
}

#[test]
fn a_dictionary_is_built_from_the_properties_it_requires() {
    let text =
        ir("interface Keep { a: string; b: string | undefined; c?: number; d: string | null }");
    assert_eq!(
        constructors(&text, "Keep"),
        ["@js(object = { a = a, b = b, d = d }) new(a: str, b: str?, d: str!);"]
    );
    // Nothing required is the empty object.
    let text = ir("interface Init { status?: number }");
    assert_eq!(constructors(&text, "Init"), ["@js(object) new();"]);
    // A parent's properties come first, one it redeclares where it does.
    let text = ir("
interface Base { id: number; note?: string; tag: string }
interface Mid<T> extends Base { value: T; tag: string }
interface Leaf extends Mid<string> { note: string }
interface Alone extends Base {}");
    assert_eq!(
        constructors(&text, "Leaf"),
        [
            "@js(object = { id = id, value = value, tag = tag, note = note }) \
          new(id: f64, value: Str, tag: str, note: str);"
        ]
    );
    assert_eq!(
        constructors(&text, "Mid"),
        ["@js(object = { id = id, value = value, tag = tag }) new(id: f64, value: T, tag: str);"]
    );
    assert_eq!(
        constructors(&text, "Alone"),
        ["@js(object = { id = id, tag = tag }) new(id: f64, tag: str);"]
    );
}

#[test]
fn a_parent_named_through_an_alias_gives_its_properties() {
    let text = ir("
interface Base { id: string }
interface Wide<T> { value: T }
type BaseAlias = Base;
type Again = BaseAlias;
type Strings = Wide<string>;
type ViaBaseAlias = Again & { w: string };
interface ViaStrings extends Strings { n: number }
interface Alone extends BaseAlias {}");
    assert_lines(&text, &["interface ViaBaseAlias extends Base {"]);
    assert_eq!(
        constructors(&text, "ViaBaseAlias"),
        ["@js(object = { id = id, w = w }) new(id: str, w: str);"]
    );
    assert_eq!(
        constructors(&text, "ViaStrings"),
        ["@js(object = { value = value, n = n }) new(value: Str, n: f64);"]
    );
    assert_eq!(
        constructors(&text, "Alone"),
        ["@js(object = { id = id }) new(id: str);"]
    );
}

#[test]
fn a_required_property_of_one_literal_is_a_constant_of_the_fill() {
    let text =
        ir(r#"interface Reader { mode: "byob"; size: number; on: true; code: 7; none: null }"#);
    assert_eq!(
        constructors(&text, "Reader"),
        [
            r#"@js(object = { mode = "byob", size = size, on = true, code = 7, none = null }) new(size: f64);"#
        ]
    );
}

#[test]
fn a_required_property_holding_no_value_leaves_no_constructor() {
    let text = ir("interface Sealed { label: string; seal: never }");
    assert_eq!(constructors(&text, "Sealed"), [""; 0]);
    // `undefined` alone is the field left out.
    let text = ir("interface Absent { label: string; gone: undefined }");
    assert_eq!(
        constructors(&text, "Absent"),
        ["@js(object = { label = label }) new(label: str);"]
    );
}

#[test]
fn a_required_union_property_is_a_parameter_as_its_setter_takes_it() {
    let text = ir("
interface Address { email: string }
interface Email { from: string | Address; to: string | string[]; subject: string }
interface Cost { cost: { per?: number } | { total?: number } | string; at: number }");
    assert_lines(
        &text,
        &[
            "  set from(value: EmailFrom);",
            "  set cost(value: CostCost);",
        ],
    );
    assert_eq!(
        constructors(&text, "Email"),
        ["@js(object = { from = from, to = to, subject = subject }) \
          new(from: EmailFrom, to: EmailTo, subject: str);"]
    );
    assert_eq!(
        enum_arms(&text, "EmailFrom"),
        ["Str(str);", "Address(Address);"]
    );
    assert_eq!(
        enum_arms(&text, "EmailTo"),
        ["Str(str);", "StrArray(arr<str>);"]
    );
    // Arms the bridge can't tell apart are the enum too, as a write names
    // the arm.
    assert_eq!(
        constructors(&text, "Cost"),
        ["@js(object = { cost = cost, at = at }) new(cost: CostCost, at: f64);"]
    );
    assert_eq!(
        enum_arms(&text, "CostCost"),
        [
            "CostCostPer(CostCostPer);",
            "CostCostTotal(CostCostTotal);",
            "Str(str);"
        ]
    );
    // A typed array's copy is no constructor of its own, as it is no
    // overload of an argument list.
    let text = ir("interface Two { a: Uint8Array | number[]; b: Uint8Array | number[] }");
    assert_eq!(constructors(&text, "Two").len(), 1);
}

#[test]
fn what_ir_md_leaves_open_of_a_dictionary_is_the_empty_object() {
    let empty = ["@js(object) new();"];
    let unsettled = [
        // A symbol names no field of a fill.
        (
            "interface D { [Symbol.toPrimitive]: string; n: number }",
            "D",
        ),
        // A parent the input doesn't declare as an interface.
        (
            r#"type P = { k: "a" } | { k: "b" }; interface D extends P { c: string }"#,
            "D",
        ),
        // A setter writing what the getter doesn't read.
        (
            "interface Style { text: string } interface D { get style(): Style; set style(text: string) }",
            "D",
        ),
    ];
    for (src, name) in unsettled {
        assert_eq!(constructors(&ir(src), name), empty, "{src}");
    }
    let src = "interface D { [Symbol.toPrimitive]: string; n: number }";
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower(&module, &gctx);
    assert_eq!(
        lowered.diagnostics,
        ["`D`: its required `[Symbol.toPrimitive]` isn't named by an identifier, so `new()` builds the empty object and requires nothing"]
    );
}

#[test]
fn a_required_property_no_identifier_names_is_a_parameter_of_its_words() {
    let src = r#"
interface Models { "@cf/a-b": string; plain: number }
interface Header { "content-type": string; contentType: number; "x-id"?: string }
interface Pair { 0: string; 1: number }
interface Words { null: string; true: number; "*": string }
type Tag = { "tag-name": "a"; "the id": string } | { "tag-name": "b" };"#;
    let text = ir(src);
    // The field is the JS property, and the parameter an identifier.
    assert_eq!(
        constructors(&text, "Models"),
        [r#"@js(object = { "@cf/a-b" = cfAB, plain = plain }) new(cfAB: str, plain: f64);"#]
    );
    // It leaves a property its own name.
    assert_eq!(
        constructors(&text, "Header"),
        [
            r#"@js(object = { "content-type" = contentType2, contentType = contentType }) new(contentType2: str, contentType: f64);"#
        ]
    );
    assert_eq!(
        constructors(&text, "Pair"),
        [r#"@js(object = { "0" = zero, "1" = one }) new(zero: str, one: f64);"#]
    );
    // A literal's word would read as the literal.
    assert_eq!(
        constructors(&text, "Words"),
        [
            r#"@js(object = { null = null_, true = true_, "*" = empty }) new(null_: str, true_: f64, empty: str);"#
        ]
    );
    assert_eq!(
        constructors(&text, "Tag"),
        [
            r#"@js(object = { "tag-name" = "a", "the id" = theId }) new a(theId: str);"#,
            r#"@js(object = { "tag-name" = "b" }) new b();"#,
        ]
    );
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    assert_eq!(lower(&module, &gctx).diagnostics, [""; 0]);
}

#[test]
fn an_index_signature_states_nothing_of_what_a_dictionary_requires() {
    let src = r#"
interface Open { name: string; [key: string]: unknown }
type Req = { messages: string[]; model?: string; [key: string]: unknown };
interface Sized { length: number; [index: number]: string }
declare class Node {}
declare class Leaf extends Node {}
interface Tree { root: Leaf; depth?: number; [key: string]: Node | number | undefined }"#;
    let text = ir(src);
    assert_eq!(
        constructors(&text, "Open"),
        ["@js(object = { name = name }) new(name: str);"]
    );
    assert_eq!(
        constructors(&text, "Req"),
        ["@js(object = { messages = messages }) new(messages: arr<str>);"]
    );
    // A property is checked as it's declared, not as the index's value.
    assert_eq!(
        constructors(&text, "Sized"),
        ["@js(object = { length = length }) new(length: f64);"]
    );
    assert_eq!(
        constructors(&text, "Tree"),
        ["@js(object = { root = root }) new(root: Leaf);"]
    );
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    assert_eq!(lower(&module, &gctx).diagnostics, [""; 0]);
}

#[test]
fn a_record_parent_over_every_key_requires_nothing_of_its_own() {
    let src = r#"
interface Base extends Record<string, unknown> { colo: string; asn?: number }
interface Counted extends Record<number, string> { length: number }
interface Twice extends Base, Record<string, unknown> { city: string }"#;
    let text = ir(src);
    assert_eq!(
        constructors(&text, "Base"),
        ["@js(object = { colo = colo }) new(colo: str);"]
    );
    assert_eq!(
        constructors(&text, "Counted"),
        ["@js(object = { length = length }) new(length: f64);"]
    );
    assert_eq!(
        constructors(&text, "Twice"),
        ["@js(object = { colo = colo, city = city }) new(colo: str, city: str);"]
    );
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    assert_eq!(lower(&module, &gctx).diagnostics, [""; 0]);
    // A `Record` of the keys it names requires each, and the IR has none
    // of them; nor does it see through an alias or a type parameter.
    let unsettled = [
        (
            r#"interface D extends Record<"a" | "b", string> { c: string }"#,
            r#"Record<"a" | "b", string>"#,
        ),
        (
            "type Keys = 'a' | 'b'; interface D extends Record<Keys, string> { c: string }",
            "Record<Keys, string>",
        ),
        (
            "interface D<K extends string> extends Record<K, string> { c: string }",
            "Record<K, string>",
        ),
        (
            "type Bag = Record<string, unknown>; interface D extends Bag { c: string }",
            "Bag",
        ),
    ];
    for (src, parent) in unsettled {
        assert_eq!(constructors(&ir(src), "D"), ["@js(object) new();"], "{src}");
        let (module, gctx) = crate::parse_source(src, None).unwrap();
        let why = format!(
            "`D`: its parent `{parent}` isn't an interface of the input, so `new()` builds the empty object and requires nothing"
        );
        let diagnostics = lower(&module, &gctx).diagnostics;
        assert!(diagnostics.contains(&why), "{diagnostics:?}");
    }
}

#[test]
fn a_parent_with_an_index_signature_is_a_dictionary() {
    let src = r#"
type Req = { messages: string[]; model?: string; [key: string]: unknown };
type Params = Req & { stream: true };
interface Options { [key: string]: unknown; limit: number }
interface Multi extends Options { ids: string[] }
interface Deep extends Multi { name: string; [index: number]: string }"#;
    let text = ir(src);
    // The parent's required properties come first, and a constant is
    // filled.
    assert_eq!(
        constructors(&text, "Params"),
        ["@js(object = { messages = messages, stream = true }) new(messages: arr<str>);"]
    );
    assert_eq!(
        constructors(&text, "Multi"),
        ["@js(object = { limit = limit, ids = ids }) new(limit: f64, ids: arr<str>);"]
    );
    assert_eq!(
        constructors(&text, "Deep"),
        ["@js(object = { limit = limit, ids = ids, name = name }) \
          new(limit: f64, ids: arr<str>, name: str);"]
    );
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    assert!(lower(&module, &gctx).diagnostics.is_empty());
    // A parent with a method isn't one, and nothing under it is built.
    let src = "interface P { a: string; f(): void; [key: string]: unknown } interface D extends P { c: string }";
    assert!(constructors(&ir(src), "D").is_empty());
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    assert!(lower(&module, &gctx).diagnostics.is_empty());
}

#[test]
fn a_read_only_required_property_is_a_parameter_with_no_setter() {
    let text = ir(r#"
interface AlarmInvocationInfo { readonly isRetry: boolean; readonly retryCount: number; readonly scheduledTime: number }
interface Entry { readonly id: string; name: string; readonly note?: string; readonly kind: "entry"; readonly level: "low" | "high" }
type Result = { readonly ok: true; readonly value: string } | { readonly ok: false };"#);
    assert_eq!(
        constructors(&text, "AlarmInvocationInfo"),
        ["@js(object = { isRetry = isRetry, retryCount = retryCount, scheduledTime = scheduledTime }) \
          new(isRetry: bool, retryCount: f64, scheduledTime: f64);"]
    );
    // An optional one is left out, as one a setter writes is.
    assert_eq!(
        constructors(&text, "Entry"),
        [
            r#"@js(object = { id = id, name = name, kind = "entry", level = level }) new(id: str, name: str, level: EntryLevel);"#
        ]
    );
    assert_eq!(
        enum_arms(&text, "EntryLevel"),
        [r#"@js("low") Low;"#, r#"@js("high") High;"#]
    );
    assert_eq!(
        constructors(&text, "Result"),
        [
            "@js(object = { ok = true, value = value }) new true(value: str);",
            "@js(object = { ok = false }) new false();",
        ]
    );
    let setters: Vec<&str> = text.lines().filter(|l| l.contains(" set ")).collect();
    assert_eq!(setters, ["  set name(value: str);"]);
    // It's written as a setter would write it.
    assert_eq!(
        constructors(&ir("interface D { readonly bytes: Uint8Array }"), "D"),
        ["@js(object = { bytes = bytes }) new(bytes: Uint8Array);"]
    );
}

#[test]
fn a_required_property_is_built_from_what_its_setter_takes() {
    // A typed array is written as itself, alone or as an arm of an enum:
    // its copy is a language's own (IR.md §11).
    let text = ir("
type Float32List = Float32Array | number[];
type Floats = Float32Array | Float64Array;
interface Bytes { bytes: Uint8Array }
interface Message { payload: string | Uint8Array }
interface Uniforms { weights: Float32List }
interface Vector { values: Floats | number[] }");
    assert_eq!(
        constructors(&text, "Bytes"),
        ["@js(object = { bytes = bytes }) new(bytes: Uint8Array);"]
    );
    assert_eq!(
        constructors(&text, "Message"),
        ["@js(object = { payload = payload }) new(payload: MessagePayload);"]
    );
    assert_eq!(
        constructors(&text, "Uniforms"),
        ["@js(object = { weights = weights }) new(weights: Float32List);"]
    );
    // An arm that is a union alias is an arm of the enum, and a language
    // derives its arms (IR.md §7).
    assert_eq!(
        constructors(&text, "Vector"),
        ["@js(object = { values = values }) new(values: VectorValues);"]
    );
    let text = ir(r#"
type Code = "a" | "b";
type Duration = string | number;
interface Repeated { code: Code | "a" }
interface Boxed { code: Code | 1 }
interface Open { provider: Code | string }
interface Retries { delay: Duration | (() => void) }"#);
    assert_eq!(
        constructors(&text, "Repeated"),
        ["@js(object = { code = code }) new(code: Code);"]
    );
    // Literals of more than one kind are one enum, a set of strings its
    // literals.
    assert_eq!(
        constructors(&text, "Boxed"),
        ["@js(object = { code = code }) new(code: BoxedCode);"]
    );
    assert_eq!(
        enum_arms(&text, "BoxedCode"),
        [r#"@js("a") A;"#, r#"@js("b") B;"#, "1;"]
    );
    assert_eq!(
        constructors(&text, "Open"),
        ["@js(object = { provider = provider }) new(provider: OpenProvider);"]
    );
    // A union alias beside a callback is an arm, which derives its own
    // arms (IR.md §7).
    assert_eq!(
        constructors(&text, "Retries"),
        ["@js(object = { delay = delay }) new(delay: RetriesDelay);",]
    );
}

#[test]
fn a_required_property_of_empties_alone_is_no_parameter() {
    let text = ir("interface Settings { required: string | undefined; nullable: string | null; empties: null | undefined }");
    assert_eq!(
        constructors(&text, "Settings"),
        ["@js(object = { required = required, nullable = nullable, empties = null }) new(required: str?, nullable: str!);"]
    );
}

#[test]
fn a_required_property_of_literals_is_a_parameter_of_their_union() {
    let text = ir(r#"
interface AgentMemoryMessage { role: "system" | "user" | "assistant"; content: string; timestamp?: Date }
interface Scale { by: -1 | 2; unit: string }"#);
    assert_eq!(
        constructors(&text, "AgentMemoryMessage"),
        ["@js(object = { role = role, content = content }) new(role: AgentMemoryMessageRole, content: str);"]
    );
    assert_eq!(
        enum_arms(&text, "AgentMemoryMessageRole"),
        [
            r#"@js("system") System;"#,
            r#"@js("user") User;"#,
            r#"@js("assistant") Assistant;"#,
        ]
    );
    assert_eq!(
        constructors(&text, "Scale"),
        ["@js(object = { by = by, unit = unit }) new(by: ScaleBy, unit: str);"]
    );
    assert_eq!(enum_arms(&text, "ScaleBy"), ["-1;", "2;"]);
    // An alias of them is the same shape as the literals written in place.
    let text = ir(r#"
type Level = "low" | "high";
interface Named { level: Level; name: string }
interface InPlace { level: "low" | "high"; name: string }"#);
    assert_eq!(
        constructors(&text, "Named"),
        ["@js(object = { level = level, name = name }) new(level: Level, name: str);"]
    );
    assert_eq!(
        constructors(&text, "InPlace"),
        ["@js(object = { level = level, name = name }) new(level: InPlaceLevel, name: str);"]
    );
    // Each of two is a parameter.
    let text = ir(r#"interface Corner { side: "left" | "right"; edge: "top" | "bottom" }"#);
    assert_eq!(
        constructors(&text, "Corner"),
        ["@js(object = { side = side, edge = edge }) new(side: CornerSide, edge: CornerEdge);"]
    );
    assert_eq!(
        enum_arms(&text, "CornerSide"),
        [r#"@js("left") Left;"#, r#"@js("right") Right;"#]
    );
    assert_eq!(
        enum_arms(&text, "CornerEdge"),
        [r#"@js("top") Top;"#, r#"@js("bottom") Bottom;"#]
    );
    // However many literals, and whatever they'd be named.
    let digits: Vec<String> = (0..12).map(|i| format!("\"d{i}\"")).collect();
    let digits = digits.join(" | ");
    let text = ir(&format!(
        r#"interface Twelve {{ d: {digits} }} interface Sep {{ sep: "a-b" | "a b" }}"#
    ));
    assert_eq!(
        constructors(&text, "Twelve"),
        ["@js(object = { d = d }) new(d: TwelveD);"]
    );
    assert_eq!(enum_arms(&text, "TwelveD").len(), 12);
    assert_eq!(
        constructors(&text, "Sep"),
        ["@js(object = { sep = sep }) new(sep: SepSep);"]
    );
    assert_eq!(
        enum_arms(&text, "SepSep"),
        [r#"@js("a-b") AB;"#, r#"@js("a b") AB2;"#]
    );
}

#[test]
fn a_literal_beside_other_values_is_built_as_an_arm_of_its_enum() {
    let text = ir(r#"
interface A { a: string }
interface B { b: string }
interface Open { disposition: "inline" | string }
interface Either { v: A | B | "x" }"#);
    assert_eq!(
        constructors(&text, "Open"),
        ["@js(object = { disposition = disposition }) new(disposition: OpenDisposition);"]
    );
    assert_eq!(
        enum_arms(&text, "OpenDisposition"),
        [r#"@js("inline") Inline;"#, "@fallback Other(Str);"]
    );
    // A literal beside values is an arm of the enum, which the bridge
    // tells apart from the objects.
    assert_eq!(
        constructors(&text, "Either"),
        ["@js(object = { v = v }) new(v: EitherV);"]
    );
    // Literals of more than one kind are the one enum its getter reads.
    let text = ir(
        r#"interface Toggle { mode: true | "x" | "y" } interface Mixed { mode: "x" | "y" | 1 | 2 | false }"#,
    );
    assert_eq!(
        constructors(&text, "Toggle"),
        ["@js(object = { mode = mode }) new(mode: ToggleMode);"]
    );
    assert_eq!(
        constructors(&text, "Mixed"),
        ["@js(object = { mode = mode }) new(mode: MixedMode);"]
    );
    assert_eq!(
        enum_arms(&text, "MixedMode"),
        [
            r#"@js("x") X;"#,
            r#"@js("y") Y;"#,
            "1;",
            "2;",
            "@js(false) False;"
        ]
    );
    // Constants of two kinds beside other arms are arms of the enum too.
    let text = ir(
        r#"interface A { a: string } interface B { b: string } interface D { v: A | B | "x" | 1 }"#,
    );
    assert_eq!(
        constructors(&text, "D"),
        ["@js(object = { v = v }) new(v: DV);"]
    );
}

#[test]
fn a_discriminated_union_has_a_constructor_per_branch() {
    let text = ir(r#"
type Disc = { kind: "a"; id: string } | { kind: "b" };
type Attachment =
  | { disposition: "inline"; contentId: string; content: string | ArrayBuffer }
  | { disposition: "attachment"; contentId?: undefined; content: string | ArrayBuffer };
type ReadResult<R = any> = { done: false; value: R } | { done: true; value?: undefined };
type Status = { code: 200; body: string } | { code: 404; reason: string };
"#);
    assert_eq!(
        constructors(&text, "Disc"),
        [
            r#"@js(object = { kind = "a", id = id }) new a(id: str);"#,
            r#"@js(object = { kind = "b" }) new b();"#,
        ]
    );
    // Each takes its own branch's required properties.
    assert_eq!(
        constructors(&text, "Attachment"),
        [
            r#"@js(object = { disposition = "inline", contentId = contentId, content = content }) new inline(contentId: str, content: AttachmentContent);"#,
            r#"@js(object = { disposition = "attachment", content = content }) new attachment(content: AttachmentContent);"#,
        ]
    );
    assert_eq!(
        enum_arms(&text, "AttachmentContent"),
        ["Str(str);", "ArrayBuffer(ArrayBuffer);"]
    );
    assert_eq!(
        constructors(&text, "ReadResult"),
        [
            "@js(object = { done = false, value = value }) new false(value: R);",
            "@js(object = { done = true }) new true();",
        ]
    );
    assert_eq!(
        constructors(&text, "Status"),
        [
            r#"@js(object = { code = 200, body = body }) new "200"(body: str);"#,
            r#"@js(object = { code = 404, reason = reason }) new "404"(reason: str);"#,
        ]
    );
    // Only the discriminant names a constructor: a branch's literals are
    // its parameter.
    let text = ir(r#"type Shape = { kind: "a"; level: "low" | "high" } | { kind: "b" };"#);
    assert_eq!(
        constructors(&text, "Shape"),
        [
            r#"@js(object = { kind = "a", level = level }) new a(level: ShapeLevel);"#,
            r#"@js(object = { kind = "b" }) new b();"#,
        ]
    );
    assert_eq!(
        enum_arms(&text, "ShapeLevel"),
        [r#"@js("low") Low;"#, r#"@js("high") High;"#]
    );
}

#[test]
fn a_branch_is_built_from_one_arm_of_the_property_it_narrows() {
    let text = ir(r#"
type Part = { type: "text"; data: string } | { type: "bytes"; data: ArrayBuffer } | { type: "none"; data: never };
"#);
    assert_lines(&text, &["  get data(): PartData;"]);
    assert_eq!(
        enum_arms(&text, "PartData"),
        ["Str(str);", "ArrayBuffer(ArrayBuffer);"]
    );
    // A branch that can't be built has no constructor.
    assert_eq!(
        constructors(&text, "Part"),
        [
            r#"@js(object = { type = "text", data = data }) new text(data: str);"#,
            r#"@js(object = { type = "bytes", data = data }) new bytes(data: ArrayBuffer);"#,
        ]
    );
}

#[test]
fn branches_ir_md_leaves_open_are_the_empty_object() {
    let empty = ["@js(object) new();"];
    let unsettled = [
        // Two properties tell the branches apart.
        r#"type D = { kind: "a"; type: "x" } | { kind: "b"; type: "y" };"#,
        // Two branches of one literal and one signature, or of one name.
        r#"type D = { kind: "a"; id: string } | { kind: "a"; id: string; note?: string };"#,
        r#"type D = { kind: "a-b" } | { kind: "a b" };"#,
    ];
    for src in unsettled {
        assert_eq!(constructors(&ir(src), "D"), empty, "{src}");
    }
}

#[test]
fn a_cancel_makes_a_dictionary_only_where_nothing_is_required() {
    let lowered = |init: &str| {
        ir(&format!(
            "
declare class AbortSignal {{ static any(signals: AbortSignal[]): AbortSignal; }}
declare class AbortController {{ constructor(); readonly signal: AbortSignal; abort(): void; }}
interface Init {{ signal?: AbortSignal; {init} }}
declare function load(init?: Init): Promise<void>;"
        ))
    };
    // The bridge makes the dictionary an overload leaves out.
    let text = lowered("method?: string");
    assert_lines(
        &text,
        &[
            "@js(args = (init? { signal = ctl.signal }), let init = Init.new(), let ctl = AbortController.new(), cancel = ctl.abort)",
            "load(): future<unit>;",
        ],
    );
    // One with a required property isn't the bridge's to make.
    for required in ["url: string", r#"mode: "a" | "b""#] {
        let text = lowered(required);
        assert_lines(&text, &["load(): future<unit>;"]);
        assert!(!text.contains("Init.new"), "{text}");
        assert_eq!(text.matches("cancel = ctl.abort").count(), 1, "{text}");
    }
}

/// A module's export list names the types it exports as it names its
/// values (IR.md §5), each under every name it's exported as. A local
/// stays out.
#[test]
fn a_module_lists_the_types_it_exports() {
    let text = ir(r#"
declare module "m" {
  interface _Foo { a: number }
  interface Secret { a: number }
  type T = _Foo;
  type U = "a" | "b";
  type Hidden = Secret;
  class K { static make(): K }
  function f(s: Secret, u: U, t: T, h: Hidden): _Foo;
  namespace Types { type Id = _Foo; }
  export { _Foo as Foo, _Foo as Bar, _Foo as default, T, U, K, f, Types };
}
"#);
    assert_lines(
        &text,
        &[
            "  interface Secret {",
            "  type Hidden = Secret;",
            "  export { K, f, _Foo as Foo, _Foo as Bar, _Foo as default, T, U, Types };",
        ],
    );
}

/// A block that decides its exports and exports no declaration has no
/// list, and one that doesn't decide them exports each.
#[test]
fn a_modules_locals_are_not_listed() {
    let (module, gctx) =
        crate::parse_source("interface Secret { a: number }\nexport {};\n", Some("m")).unwrap();
    let text = printed(&lower(&module, &gctx));
    assert!(text.contains("interface Secret {"), "{text}");
    assert!(!text.contains("export {"), "{text}");

    let text = ir(r#"
declare module "m" {
  interface I { a: number }
  enum Mode { A = "a", B = "b" }
  function f(): I;
}
"#);
    assert_lines(&text, &["  export { f, I, Mode };"]);
}

/// A type the producer names apart from a local of its name is listed
/// by its IR name, under the name the module exports.
#[test]
fn a_type_named_apart_is_exported_under_its_own_name() {
    let text = ir(r#"
declare module "lh" {
  interface H { x: number }
  export function u(h: H): void;
  export {};
}
declare module "lh" {
  export interface H { y: number }
  export function v(h: H): void;
}
"#);
    assert_lines(
        &text,
        &[
            "  interface H {",
            "  @js(name = \"H\")",
            "  interface H2 {",
            "  export { u, v, H2 as H };",
        ],
    );
}

/// One entry is the type and the value of its name, and an interface is
/// a type under each name the module exports it as.
#[test]
fn a_type_and_the_value_of_its_name_are_one_entry() {
    let text = ir(r#"
declare module "m" {
  interface Item { id: number }
  const Item: Item;
  interface Ctor { y: number }
  var Ctor: { new(): Ctor; prototype: Ctor };
  interface Plain { p: number }
  export { Item, Ctor, Ctor as Make, Plain as default };
}
"#);
    assert_lines(
        &text,
        &["  export { Item, Ctor, Ctor as Make, Plain as default };"],
    );
}

/// A type another module declares, exported again, is not the block's:
/// the list names declarations of the block.
#[test]
fn a_reexported_type_is_not_listed() {
    let text = ir(r#"
declare module "a" {
  export interface T { a: number }
}
declare module "b" {
  import { T } from "a";
  export { T };
  export { T as Again } from "a";
  export function g(t: T): void;
}
interface G { g: number }
declare module "c" {
  export { G };
  export function h(g: G): void;
}
"#);
    assert_lines(
        &text,
        &["  export { T };", "  export { g };", "  export { h };"],
    );
}

/// An entry is the type and the value of its name together, so the type
/// name of a declaration whose value has another export name is left out.
#[test]
fn a_type_name_its_value_is_not_exported_under_is_left_out() {
    let text = ir(r#"
declare module "y" {
  interface Item { id: number }
  export { Item };
}
declare module "y" {
  const Item: Item;
  export { Item as Thing };
}
"#);
    assert_lines(
        &text,
        &["  interface Item {", "  export { Item as Thing };"],
    );
}

/// A union alias is the enum of its name, so it's listed as any
/// declaration: one with type parameters too, as the enum a use in the
/// module declares, and a lone literal's alias as the enum of it.
#[test]
fn a_union_alias_is_listed_as_its_enum() {
    let text = ir(r#"
declare module "m" {
  export interface A { a: number }
  export type Either<T = A> = T | string;
  export type Mode = "a" | "b";
  export type Lone = "only";
  type Local = A | number;
  export function f(e: Either, m: Mode, l: Lone, x: Local): void;
  export {};
}
"#);
    assert_lines(
        &text,
        &[
            "  enum Mode {",
            "  enum Lone {",
            "  f(e: Either, m: Mode, l: Lone, x: Local) throws;",
            "  enum Local {",
            "  enum Either {",
            "  export { f, A, Either, Mode, Lone };",
        ],
    );
}

/// A name that resolves to nothing is the class a lib type is, with
/// nothing to say it isn't one: the warning names it, once, where the IR
/// declares the class.
#[test]
fn a_name_declared_nowhere_is_reported_once() {
    let nowhere =
        |name: &str| format!("`{name}` is declared nowhere in the input, so it is an empty class");
    let src = "
declare class Mine {}
type Kept = Aliased | string;
declare function first(s: Secret, m: Mine, d: Date, i: Iterable<string>, u: Uint8Array): Blob;
declare function second(s: Secret, o: Other<number>): Map<string, Secret>;
declare function third(k: Kept): void;
";
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower(&module, &gctx);
    let text = printed(&lowered);
    assert_lines(&text, &["class Secret {}", "class Other<T> {}"]);
    let reported: Vec<&String> = (lowered.diagnostics.iter())
        .filter(|d| d.contains("declared nowhere"))
        .collect();
    assert_eq!(
        reported,
        [&nowhere("Secret"), &nowhere("Other"), &nowhere("Aliased")],
        "{text}"
    );
    // A `with` lib's declaration is no stub, and the lib's own is its own.
    let (module, gctx) = crate::parse_source("declare class Secret { id: string }", None).unwrap();
    let opts = Options {
        lib: Some(LibOptions {
            name: "l".to_string(),
            roots: vec!["Secret".to_string()],
        }),
        ..Options::default()
    };
    let lib = lower_with(&module, &gctx, &opts);
    assert_eq!(lib.diagnostics, Vec::<String>::new());
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let opts = Options {
        with: vec![lib.ir],
        ..Options::default()
    };
    let lowered = lower_with(&module, &gctx, &opts);
    let reported: Vec<&String> = (lowered.diagnostics.iter())
        .filter(|d| d.contains("declared nowhere"))
        .collect();
    assert_eq!(reported, [&nowhere("Other"), &nowhere("Aliased")]);
    // Nor is one the IR doesn't come to name: std's `IteratorObject` takes
    // one argument.
    let src = "interface Entries<T> extends IteratorObject<T, BuiltinIteratorReturn, unknown> {}
declare function entries(): Entries<string>;";
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let opts = Options {
        with: vec![ts_gen_abi::text::parse(crate::STD_IR).unwrap()],
        ..Options::default()
    };
    let lowered = lower_with(&module, &gctx, &opts);
    assert!(!ts_gen_abi::text::print(&lowered.ir).contains("BuiltinIteratorReturn"));
    assert_eq!(lowered.diagnostics, Vec::<String>::new());
}

/// A file read as a script has no export list, so a type it exports
/// under another name is an alias of that name at the root (IR.md §3).
#[test]
fn a_script_states_a_type_exported_under_another_name() {
    let text = ir(r#"
interface Writable { write(data: string): boolean }
declare class C { x: number }
type U = string | number;
type Id = string;
interface Box<T, D = string> { value: T; other: D }
export { Writable as WritableStream, C as D, U as V, Id as Key, Box as Kiste };
"#);
    assert_lines(
        &text,
        &[
            "interface Writable {",
            "type WritableStream = Writable;",
            "type D = C;",
            "enum U {",
            "type V = U;",
            "type Key = str;",
            "type Kiste<T, D = str> = Box<T, D>;",
        ],
    );
}

/// A namespace has no export list either: the alias is declared in it,
/// and names the type from there.
#[test]
fn a_namespace_states_a_type_exported_under_another_name() {
    let text = ir(r#"
declare namespace ns {
  interface I { y: number }
  export { I as J };
  export function use(i: I): void;
}
"#);
    assert_lines(&text, &["  type J = I;", "  use(i: I) throws;"]);

    // One the namespace doesn't declare, under the name it has outside:
    // the alias shadows it there, so a path to it is written past the
    // alias (IR.md §4), the alias's own too.
    let src = r#"
declare class Position { lineNumber: number; }
type editor_main_Position = Position;
declare namespace editor_main {
  export { editor_main_Position as Position };
  export function at(p: Position): Position;
}
export { editor_main as m };
"#;
    let text = ir(src);
    assert_lines(
        &text,
        &[
            "  at(p: .Position): .Position throws;",
            "  type Position = .Position;",
            "type editor_main_Position = Position;",
        ],
    );
    let (module, gctx) = crate::parse_source(src, Some("lib")).unwrap();
    let text = printed(&lower(&module, &gctx));
    assert_lines(
        &text,
        &[
            "    at(p: \"lib\".Position): \"lib\".Position throws;",
            "    type Position = \"lib\".Position;",
            "  type editor_main_Position = Position;",
            "  export { editor_main as m };",
        ],
    );

    // A use that names a function alias by the export declares it there,
    // once.
    let src = r#"
type ns_Handler = (e: string) => void;
declare namespace ns {
  export { ns_Handler as Handler };
  export function on(h: Handler): void;
}
"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower(&module, &gctx);
    let text = printed(&lowered);
    assert_lines(
        &text,
        &["  on(h: Handler) throws;", "  type Handler = ns_Handler;"],
    );
    assert_eq!(text.matches("type Handler").count(), 1, "{text}");
    assert_eq!(lowered.diagnostics, Vec::<String>::new());
}

/// The alias is all a rename adds: a name exported as itself, a value,
/// and a name a `module` block exports, which its list carries (IR.md
/// §5), state none. A namespace's value is declared by the name it is
/// exported under.
#[test]
fn only_a_type_renamed_without_an_export_list_is_an_alias() {
    let text = ir(r#"
interface Same { a: number }
declare function foo(): void;
declare const k: number;
declare namespace ns {
  interface Inner { b: number }
  function bar(): void;
  export { Inner, Inner as Inner, Inner as default, bar as baz, foo as outer };
}
export { Same, Same as Same, foo as renamed, k as kk, ns as other };
"#);
    assert!(!text.contains("type "), "{text}");
    for name in ["renamed", "kk", "other", "bar", "outer"] {
        assert!(!text.contains(name), "{text}");
    }
    assert_lines(&text, &["  baz() throws;"]);

    let text = ir(r#"
declare module "m" {
  interface _Foo { a: number }
  export { _Foo as Foo };
}
"#);
    assert_lines(&text, &["  export { _Foo as Foo };"]);
    assert!(!text.contains("type "), "{text}");

    let src = "interface Writable { a: number }\nexport { Writable as WritableStream };\n";
    let (module, gctx) = crate::parse_source(src, Some("m")).unwrap();
    let text = printed(&lower(&module, &gctx));
    assert_lines(&text, &["  export { Writable as WritableStream };"]);
    assert!(!text.contains("type "), "{text}");
}

/// An alias takes no other declaration's name: a rename to one is
/// reported and left out, and what named the other declaration still
/// does.
#[test]
fn a_rename_to_a_taken_name_is_left_out() {
    let left_out = |local: &str, public: &str| {
        format!(
            "`export {{ {local} as {public} }}`: another declaration has its name, so the alias is not lowered"
        )
    };
    // `WritableStream` isn't in scope by the export, so `pipe` names the
    // lib's.
    let src = r#"
interface Writable { a: number }
declare function pipe(to: WritableStream): void;
export { Writable as WritableStream };
"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower(&module, &gctx);
    let text = printed(&lowered);
    assert!(!text.contains("type "), "{text}");
    assert_lines(&text, &["pipe(to: WritableStream) throws;"]);
    let warning = left_out("Writable", "WritableStream");
    assert!(lowered.diagnostics.contains(&warning), "{text}");

    // Left out, it shadows nothing: the outer `B` is the plain name, as
    // it is not beside the alias `other` declares.
    let src = r#"
interface B { o: number }
declare namespace ns {
  interface A { a: number }
  interface B { b: number }
  export { A as B };
  export function inner(b: B): void;
}
declare namespace other {
  interface C { c: number }
  export { C as B };
  export function past(b: B): void;
}
declare namespace third {
  type Nothing = never;
  export { Nothing as B };
  export function outer(b: B): void;
}
"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower(&module, &gctx);
    let text = printed(&lowered);
    assert_lines(
        &text,
        &[
            "  inner(b: B) throws;",
            "  past(b: .B) throws;",
            "  type B = C;",
            "  outer(b: B) throws;",
        ],
    );
    assert_eq!(text.matches("type ").count(), 1, "{text}");
    let nothing =
        "`export { Nothing as B }`: `Nothing` holds no value, so the alias is not lowered";
    for warning in [left_out("A", "B"), nothing.to_string()] {
        assert!(lowered.diagnostics.contains(&warning), "{warning}\n{text}");
    }
}

/// A name the namespace exports a type under is not in scope in it, as
/// TypeScript has it: what its members name by it is written past the
/// alias.
#[test]
fn a_renamed_type_shadows_nothing_its_namespace_names() {
    let text = ir(r#"
interface Outer { o: number }
declare namespace ns {
  interface Thing { t: number }
  interface Other { u: number }
  export { Thing as Outer, Other as Date };
  export function use(o: Outer, t: Thing, d: Date): void;
}
"#);
    assert_lines(
        &text,
        &[
            "  use(o: .Outer, t: Thing, d: .Date) throws;",
            "  type Outer = Thing;",
            "  type Date = Other;",
        ],
    );
}

/// Literals of more than one kind are one enum of them, an arm each in
/// the order written, which a write takes whole.
#[test]
fn literals_of_more_than_one_kind_are_one_enum() {
    let src = r#"
interface Options {
  mode: true | "x" | "y";
  digits?: "auto" | 0 | 1 | 2 | 3;
}
type Level = "low" | "high";
type Step = Level | 16 | -1 | false;
declare function step(by: Step, at?: 1 | "end" | null): Step;
"#;
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower(&module, &gctx);
    assert_eq!(lowered.diagnostics, [] as [&str; 0]);
    let text = printed(&lowered);
    assert_eq!(
        enum_arms(&text, "OptionsMode"),
        ["@js(true) True;", r#"@js("x") X;"#, r#"@js("y") Y;"#]
    );
    assert_eq!(
        enum_arms(&text, "OptionsDigits"),
        [r#"@js("auto") Auto;"#, "0;", "1;", "2;", "3;"]
    );
    assert_eq!(
        accessors(&text, "mode"),
        "get mode(): OptionsMode; set mode(value: OptionsMode);"
    );
    assert_eq!(
        accessors(&text, "digits"),
        "get digits(): OptionsDigits?; set digits(value: OptionsDigits);"
    );
    assert_eq!(
        constructors(&text, "Options"),
        ["@js(object = { mode = mode }) new(mode: OptionsMode);"]
    );
    // A set of string literals among them is its literals.
    assert_eq!(
        enum_arms(&text, "Step"),
        [
            r#"@js("low") Low;"#,
            r#"@js("high") High;"#,
            "16;",
            "-1;",
            "@js(false) False;"
        ]
    );
    assert_lines(
        &text,
        &[
            "step(by: Step): Step throws;",
            "step(by: Step, at: StepAt): Step throws;",
        ],
    );
    assert_eq!(enum_arms(&text, "StepAt"), ["1;", r#"@js("end") End;"#]);
    assert!(!text.contains("union"), "{text}");
}

/// What isn't literals alone reads as it did: one literal, a literal
/// beside a type, and both booleans.
#[test]
fn a_propertys_literals_are_the_enum_of_them() {
    let src = r#"
declare class Foo {}
interface Kept {
  kind: "text";
  size: number | "auto";
  on: Foo | true;
  both: boolean | "x";
  each: true | false | "x";
}
"#;
    let text = ir(src);
    for (name, lines) in [
        ("kind", "get kind(): KeptKind; set kind(value: KeptKind);"),
        ("size", "get size(): KeptSize; set size(value: KeptSize);"),
        ("on", "get on(): KeptOn; set on(value: KeptOn);"),
        ("both", "get both(): KeptBoth; set both(value: KeptBoth);"),
        ("each", "get each(): KeptEach; set each(value: KeptEach);"),
    ] {
        assert_eq!(accessors(&text, name), lines, "{text}");
    }
    assert_eq!(enum_arms(&text, "KeptKind"), [r#"@js("text") Text;"#]);
    assert!(!text.contains("args = ("), "{text}");
    assert_eq!(enum_arms(&text, "KeptOn"), ["Foo(Foo);", "Bool(bool);"]);
    for name in ["KeptBoth", "KeptEach"] {
        assert_eq!(enum_arms(&text, name), ["Bool(bool);", r#"@js("x") X;"#]);
    }
    assert_eq!(
        enum_arms(&text, "KeptSize"),
        ["F64(f64);", r#"@js("auto") Auto;"#]
    );
}

/// Number literals alone are one enum of them, as literals of more than
/// one kind are, so that one more literal of any kind is one more arm:
/// each is an arm with its literal, an integer of any size or a number
/// that is no integer, on an `i32` index.
#[test]
fn number_literals_alone_are_one_enum() {
    let text = ir(r#"
interface Kept {
  level: 0 | 1 | 2;
  wide: 1 | 5000000000;
  part: 0.5 | 0.25;
  auto: 0.5 | "auto";
}
"#);
    for (name, lines) in [
        (
            "level",
            "get level(): KeptLevel; set level(value: KeptLevel);",
        ),
        ("wide", "get wide(): KeptWide; set wide(value: KeptWide);"),
        ("part", "get part(): KeptPart; set part(value: KeptPart);"),
        ("auto", "get auto(): KeptAuto; set auto(value: KeptAuto);"),
    ] {
        assert_eq!(accessors(&text, name), lines, "{text}");
    }
    assert_eq!(enum_arms(&text, "KeptLevel"), ["0;", "1;", "2;"]);
    assert_eq!(enum_arms(&text, "KeptWide"), ["1;", "5000000000;"]);
    assert_eq!(enum_arms(&text, "KeptPart"), ["0.5;", "0.25;"]);
    assert_eq!(
        enum_arms(&text, "KeptAuto"),
        ["0.5;", r#"@js("auto") Auto;"#]
    );
    assert!(!text.contains(": i32") && !text.contains(": i64"), "{text}");
    assert!(!text.contains("widens"), "{text}");
}

#[test]
fn a_lone_literal_is_the_enum_of_it_in_every_position() {
    let text = ir(r#"
declare function c1(t: "screen"): void;
declare function c2(n: 3, b: true): void;
declare function kind(): "only";
type Lone = "only";
declare function named(l: Lone): Lone;
interface Opts { mode: "byob" }"#);
    assert_lines(
        &text,
        &[
            "c1(t: C1T) throws;",
            "c2(n: C2N, b: C2B) throws;",
            "kind(): KindResult throws;",
            "named(l: Lone): Lone throws;",
            "  get mode(): OptsMode;",
            "  set mode(value: OptsMode);",
        ],
    );
    assert_eq!(enum_arms(&text, "C1T"), [r#"@js("screen") Screen;"#]);
    assert_eq!(enum_arms(&text, "C2N"), ["3;"]);
    assert_eq!(enum_arms(&text, "C2B"), ["@js(true) True;"]);
    assert_eq!(enum_arms(&text, "Lone"), [r#"@js("only") Only;"#]);
    // An object constructor fills it, as the one value it takes.
    assert_eq!(
        constructors(&text, "Opts"),
        [r#"@js(object = { mode = "byob" }) new();"#]
    );
    assert!(!text.contains("args = ("), "{text}");
}

#[test]
fn a_lone_literal_inside_a_type_argument_is_the_enum_of_it() {
    // Only the argument itself is a value of its parameter's bound.
    let text = ir(r#"
type G<X> = X;
declare class Holder<T> { value: T; }
declare function lead(x: Promise<"a">): void;
declare function named(x: G<Promise<"a">>): void;
declare function list(x: G<"a"[]>): void;
declare function held(x: Holder<"a">): void;"#);
    assert_lines(
        &text,
        &[
            "lead(x: future<LeadX>) throws;",
            "named(x: future<NamedX>) throws;",
            "list(x: arr<ListX>) throws;",
            "held(x: Holder<Str>) throws;",
        ],
    );
}

#[test]
fn an_overload_whose_variants_are_anothers_is_dropped() {
    let text = ir("
declare class D {
  constructor(value: number | string | D);
  constructor(value: number | string);
  f(x: number | string): void;
  f(x: number | boolean): void;
}");
    assert_lines(&text, &["  new(value: DValue) throws;"]);
    assert_eq!(text.matches("new(").count(), 1, "{text}");
    // Neither holds the other's arms, so both stay.
    assert_lines(
        &text,
        &["  f(x: F64OrStr) throws;", "  f(x: F64OrBool) throws;"],
    );
}

#[test]
fn an_overload_past_the_variant_limit_is_no_variant_of_another() {
    // 2^13 variants, past `MAX_VARIANTS`: none are enumerated, which
    // makes them no subset of another overload's.
    let text = ir("
declare class D {
  f(p0: number | string, p1: number | string, p2: number | string, p3: number | string, p4: number | string, p5: number | string, p6: number | string, p7: number | string, p8: number | string, p9: number | string, p10: number | string, p11: number | string, p12: number | string): void;
  f(p0: number | boolean): void;
}");
    assert_eq!(text.matches("  f(").count(), 2, "{text}");
}

#[test]
fn an_accessor_pair_that_is_no_field_is_two_methods() {
    let text = ir("
declare class CSSStyleDeclaration {}
declare class Styled {
  get style(): CSSStyleDeclaration;
  set style(value: string);
  get wide(): string;
  set wide(value: string | number);
  get maybe(): CSSStyleDeclaration | null;
  set maybe(value: CSSStyleDeclaration);
  get same(): string | null;
  set same(value: string | null);
  static get level(): number;
  static set level(value: string);
  getTaken(): void;
  get taken(): string;
  set taken(value: number);
}");
    // A setter of another type than its getter's, wider or without its
    // `null`, writes no field the getter reads: the pair is two methods of
    // the property.
    assert!(
        text.contains(
            "  @js(getter, name = \"style\")\n  getStyle(): CSSStyleDeclaration;\n  \
             @js(setter, name = \"style\")\n  setStyle(value: str);"
        ),
        "{text}"
    );
    assert_lines(
        &text,
        &[
            "  getWide(): str;",
            "  setWide(value: StyledWide);",
            "  getMaybe(): CSSStyleDeclaration!;",
            "  setMaybe(value: CSSStyleDeclaration);",
            "  static getLevel(): f64;",
            "  static setLevel(value: str);",
            "  setTaken(value: f64);",
        ],
    );
    // A pair that is one field is a property.
    assert_eq!(
        accessors(&text, "same"),
        "get same(): str!; set same(value: str!);"
    );
    assert!(
        !text.contains("get style") && !text.contains("set wide"),
        "{text}"
    );
    // A method of the name is numbered as any other conflict is.
    assert_lines(&text, &["  getTaken() throws;", "  getTaken2(): str;"]);
}

#[test]
fn a_provided_classs_accessor_pair_that_is_no_field_is_two_methods() {
    let text = ir_providing(
        "declare class Style {}",
        "export declare class A { get style(): Style; set style(v: string); }",
    );
    assert_lines(
        &text,
        &[
            r#"  @js(getter, name = "style")"#,
            "  getStyle(): Style;",
            r#"  @js(setter, name = "style")"#,
            "  setStyle(value: str);",
        ],
    );
}

#[test]
fn a_pair_whose_types_are_one_however_spelled_is_one_field() {
    let text = ir("
type Cb = (x: number) => void;
declare class A {
  get cb(): Cb;
  set cb(v: (x: number) => void);
}");
    // The getter keeps the alias, and the setter its expansion.
    assert_eq!(
        accessors(&text, "cb"),
        "get cb(): Cb; set cb(value: fn(f64));"
    );
}

#[test]
fn an_accessor_pair_apart_keeps_its_other_js_entries() {
    let src = "ir 1;\nclass A {\n  @js(let ctl = AbortController.new(), cancel = ctl.abort)\n  get p(): future<str>;\n  set p(value: f64);\n}";
    let mut ir = ts_gen_abi::text::parse(src).unwrap();
    let ts_gen_abi::ir::Decl::Class(c) = &mut ir.items[0] else {
        panic!("no class in {src}");
    };
    super::callables::accessors_apart(&mut c.members, &|_, _| false, &mut Vec::new());
    let text = ts_gen_abi::text::print(&ir);
    assert_lines(
        &text,
        &[
            r#"  @js(getter, name = "p", let ctl = AbortController.new(), cancel = ctl.abort)"#,
            "  getP(): future<str>;",
        ],
    );
}

#[test]
fn a_constant_setter_stays_a_setter_beside_a_pair_that_is_no_field() {
    let text = ir_providing(
        "interface Foo { a: string; } interface Bar { b: string; }",
        r#"export declare class A { get p(): Foo | Bar | "auto"; set p(v: Foo | Bar | "auto"); }"#,
    );
    // A setter of a constant writes no value of the field's: it is no
    // part of the pair the two methods are.
    assert_lines(
        &text,
        &[
            r#"  @js(getter, name = "p")"#,
            "  getP(): AP;",
            "  setP(value: Foo);",
            "  setP(value: Bar);",
            r#"  @js(args = ("auto"))"#,
            "  set p();",
        ],
    );
    assert!(!text.contains("setP()"), "{text}");
}

#[test]
fn a_construct_signatures_instance_reads_its_type_parameter_as_the_constructor_does() {
    let out = ir("interface Stub<T> { value: T; }
         interface Shape { a: string; }
         declare const rpcStub: { new <T>(value: T): Stub<T> };
         declare const bounded: { new <U extends Shape>(value: U): Stub<U> };
         declare const boxed: { new <T>(value: T): { value: T; get(): T } };");
    assert!(
        out.contains("class rpcStub implements Stub<Any> {\n  new(value: Any) throws;\n  get value(): Any;\n  set value(value: Any);\n}"),
        "{out}"
    );
    assert!(
        out.contains("class bounded implements Stub<Shape> {\n  new(value: Shape) throws;\n  get value(): Shape;\n  set value(value: Shape);\n}"),
        "{out}"
    );
    assert!(
        out.contains(
            "class boxed {\n  new(value: Any) throws;\n  get value(): Any;\n  set value(value: Any);\n  get(): Any throws;\n}"
        ),
        "{out}"
    );
    assert!(
        !out.contains("class T ") && !out.contains("class U "),
        "{out}"
    );
}

/// JS has a value by the names its namespace exports it under.
#[test]
fn a_namespaces_value_is_bound_by_the_names_it_is_exported_under() {
    let text = ir(r#"
declare namespace ns {
  function foo(): void;
  function foo(a: string): void;
  const count: number;
  let both: number;
  class Local { constructor(); static make(): Local; }
  function own(): void;
  export { foo as bar, foo as baz, count as total, both, both as either, Local as Public, own };
  export function use(l: Local): Local;
}
"#);
    assert_lines(
        &text,
        &[
            "  bar() throws;",
            "  bar(a: str) throws;",
            "  baz() throws;",
            "  baz(a: str) throws;",
            "  get total(): f64;",
            "  get both(): f64;",
            "  set both(value: f64);",
            "  get either(): f64;",
            "  set either(value: f64);",
            "  @js(name = \"Public\")",
            "  class Local {",
            "  own() throws;",
            "  use(l: Local): Local throws;",
            "  type Public = Local;",
        ],
    );
    assert!(!text.contains("foo") && !text.contains("count"), "{text}");
}

/// A literal argument is its enum in either order of the declarations,
/// and the sets a parameter is `in` are listed as their uses are written.
#[test]
fn a_keys_sets_are_listed_in_the_order_they_are_used() {
    let later = r#"interface Later<W extends "p" | "q" = "q"> { w: W }"#;
    let first = r#"interface First<V extends Later<"p">> { v: V }"#;
    let text = ir(&format!("{first}\n{later}"));
    assert_lines(
        &text,
        &[
            "interface First<V: Later<P>> {",
            "interface Later<W in (POrQ, P, Q) = Q> {",
        ],
    );
    let text = ir(&format!("{later}\n{first}"));
    assert_lines(
        &text,
        &[
            "interface First<V: Later<P>> {",
            "interface Later<W in (POrQ, Q, P) = Q> {",
        ],
    );
}

/// A declaration with an `export` of its own has that name as well.
#[test]
fn a_namespaces_exported_value_keeps_its_name_beside_another() {
    let text = ir(r#"
declare namespace ns {
  export { k as kk, foo as bar, Own as Other };
  export function foo(): void;
  export const k: number;
  export class Own { constructor(); }
}
"#);
    let members = "  foo() throws;\n  bar() throws;\n  get k(): f64;\n  get kk(): f64;\n";
    assert!(text.contains(members), "{text}");
    assert_lines(&text, &["  class Own {", "  type Other = Own;"]);
    assert!(!text.contains("@js(name"), "{text}");
}

/// JS has a nested namespace by the name its namespace exports it under,
/// as it has the function merged with it.
#[test]
fn a_nested_namespace_is_bound_by_the_name_it_is_exported_under() {
    let text = ir(r#"
declare namespace ns {
  namespace Inner { function f(): void; interface Opts { a: string } }
  function make(): void;
  namespace make { const v: number; }
  export { Inner as Outer, make as create };
}
declare function use(o: ns.Outer.Opts): void;
"#);
    assert_lines(
        &text,
        &[
            "  @js(name = \"Outer\")",
            "  namespace Inner {",
            "  create() throws;",
            "  @js(name = \"create\")",
            "  namespace make {",
            "use(o: ns.Inner.Opts) throws;",
        ],
    );
}

/// A block with an export list keeps a function or variable it doesn't
/// export to itself: JS has no such member.
#[test]
fn a_namespaces_unexported_value_is_not_bound() {
    let text = ir(r#"
declare namespace ns {
  function hidden(): void;
  const secret: number;
  function shown(): void;
  export { shown };
}
declare namespace ns {
  function open(): void;
}
"#);
    assert_lines(&text, &["  shown() throws;", "  open() throws;"]);
    assert!(
        !text.contains("hidden") && !text.contains("secret"),
        "{text}"
    );
}

#[test]
fn an_enum_of_one_owner_is_named_for_it() {
    let kv = "interface Kv { delete(keys: string | string[]): void; get(): string | Blob; }\n";
    let alone = ir(kv);
    assert_lines(
        &alone,
        &[
            "  delete(keys: KvKeys) throws;",
            "  get(): KvGetResult throws;",
        ],
    );
    // A use of another union under the same name, in another owner,
    // renames neither.
    let beside = ir(&format!(
        "{kv}interface Other {{ keys: string | number; get(): number | Blob; }}\n"
    ));
    assert_lines(
        &beside,
        &[
            "  delete(keys: KvKeys) throws;",
            "  get(): KvGetResult throws;",
            "  get keys(): OtherKeys;",
            "  get(): OtherGetResult throws;",
        ],
    );
    assert_eq!(enum_arms(&alone, "KvKeys"), enum_arms(&beside, "KvKeys"));
}

#[test]
fn a_union_of_several_owners_is_an_enum_of_each() {
    // The same union under the same name links no two owners' uses: each
    // is its own owner's enum.
    let text = ir(r#"
interface Kv { delete(keys: string | string[]): void; }
interface Other { remove(keys: string | string[]): void; }
"#);
    assert_lines(
        &text,
        &[
            "  delete(keys: KvKeys) throws;",
            "  remove(keys: OtherKeys) throws;",
        ],
    );
    assert_eq!(enums(&text), ["KvKeys", "OtherKeys"], "{text}");
}

#[test]
fn a_functions_enums_are_named_for_it() {
    let text = ir(r#"
declare class Blob {}
declare function connect(address: string | Blob): number | Blob;
interface Shape { kind: string | number; getResult(): string | Blob; }
"#);
    assert_lines(
        &text,
        &[
            "connect(address: ConnectAddress): ConnectResult throws;",
            "  get kind(): ShapeKind;",
            // A method named a result isn't one twice.
            "  getResult(): ShapeGetResult throws;",
        ],
    );
}

#[test]
fn an_owners_enum_beside_a_declaration_of_its_name_is_a_kind() {
    let kv = "interface Kv { keys: string | string[]; list(): string | number; }\n";
    assert_lines(
        &ir(kv),
        &["  get keys(): KvKeys;", "  list(): KvListResult throws;"],
    );
    // A declaration of exactly the enum's name renames it.
    let declared = ir(&format!(
        "{kv}interface KvKeys {{ a: string }}\ninterface KvListResult {{ a: string }}\n"
    ));
    assert_lines(
        &declared,
        &[
            "  get keys(): KvKeysKind;",
            "  list(): KvListResultKind throws;",
        ],
    );
    // And one of that name too leaves the enum to its arms.
    let both = ir(&format!(
        "{kv}interface KvKeys {{ a: string }}\ninterface KvKeysKind {{ a: string }}\n"
    ));
    assert_lines(&both, &["  get keys(): StrOrStrArray;"]);
}

#[test]
fn two_unions_of_one_owner_under_one_name_are_named_for_their_methods() {
    let text = ir(r#"
declare class Blob {}
interface Store {
  put(value: string | Blob): void;
  add(value: number | Blob): void;
}
"#);
    assert_lines(
        &text,
        &[
            "  put(value: StorePutValue) throws;",
            "  add(value: StoreAddValue) throws;",
        ],
    );
}

#[test]
fn a_union_inside_another_of_its_use_is_named_for_its_arms() {
    let text = ir(r#"
interface Nest {
  to: string | (string | number)[];
}
interface Flat {
  keys: (boolean | number)[];
  list(): Promise<string | (boolean | number)[]>;
}
type Tree<X = boolean> = X | (X | string)[];
interface Leaf {
  tree: Tree;
}
"#);
    assert_lines(
        &text,
        &[
            "  get to(): NestTo;",
            "enum NestTo {",
            "  StrOrF64Array(arr<StrOrF64>);",
            "  get keys(): arr<FlatKeys>;",
            "  list(): future<FlatListResult>;",
            "  BoolOrF64Array(arr<BoolOrF64>);",
            "  get tree(): Tree;",
            "enum Tree {",
        ],
    );
    assert!(
        text.contains("enum Tree {\n  Bool(bool);\n  BoolOrStrArray(arr<BoolOrStr>);\n}"),
        "{text}"
    );
}

#[test]
fn two_unions_at_one_path_are_named_for_their_arms() {
    let text = ir(r#"
interface Over {
  m(a: string): string | number;
  m(a: number): number | boolean;
}
"#);
    assert_lines(
        &text,
        &[
            "  m(a: str): StrOrF64 throws;",
            "  m(a: f64): F64OrBool throws;",
        ],
    );
}

#[test]
fn a_utility_reads_the_members_of_a_generic_alias() {
    let out = ir("type T1<A> = A | undefined;
         type Both<A, B = string> = A | B | null;
         interface I<A> {
           a(x: NonNullable<T1<A> | null>): void;
           b(): NonNullable<T1<string>>;
           c(x: Exclude<T1<A>, undefined>): void;
           d(): NonNullable<Both<A, number>>;
           e(): T1<A>;
           f(): NonNullable<Both<number>>;
         }");
    for line in [
        "a(x: A) throws;",
        "b(): str throws;",
        "c(x: A) throws;",
        "d(): IDResult throws;",
        "e(): A? throws;",
        "f(): IFResult throws;",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
    assert!(
        !out.contains("a() throws;") && !out.contains("c() throws;"),
        "{out}"
    );
}

#[test]
fn a_utility_is_named_for_its_spelling_whatever_shares_its_members() {
    let out = ir("interface Kv { id: string; name: string }
         interface Queue { id: string; size: number }
         type Id = Pick<Kv, \"id\">;
         declare function a(x: Pick<Kv, \"id\">, y: Pick<Queue, \"id\">): void;
         declare function b(x: Pick<Queue, \"id\">, y: Omit<Kv, \"name\">): Id;");
    for line in [
        "a(x: PickKvId, y: PickQueueId) throws;",
        "b(x: PickQueueId, y: OmitKvName): Id throws;",
        "interface Id {",
        "interface PickKvId {",
        "interface PickQueueId {",
        "interface OmitKvName {",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
}

#[test]
fn an_inline_object_type_is_no_evaluation_of_its_declaration() {
    let kv = "interface Kv { id: string; name: string }";
    let after = ir(&format!(
        "{kv}\ndeclare function f(a: Pick<Kv, \"id\">, b: {{ id: string }}): void;"
    ));
    let before = ir(&format!(
        "{kv}\ndeclare function f(b: {{ id: string }}, a: Pick<Kv, \"id\">): void;"
    ));
    assert!(after.contains("f(a: PickKvId, b: FB) throws;"), "{after}");
    assert!(before.contains("f(b: FB, a: PickKvId) throws;"), "{before}");
}

#[test]
fn a_utility_is_declared_beside_what_it_spells_wherever_it_is_used() {
    let base = "interface D { a: string; b: number }
         declare namespace N { function f(): Partial<D>; }";
    let alone = ir(base);
    let added = ir(&format!("{base}\ntype T = (x: Partial<D>) => void;"));
    for out in [&alone, &added] {
        assert!(out.contains("f(): PartialD throws;"), "{out}");
        assert_eq!(out.matches("interface PartialD").count(), 1, "{out}");
        assert!(out.contains("\ninterface PartialD {"), "{out}");
    }
    assert!(added.contains("type T = fn(PartialD);"), "{added}");

    let inner = ir("declare namespace N {
           interface D { a: string }
           namespace M { function f(): Partial<D>; }
           function g(): Partial<D>;
         }
         interface D { b: string }
         declare function h(): Partial<D>;");
    assert!(inner.contains("\n  interface PartialD {"), "{inner}");
    assert!(inner.contains("f(): PartialD throws;"), "{inner}");
    assert!(inner.contains("g(): PartialD throws;"), "{inner}");
    assert_eq!(inner.matches("interface PartialD").count(), 2, "{inner}");
}

#[test]
fn a_utility_stays_where_each_name_of_its_members_is_in_scope() {
    let out = ir(r#"
declare module "dep" { export interface X { x: string } }
declare module "m" {
  import { X } from "dep";
  global { interface Box<T> { value: T; label: string } }
  export namespace N { function f(): Partial<Box<X>>; }
}
"#);
    assert_lines(
        &out,
        &[
            "    f(): PartialBoxX throws;",
            "    interface PartialBoxX {",
            "      get value(): X?;",
        ],
    );
}

/// A name made of parts keeps the boundary of each word of each part: a
/// part in capitals is its words in upper camel case, and a JS name with
/// a lowercase letter is joined as it is written.
#[test]
fn a_made_up_name_keeps_the_boundaries_of_its_parts() {
    let out = ir(r#"
interface Node {
  readonly ELEMENT_NODE: 1;
  readonly MAX: 2 | 3;
  innerHTML: "x" | number;
  readonly code: "NOT_FOUND" | "BGRA" | "UTF-8" | "deflate-raw" | "";
  bind(target: "TEXTURE_2D"): void;
  bind(target: "MAX_COMBINED_UNIFORM_BLOCKS", index: number): void;
}
interface WebGL { readonly MAX: 1 | 2; }
declare function load(from: URL | Blob | "NOT_FOUND"): void;
type VideoPixelFormat = "BGRA" | "";
"#);
    assert_lines(
        &out,
        &[
            "  get ELEMENT_NODE(): NodeElementNode;",
            "enum NodeElementNode {",
            "  get MAX(): NodeMax;",
            "enum NodeMax {",
            "  get innerHTML(): NodeInnerHTML;",
            "  @js(\"NOT_FOUND\") NotFound;",
            "  @js(\"BGRA\") BGRA;",
            "  @js(\"UTF-8\") Utf8;",
            "  @js(\"deflate-raw\") DeflateRaw;",
            "  @js(\"\") Empty;",
            "  bind(target: TargetTexture2d) throws;",
            "  bind(target: TargetMaxCombinedUniformBlocks, index: f64) throws;",
            "  @js(\"TEXTURE_2D\") Texture2d;",
            "  get MAX(): WebGLMax;",
            "enum WebGLMax {",
            "  URL(URL);",
            "enum VideoPixelFormat {",
        ],
    );
    for hidden in ["ELEMENTNODE", "NOTFOUND", "UTF8", "GLMAX", "TEXTURE2D"] {
        assert!(!out.contains(hidden), "`{hidden}` in\n{out}");
    }
}

/// An owner is a part of the name made up for what it holds, and is
/// spelled as one wherever the name is made: a JS name with a separator
/// has its words joined, and a name made up before is as it is.
#[test]
fn an_owner_is_a_part_of_the_name_made_up_for_what_it_holds() {
    let out = ir(r#"
interface Ai_Cf_Model_Messages_1 {
  messages: { role: string; content: { type: string }[] }[];
  run(options: { seed: number }): { text: string };
}
type Ai_Cf_Model_Output = { response: string } | string;
type Row = { id: string };
type Ai_Cf_Model_Rows = { id: string }[];
type Ai_Cf_Model_Of<T> = { value: T; kind: "a" | "b" };
type Ai_Cf_Model_Op = "eq" | "ne";
type Ai_Cf_Model_Each<T> = { [K in keyof T]: T[K] | null };
interface Ai_Cf_Model_Use {
  each: Ai_Cf_Model_Each<Row>;
  of: Partial<Ai_Cf_Model_Of<string>>;
  by: { [Op in Ai_Cf_Model_Op]?: string } | { is: string };
  kind: Ai_Cf_Model_Of<number>["kind"];
}
"#);
    assert_lines(
        &out,
        &[
            "interface Ai_Cf_Model_Messages_1 {",
            "  get messages(): arr<AiCfModelMessages1Messages>;",
            "interface AiCfModelMessages1Messages {",
            "  get content(): arr<AiCfModelMessages1MessagesContent>;",
            "interface AiCfModelMessages1MessagesContent {",
            "  run(options: AiCfModelMessages1Options): AiCfModelMessages1RunReturn throws;",
            "interface AiCfModelOutputObject {",
            "  get of(): PartialAiCfModelOfString;",
            "interface AiCfModelOpMap {",
            "  get each(): AiCfModelEachRow;",
            "interface AiCfModelRowsItem {",
            "enum AiCfModelUseKind {",
        ],
    );
    // The names of the source alone hold a separator.
    let separated: Vec<&str> = out
        .lines()
        .filter_map(|l| {
            ["interface ", "enum ", "type "]
                .iter()
                .find_map(|kind| l.strip_prefix(kind))
        })
        .filter_map(|rest| rest.split([' ', '<']).next())
        .filter(|name| name.contains('_'))
        .collect();
    assert_eq!(
        separated,
        [
            "Ai_Cf_Model_Messages_1",
            "Ai_Cf_Model_Of",
            "Ai_Cf_Model_Op",
            "Ai_Cf_Model_Use",
            "Ai_Cf_Model_Output",
            "Ai_Cf_Model_Rows",
        ],
        "{out}"
    );
}

/// A name made up for an owner with a separator is the name of a
/// declaration, or one made up for another owner, once its words are
/// joined. The declaration keeps its name, and of two made up, of other
/// members, the later is numbered.
#[test]
fn a_made_up_name_of_a_respelled_owner_takes_no_name_there_is() {
    let out = ir(r#"
interface Ai_Cf_X {
  messages: { a: string };
  run(options: { seed: number }): { text: string };
  content: string | { text: string };
  kind: string | number;
  list: { id: string }[];
}
interface AiCfXMessages { real: string }
interface AiCfXOptions { real: string }
interface AiCfXRunReturn { real: string }
interface AiCfXContent { real: string }
interface AiCfXKind { real: string }
type AiCfXList = { real: string };

interface Ai_Cf_Y {
  messages: { a: string };
  run(options: { seed: number }): void;
  content: string | { text: string };
}
interface AiCfY {
  messages: { b: number };
  run(options: { other: number }): void;
  content: number | { text: number };
}
type Ai_Cf_W = { a: string }[];
type AiCfW = { b: string }[];

interface Ai_Cf_Z { messages: { a: string } }
interface AiCfZ { messages: { a: string } }
"#);
    assert_lines(
        &out,
        &[
            // Beside the declarations of its names.
            "  get messages(): AiCfXMessages2;",
            "  run(options: AiCfXRunOptions): AiCfXRunReturn2 throws;",
            "  get content(): AiCfXContentKind;",
            "  AiCfXContentObject(AiCfXContentObject);",
            "  get kind(): StrOrF64;",
            "  get list(): arr<AiCfXListItem>;",
            // Beside the names made up for another owner.
            "  get messages(): AiCfYMessages;",
            "  get messages(): AiCfYMessages2;",
            "  run(options: AiCfYOptions) throws;",
            "  run(options: AiCfYRunOptions) throws;",
            "  AiCfYContent(AiCfYContent);",
            "  AiCfYContentObject(AiCfYContentObject);",
            "type Ai_Cf_W = arr<AiCfWItem>;",
            "type AiCfW = arr<AiCfWItem2>;",
        ],
    );
    for declared in [
        "AiCfXMessages",
        "AiCfXOptions",
        "AiCfXRunReturn",
        "AiCfXContent",
        "AiCfXKind",
        "AiCfXList",
    ] {
        let line = format!("interface {declared} {{");
        assert_eq!(out.matches(&line).count(), 1, "{declared} in\n{out}");
        assert!(
            out.contains(&format!("{line}\n  @js(object = {{ real = real }})")),
            "{declared} in\n{out}"
        );
    }
    // The same members under one name are one dictionary, as of one owner.
    assert_eq!(out.matches("  get messages(): AiCfZMessages;").count(), 2);
    assert_eq!(out.matches("interface AiCfZMessages").count(), 1);
}

/// The arms of one enum are kept apart by their words, which is all a
/// generator that recases them reads: `GET` and `Get` are one arm to it.
/// The first of its words keeps its name and a later one its spelling,
/// before the next number that no arm's words have. An arm of a number is
/// that number.
#[test]
fn the_arms_of_an_enum_are_kept_apart_by_their_words() {
    let out = ir(r#"
type Method = "GET" | "get" | "Get" | "g-e-t";
type Enc = "utf8" | "UTF8" | "utf-8" | "UTF-8";
type Before = "get2" | "GET" | "get";
type After = "GET" | "get" | "get2";
declare enum Verb { GET = "GET", get = "get", Get = "Get" }
declare class URL {}
declare class Url {}
interface Req {
  method: "GET" | "get" | string;
  status: 404 | "404" | -1 | 1 | "-1" | "one";
  target: URL | Url | "url";
  pick(of: Exclude<"GET" | "get" | "Get" | "x", "x">): void;
}
"#);
    let arms = |name: &str| -> Vec<String> {
        let arm = |l: String| l.rsplit(' ').next().unwrap().to_string();
        enum_arms(&out, name).into_iter().map(arm).collect()
    };
    assert_eq!(arms("Method"), ["GET;", "Get2;", "Get3;", "GET4;"]);
    assert_eq!(arms("Enc"), ["Utf8;", "UTF82;", "Utf83;", "Utf84;"]);
    assert_eq!(arms("Before"), ["Get2;", "GET;", "Get3;"]);
    assert_eq!(arms("After"), ["GET;", "Get2;", "Get22;"]);
    assert_eq!(arms("Verb"), ["GET;", "Get2;", "Get3;"]);
    assert_eq!(arms("ReqMethod"), ["GET;", "Get2;", "Other(Str);"]);
    assert_eq!(
        arms("ReqStatus"),
        ["404;", "N404;", "-1;", "1;", "One;", "One2;"]
    );
    assert_eq!(arms("ReqTarget"), ["URL(URL);", "Url2(Url);", "Url3;"]);
    assert_eq!(arms("ReqOf"), ["GET;", "Get2;", "Get3;"]);
    // Each still binds the literal it is written as.
    assert_lines(
        &out,
        &[
            "  @js(\"GET\") GET;",
            "  @js(\"get\") Get2;",
            "  @js(\"Get\") Get3;",
            "  @js(\"g-e-t\") GET4;",
        ],
    );
}

/// The arms of an error enum are kept apart by their words too, and from
/// the `Error` one may end with.
#[test]
fn the_arms_of_an_error_enum_are_kept_apart_by_their_words() {
    let out = ir(r#"
declare class HTTPError {}
declare class HttpError {}
declare class ERROR {}
/** @throws {HTTPError | HttpError | ERROR} */
declare function f(): void;
"#);
    let arms: Vec<String> = enum_arms(&out, "HttpOrHttpOrErrorErr")
        .into_iter()
        .map(|l| l.rsplit(' ').next().unwrap().to_string())
        .collect();
    assert_eq!(
        arms,
        ["HTTPError(Str);", "HttpError2(Str);", "ERROR2(Str);"]
    );
}

/// A name made up is no declaration's by its words: beside an `interface
/// CfTLSClientAuth` the enum of `Cf`'s `tlsClientAuth` is a `Kind`, and
/// what has no other name is numbered. The declaration keeps its name.
#[test]
fn a_made_up_name_is_no_declarations_by_its_words() {
    let out = ir(r#"
declare class A {}
declare class B {}
interface Cf { tlsClientAuth: A | B }
interface CfTLSClientAuth { real: string }
interface Req {
  tlsOptions: { a: string };
  run(options: { seed: number }): { out: string };
}
interface ReqTLSOptions { real: string }
interface ReqOPTIONS { real: string }
interface ReqRunRETURN { real: string }
interface D { a: A }
declare function partial(d: Partial<D>): void;
interface PARTIALD { real: string }
/** @throws {TypeError} */
declare function f(): void;
interface TYPE_ERR { real: string }
type List = { item: string }[];
interface LISTITEM { real: string }
interface Map2 { a: A; b: B }
declare function look<K extends keyof Map2>(k: K): Map2[K];
interface MAP2KIND { real: string }
declare function pick<T extends "a" | "b" = "a" | "b">(of: T): void;
interface AORB { real: string }
"#);
    assert_lines(
        &out,
        &[
            "  get tlsClientAuth(): CfTlsClientAuthKind;",
            "enum CfTlsClientAuthKind {",
            "  get tlsOptions(): ReqTlsOptions2;",
            "interface ReqTlsOptions2 {",
            "  run(options: ReqRunOptions): ReqRunReturn2 throws;",
            "interface ReqRunOptions {",
            "interface ReqRunReturn2 {",
            "partial(d: PartialD2) throws;",
            "interface PartialD2 {",
            "f() throws TypeErr2;",
            "enum TypeErr2 {",
            "type List = arr<ListItem2>;",
            "interface ListItem2 {",
            "look<K in keyof Map2>(k: K): Map2[K] = Map2Kind2 throws;",
            "enum Map2Kind2 {",
        ],
    );
    for declared in [
        "CfTLSClientAuth",
        "ReqTLSOptions",
        "ReqOPTIONS",
        "ReqRunRETURN",
        "PARTIALD",
        "TYPE_ERR",
        "LISTITEM",
        "MAP2KIND",
        "AORB",
    ] {
        let line = format!("interface {declared} {{\n  @js(object = {{ real = real }})");
        assert_eq!(out.matches(&line).count(), 1, "{declared} in\n{out}");
    }
    // Nothing else has a name of those words.
    let names: Vec<&str> = out
        .lines()
        .filter_map(|l| l.strip_prefix("interface ").or(l.strip_prefix("enum ")))
        .filter_map(|l| l.split([' ', '<']).next())
        .collect();
    let mut used = ts_gen_abi::naming::Used::default();
    for name in &names {
        assert!(
            used.claim(name),
            "`{name}` is another's by its words in\n{out}"
        );
    }
}

/// A name that binds JS is as the source writes it, beside another of
/// its words too: two declarations, and two members, are a generator's to
/// tell apart.
#[test]
fn declarations_of_the_same_words_keep_their_names() {
    let out = ir(r#"
declare class URL { toJSON(): string; toJson(): string; }
declare class Url {}
interface HTMLThing { innerHTML: string; innerHtml: string }
interface HtmlThing { real: string }
type TLSAuth = "on" | "off";
type TlsAuth = URL | Url;
declare enum HTTPVerb { GET = 1, Get = 2 }
declare enum HttpVerb { A = "a" }
declare namespace NS { class X {} }
declare namespace Ns { class X {} }
declare function getURL(u: URL, U: Url): void;
declare function getUrl(): void;
"#);
    assert_lines(
        &out,
        &[
            "class URL {",
            "  toJSON(): str throws;",
            "  toJson(): str throws;",
            "class Url {}",
            "interface HTMLThing {",
            "  get innerHTML(): str;",
            "  get innerHtml(): str;",
            "interface HtmlThing {",
            "enum TLSAuth {",
            "enum TlsAuth {",
            "enum HTTPVerb: i32 {",
            "  GET = 1;",
            "  Get = 2;",
            "enum HttpVerb {",
            "namespace NS {",
            "namespace Ns {",
            "getURL(u: URL, U: Url) throws;",
            "getUrl() throws;",
        ],
    );
}

/// Two names made up that are one by their words are kept apart: uses
/// of one owner that ask for it with the same arms are one enum, with
/// other arms none has it, and a later dictionary is numbered.
#[test]
fn made_up_names_of_the_same_words_are_kept_apart() {
    let out = ir(r#"
declare class A {}
declare class B {}
interface Two { innerHTML: A | B; innerHtml: A | string }
interface Same { innerHTML: A | B; innerHtml: A | B }
interface Hoist { innerHTML: { a: string }; innerHtml: { b: string } }
declare function f(x: "inner-html" | A, y: "innerHTML" | A): void;
"#);
    assert_lines(
        &out,
        &[
            "  get innerHTML(): AOrB;",
            "  get innerHtml(): AOrStr;",
            "  get innerHTML(): SameInnerHTML;",
            "  get innerHtml(): SameInnerHTML;",
            "  get innerHTML(): HoistInnerHTML;",
            "  get innerHtml(): HoistInnerHtml2;",
            "f(x: FX, y: FY) throws;",
        ],
    );
    assert_eq!(out.matches("enum SameInner").count(), 1, "{out}");
    let names: Vec<&str> = out
        .lines()
        .filter_map(|l| l.strip_prefix("interface ").or(l.strip_prefix("enum ")))
        .filter_map(|l| l.split([' ', '<']).next())
        .collect();
    let mut used = ts_gen_abi::naming::Used::default();
    for name in &names {
        assert!(
            used.claim(name),
            "`{name}` is another's by its words in\n{out}"
        );
    }
}

/// A lib's names are declarations' to a name made up, by their words as
/// by their spelling.
#[test]
fn a_made_up_name_is_no_lib_names_by_its_words() {
    let opts = Options {
        with: vec![ts_gen_abi::text::parse(crate::STD_IR).unwrap()],
        ..Options::default()
    };
    let out = ir_with(
        r#"
declare class A {}
declare class B {}
interface Dat { aView: A | B }
interface Reg { EXP: A | string }
"#,
        &opts,
    );
    assert_lines(
        &out,
        &[
            // `DataView` and `RegExp` are the lib's.
            "  get aView(): DatAViewKind;",
            "  get EXP(): RegExpKind;",
        ],
    );
}

/// A value renamed beside a type of its name, and a parameter made up,
/// are no other value's or parameter's by their words.
#[test]
fn a_made_up_value_is_no_other_values_by_its_words() {
    let out = ir(r#"
declare class URL {}
declare const URL: URL;
declare const Url: number;
interface Headers { "x-b3": string; xB3: string; X_B3: number }
"#);
    assert_lines(
        &out,
        &[
            "@js(name = \"URL\")",
            "get url2(): URL;",
            "get Url(): f64;",
            "  @js(object = { \"x-b3\" = xb32, xB3 = xB3, X_B3 = X_B3 })",
            "  new(xb32: str, xB3: str, X_B3: f64);",
        ],
    );
}

/// A warning names what the source wrote, a member or a parameter as it
/// is spelled, and not the part of a made-up name it is.
#[test]
fn a_warning_names_a_member_as_the_source_writes_it() {
    let (module, gctx) = crate::parse_source(
        r#"
declare class URL {}
interface Scope {
  URL: typeof URL;
  innerHTML: typeof URL;
  get_it(MY_PARAM: typeof URL): typeof URL;
}
interface Box<T> {
  URL: T | string;
  fetch_it(MY_PARAM: T | number): T | boolean;
}
declare function top_fn<T>(MY_PARAM: T | number, other: typeof URL): T | boolean;
declare const MY_CONST: typeof URL;
type MY_ALIAS = { a: typeof URL };
"#,
        None,
    )
    .unwrap();
    let lowered = lower(&module, &gctx);
    let at: Vec<&str> = lowered
        .diagnostics
        .iter()
        .filter_map(|d| d.split('`').nth(1))
        .collect();
    assert_eq!(
        at,
        [
            "Scope.URL",
            "Scope.innerHTML",
            "Scope.get_it",
            "Scope.get_it.MY_PARAM",
            "top_fn.other",
            "MY_CONST",
            "MY_ALIAS.a",
            "Box.URL",
            "Box.fetch_it.MY_PARAM",
            "Box.fetch_it",
            "top_fn.MY_PARAM",
            "top_fn",
        ],
        "{:#?}",
        lowered.diagnostics
    );
}

/// A warning at a parameter names the callable it is one of, a function
/// or `Owner.method`, and then the parameter: its own name alone is of
/// nothing the source declares. Both passes that warn of one say so, the
/// lowering of its type (`typeof URL`) and the naming of its union's
/// enum (`T | number`).
#[test]
fn a_warning_at_a_parameter_names_its_callable() {
    let (module, gctx) = crate::parse_source(
        r#"
declare class URL {}
declare function walk(node: typeof URL, ...rest: (typeof URL)[]): void;
declare function node(node: typeof URL): void;
declare function put<T>(put: T | number): void;
interface Tree {
  walk(node: typeof URL, ...rest: (typeof URL)[]): void;
  Tree(node: typeof URL): void;
}
declare class Graph {
  constructor(node: typeof URL);
  static of(node: typeof URL): void;
}
interface Box<T> {
  put(node: T | number): void;
  Box(node: T | string): void;
}
"#,
        None,
    )
    .unwrap();
    let lowered = lower(&module, &gctx);
    let mut at: Vec<&str> = lowered
        .diagnostics
        .iter()
        .filter_map(|d| d.split('`').nth(1))
        .collect();
    at.sort_unstable();
    at.dedup();
    assert_eq!(
        at,
        [
            "Box.Box.node",
            "Box.put.node",
            "Graph.new.node",
            "Graph.of.node",
            "Tree.Tree.node",
            "Tree.walk.node",
            "Tree.walk.rest",
            "node.node",
            "put.put",
            "walk.node",
            "walk.rest",
        ],
        "{:#?}",
        lowered.diagnostics
    );
}

/// A warning at a type parameter, of its bound or its default, names
/// what declares it the same way: a type, a function or `Owner.method`.
#[test]
fn a_warning_at_a_type_parameter_names_what_declares_it() {
    let (module, gctx) = crate::parse_source(
        r#"
declare class URL {}
declare function pick<T = typeof URL>(): void;
interface Tree<T = typeof URL> {
  walk<T = typeof URL>(): void;
}
declare class Graph<T = typeof URL> {
  static of<T = typeof URL>(): void;
}
"#,
        None,
    )
    .unwrap();
    let lowered = lower(&module, &gctx);
    let mut at: Vec<&str> = lowered
        .diagnostics
        .iter()
        .filter_map(|d| d.split('`').nth(1))
        .collect();
    at.sort_unstable();
    at.dedup();
    assert_eq!(
        at,
        ["Graph.T", "Graph.of.T", "Tree.T", "Tree.walk.T", "pick.T"],
        "{:#?}",
        lowered.diagnostics
    );
}

#[test]
fn an_index_signature_keeps_a_method_it_is_keyed_as() {
    let text = ir(r#"
interface W { [key: string]: any; at(key: string): number; }
interface X { at(key: string): string; setAt(key: string, value: string): void; [key: string]: any; }
"#);
    let w = text.split("interface X").next().unwrap();
    assert_lines(
        w,
        &[
            "  atIndex(key: str): Any?;",
            "  setAt(key: str, value: Any);",
            "  at(key: str): f64 throws;",
        ],
    );
    let x = text.split("interface X").nth(1).unwrap();
    assert_lines(
        x,
        &[
            "  at(key: str): str throws;",
            "  setAt(key: str, value: str) throws;",
            "  atIndex(key: str): Any?;",
            // No method has this key: an overload of the name.
            "  setAt(key: str, value: Any);",
        ],
    );
    assert!(!text.contains("name ="), "{text}");
    assert_eq!(text.matches("@js(index)").count(), 4, "{text}");
}

#[test]
fn an_index_signature_renamed_takes_its_other_key_with_it() {
    let text = ir(r#"
interface O3 { at(key: string): number; [key: string]: any; [i: number]: any; }
interface O4 { [i: number]: any; [key: string]: any; at(key: string): number; }
"#);
    for o in text.split("interface ").skip(1) {
        assert_lines(
            o,
            &[
                "  at(key: str): f64 throws;",
                "  atIndex(key: str): Any?;",
                "  atIndex(i: u32): Any?;",
                "  setAt(key: str, value: Any);",
                "  setAt(i: u32, value: Any);",
            ],
        );
        assert!(!o.contains("  at(i: u32)"), "{o}");
    }
}

#[test]
fn a_static_index_signature_is_static_element_access() {
    let text = ir("declare class Stat { static [key: string]: number; [i: number]: string; }");
    assert_lines(
        &text,
        &[
            "  static at(key: str): f64?;",
            "  static setAt(key: str, value: f64);",
            "  at(i: u32): str?;",
            "  setAt(i: u32, value: str);",
        ],
    );
}

#[test]
fn a_deprecated_tag_is_stated_where_it_is_written() {
    let out = ir(r#"
/**
 * A stream.
 * @deprecated Use `Other`
 * instead.
 *
 * More of it.
 */
interface Stream { read(): string; }
/** @deprecated */
interface Opts { a?: string; /** @deprecated use a */ b?: number; }
/** @deprecated ns */
declare namespace N { function f(): void; }
declare enum E { /** @deprecated */ A = 1, B = 2 }
declare enum S { /** @deprecated no */ A = "a", B = "b" }
declare class C {
  /** @deprecated ctor */
  constructor(a: string);
  /** @deprecated */
  m(): void;
  /** @deprecated */
  static s(): void;
  /** @deprecated one */
  o(a: string): void;
  o(a: number): void;
  /** @deprecated */
  readonly r: string;
  /** @deprecated rw */
  w: string;
}
/** @deprecated */
declare function f(): void;
/** Old. */
declare function over(a: string): void;
/** @deprecated */
declare function over(a: number): void;
/** @deprecated */
declare const v: string;
/** @deprecated */
type A = C | string;
declare function g(a: A): void;
/** @deprecated mod */
declare module "m" { export function h(): void; }
"#);
    assert!(!out.contains("/// @deprecated"), "{out}");
    for decl in [
        "/// A stream.\n///\n/// More of it.\n@deprecated(\"Use `Other` instead.\")\ninterface Stream {",
        "@deprecated\ninterface Opts {",
        "  get a(): str?;\n  set a(value: str);\n  @deprecated(\"use a\")\n  get b(): f64?;\n  @deprecated(\"use a\")\n  set b(value: f64);",
        "@deprecated(\"ns\")\nnamespace N {\n  f() throws;",
        "  @deprecated A = 1;\n  B = 2;",
        "  @js(\"a\") @deprecated(\"no\") A;\n  @js(\"b\") B;",
        "class C {\n  @deprecated(\"ctor\")\n  new(a: str) throws;\n  @deprecated\n  m() throws;\n  @deprecated\n  static s() throws;",
        "  @deprecated(\"one\")\n  o(a: str) throws;\n  o(a: f64) throws;",
        "  @deprecated\n  get r(): str;\n  @deprecated(\"rw\")\n  get w(): str;\n  @deprecated(\"rw\")\n  set w(value: str);",
        "@deprecated\nf() throws;",
        "/// Old.\nover(a: str) throws;\n@deprecated\nover(a: f64) throws;",
        "@deprecated\nget v(): str;",
        "g(a: A) throws;",
        "@deprecated\nenum A {",
        "@deprecated(\"mod\")\nmodule \"m\" {",
    ] {
        assert!(out.contains(decl), "no\n{decl}\nin\n{out}");
    }
}

#[test]
fn a_merged_declaration_is_deprecated_when_each_of_its_blocks_is() {
    let all = ir("
/** @deprecated first */ interface A { a: string }
/** @deprecated second */ interface A { b: string }
/** @deprecated */ interface B { b: string }
/** @deprecated */ declare var B: { new (): B; prototype: B };
/** @deprecated */ declare namespace N { function f(): void; }
/** @deprecated */ declare namespace N { function g(): void; }
/** @deprecated */ declare enum E { A = 1 }
/** @deprecated */ declare enum E { B = 2 }
");
    for decl in [
        "@deprecated(\"first\")\ninterface A {",
        "@deprecated\nclass B {",
        "@deprecated\nnamespace N {",
        "@deprecated\nenum E: i32 {",
    ] {
        assert!(all.contains(decl), "no\n{decl}\nin\n{all}");
    }
    let some = ir("
/** @deprecated */ interface A { a: string }
interface A { b: string }
interface B { b: string }
/** @deprecated */ declare var B: { new (): B; prototype: B };
/** @deprecated */ declare namespace N { function f(): void; }
declare namespace N { function g(): void; }
declare enum E { A = 1 }
/** @deprecated */ declare enum E { B = 2 }
/** @deprecated */ declare module \"m\" { export function h(): void; }
declare module \"m\" { export function i(): void; }
");
    assert!(!some.contains("@deprecated"), "{some}");
}

#[test]
fn a_feature_tag_is_stated_where_it_is_written() {
    let out = ir(r#"
/**
 * A message.
 * @tw-feature queues
 * @tw-feature queues
 * @tw-feature
 */
declare class Message {
  /** @tw-feature retries */
  constructor(id: string);
  /** @tw-feature retries */
  retry(delay: number): void;
  /** @tw-feature retries */
  static of(id: string): Message;
  /** @tw-feature retries */
  delay: number;
  ack(): void;
  /** @tw-feature batch */
  ack(all: boolean): void;
}
/** @tw-feature r2 The object store. */
interface R2Options { prefix?: string; }
/** @tw-feature d1 */
declare function query(sql: string): string;
/** @tw-feature d1 */
declare const version: string;
/** @tw-feature d1 */
declare namespace D1 { interface Db { run(sql: string): void; } function open(): Db; }
/** @tw-feature kv */
declare enum Consistency { Strong = "strong", Eventual = "eventual" }
/** @tw-feature kv */
type Key = string | Message;
declare function get(key: Key): void;
/** @tw-feature email */
declare module "m" { export function send(): void; }
"#);
    assert!(!out.contains("tw-feature"), "{out}");
    for decl in [
        "/// A message.\n@feature(\"queues\")\nclass Message {",
        "  @feature(\"retries\")\n  new(id: str) throws;",
        "  @feature(\"retries\")\n  retry(delay: f64) throws;",
        "  @feature(\"retries\")\n  static of(id: str): Message throws;",
        "  @feature(\"retries\")\n  get delay(): f64;\n  @feature(\"retries\")\n  set delay(value: f64);",
        "  ack() throws;\n  @feature(\"batch\")\n  ack(all: bool) throws;",
        "@feature(\"r2\")\ninterface R2Options {",
        "@feature(\"d1\")\nquery(sql: str): str throws;",
        "@feature(\"d1\")\nget version(): str;",
        "@feature(\"d1\")\nnamespace D1 {\n  interface Db {\n    run(sql: str) throws;\n  }\n\n  open(): Db throws;",
        "@feature(\"kv\")\nenum Consistency {",
        "@feature(\"kv\")\nenum Key {",
        "@feature(\"email\")\nmodule \"m\" {",
    ] {
        assert!(out.contains(decl), "no\n{decl}\nin\n{out}");
    }
}

#[test]
fn a_merged_declaration_states_the_features_of_each_of_its_blocks_once() {
    let out = ir("
/** @tw-feature a */ interface A { a: string }
/** @tw-feature b @tw-feature c */ interface A { b: string }
/**
 * @tw-feature a
 * @tw-feature c
 */
interface A { c: string }
/** @tw-feature i */ interface B { b: string }
/** @tw-feature v */ declare var B: { new (): B; prototype: B };
/** @tw-feature x */ declare namespace N { function f(): void; }
/** @tw-feature y */ declare namespace N { function g(): void; }
/** @tw-feature e */ declare enum E { A = 1 }
/** @tw-feature f */ declare enum E { B = 2 }
/** @tw-feature m */ declare module \"m\" { export function h(): void; }
/** @tw-feature n */ declare module \"m\" { export function i(): void; }
");
    for decl in [
        "@feature(\"a\", \"b\", \"c\")\ninterface A {",
        "@feature(\"i\", \"v\")\nclass B {",
        "@feature(\"x\", \"y\")\nnamespace N {",
        "@feature(\"e\", \"f\")\nenum E: i32 {",
        "@feature(\"m\", \"n\")\nmodule \"m\" {",
    ] {
        assert!(out.contains(decl), "no\n{decl}\nin\n{out}");
    }
}

#[test]
fn a_feature_of_an_enum_member_is_warned_of_and_dropped() {
    let (module, gctx) = crate::parse_source(
        "declare enum E { /** @tw-feature a */ A = 1, /** One. @deprecated */ B = \"b\" }
         declare enum S {
           /**
            * @tw-feature b
            * @deprecated
            */
           A = \"a\",
         }",
        None,
    )
    .unwrap();
    let warnings = gctx.diagnostics.render(false);
    for member in ["E.A", "S.A"] {
        let warning =
            format!("`@tw-feature` on the enum member `{member}`, which has no feature of its own");
        assert!(warnings.contains(&warning), "{warnings}");
    }
    let out = printed(&lower(&module, &gctx));
    assert!(!out.contains("feature"), "{out}");
    assert!(out.contains("@js(\"a\") @deprecated A;"), "{out}");
}

#[test]
fn a_feature_of_an_index_signature_is_warned_of_and_dropped() {
    let (module, gctx) = crate::parse_source(
        "interface Mixed { /** @tw-feature mi */ [index: number]: string; n: number }
         declare class Registry {
           /** Held by key. @deprecated */
           static [key: string]: number;
           /**
            * By key.
            * @tw-feature rk
            */
           readonly [key: string]: string;
         }",
        None,
    )
    .unwrap();
    let warnings = gctx.diagnostics.render(false);
    for owner in ["Mixed", "Registry"] {
        let warning = format!(
            "`@tw-feature` on an index signature of `{owner}` is not read, so its element access has no feature of its own"
        );
        assert_eq!(warnings.matches(&warning).count(), 1, "{warnings}");
    }
    let out = printed(&lower(&module, &gctx));
    assert!(!out.contains("feature"), "{out}");
    assert!(out.contains("@js(index)\n  at(i: u32): str?;"), "{out}");
}

#[test]
fn a_feature_tag_that_is_not_one_name_is_warned_of() {
    let src = "/**
 * @tw-feature queues retries
 * @tw-feature
 */
declare class Message {
  /** @tw-feature */
  ack(): void;
}
/** @tw-feature r2 */
interface R2Options { prefix?: string; }
";
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let out = printed(&lower(&module, &gctx));
    assert!(out.contains("@feature(\"queues\")\nclass Message {\n  ack() throws;"));
    let warned: Vec<(&str, u32, u32)> = gctx
        .diagnostics
        .diagnostics
        .iter()
        .filter(|d| d.level == crate::util::diagnostics::DiagnosticLevel::Warning)
        .map(|d| {
            let at = d.location.as_ref().unwrap();
            (d.message.as_str(), at.line, at.col)
        })
        .collect();
    let rest = "`@tw-feature` names one feature, `queues`: `retries` isn't read, \
                and another feature takes a tag of its own";
    let none = "`@tw-feature` names no feature, so it states none";
    assert_eq!(warned, [(rest, 2, 23), (none, 3, 4), (none, 6, 7)]);
}

#[test]
fn a_namespace_folded_into_its_class_states_its_features_on_its_members() {
    let out = ir("
declare class C { m(): void; }
/** @tw-feature extra */
declare namespace C { function make(): C; }
");
    assert_lines(
        &out,
        &["  @feature(\"extra\")", "  static make(): C throws;"],
    );
    assert!(!out.contains("namespace"), "{out}");
}

/// The declaration of the class `name` in `text`, to its closing brace.
fn class_of<'t>(text: &'t str, name: &str) -> &'t str {
    let at = [" ", "<"]
        .iter()
        .find_map(|after| text.find(&format!("class {name}{after}")))
        .unwrap_or_else(|| panic!("no class {name} in\n{text}"));
    let end = text[at..].find("\n}").unwrap();
    &text[at..at + end + 2]
}

const CTOR: &str = "{ prototype: C; new (): C }";

#[test]
fn a_class_extends_its_first_class_and_implements_the_rest() {
    // TypeScript writes a class and a mixin alike, and in any order.
    let text = ir(&format!(
        "interface Mixin {{ mix(): void; }}
         interface Other {{ readonly other: string; }}
         declare class Base {{ base(): void; }}
         interface C extends Mixin, Base, Other {{ own(): void; }}
         declare var C: {CTOR};"
    ));
    assert_eq!(
        class_of(&text, "C"),
        "class C extends Base implements Mixin, Other {\n  new() throws;\n  own() throws;\n  mix() throws;\n  get other(): str;\n}"
    );
    // No parent is a class.
    let text = ir(&format!(
        "interface Mixin {{ mix(): void; }}
         interface C extends Mixin {{}}
         declare var C: {CTOR};"
    ));
    assert_eq!(
        class_of(&text, "C"),
        "class C implements Mixin {\n  new() throws;\n  mix() throws;\n}"
    );
    // A class declaration's parent comes before those of an interface
    // merged into it.
    let text = ir("interface Mixin { mix(): void; }
         declare class Base {}
         interface C extends Mixin {}
         declare class C extends Base {}");
    assert!(
        text.contains("class C extends Base implements Mixin {"),
        "{text}"
    );
}

#[test]
fn a_second_class_is_left_out() {
    let (module, gctx) = crate::parse_source(
        &format!(
            "declare class A {{ a(): void; }}
             declare class B {{ b(): void; }}
             interface C extends A, B {{}}
             declare var C: {CTOR};"
        ),
        None,
    )
    .unwrap();
    let lowered = lower(&module, &gctx);
    let text = printed(&lowered);
    assert_eq!(
        class_of(&text, "C"),
        "class C extends A {\n  new() throws;\n}"
    );
    assert!(
        lowered.diagnostics.iter().any(|d| d
            == "`C` extends `B` after another class: a class has one prototype chain, so it is left out"),
        "{:?}",
        lowered.diagnostics
    );
}

#[test]
fn a_name_is_taken_from_one_declaration() {
    // The class's own, then the first interface to name it: every
    // overload of the name, and none of another's.
    let text = ir(&format!(
        "interface First {{ go(a: string): void; go(a: string, b: number): void; both: string; }}
         interface Second {{ go(n: boolean): void; both: number; second(): void; own(n: number): void; }}
         interface C extends First, Second {{ own(): string; }}
         declare var C: {CTOR};"
    ));
    assert_eq!(
        class_of(&text, "C"),
        "class C implements First, Second {\n  new() throws;\n  own(): str throws;\n  go(a: str) throws;\n  go(a: str, b: f64) throws;\n  get both(): str;\n  set both(value: str);\n  second() throws;\n}"
    );
}

#[test]
fn an_implemented_interfaces_arguments_are_its_members() {
    let text = ir(&format!(
        "interface Box<T, U = boolean> {{ value: T; map(f: (value: T) => U): this; of<T>(value: T): T; }}
         interface Deep<V> extends Box<V[]> {{ deep: V; }}
         interface C<X> extends Deep<X>, Box<string, number> {{}}
         declare var C: {CTOR};"
    ));
    assert_eq!(
        class_of(&text, "C"),
        "class C<X> implements Deep<X>, Box<Str, F64> {\n  new() throws;\n  get deep(): X;\n  set deep(value: X);\n  get value(): arr<X>;\n  set value(value: arr<X>);\n  map(f: fn(arr<X>) -> bool): C<X> throws;\n  of<T>(value: T): T throws;\n}"
    );
}

#[test]
fn what_the_class_it_extends_has_is_not_copied() {
    let text = ir(&format!(
        "interface Mixin {{ mix(): void; }}
         interface More extends Mixin {{ more(): void; }}
         declare class Base {{}}
         interface Base extends Mixin {{}}
         interface Mid extends Base {{}}
         declare var Mid: {{ prototype: Mid; new (): Mid }};
         interface C extends Mid, Mixin, More {{}}
         declare var C: {CTOR};"
    ));
    assert_eq!(
        class_of(&text, "Base"),
        "class Base implements Mixin {\n  mix() throws;\n}"
    );
    assert_eq!(
        class_of(&text, "C"),
        "class C extends Mid implements Mixin, More {\n  new() throws;\n  more() throws;\n}"
    );
}

#[test]
fn an_annotation_holds_on_each_copy() {
    let text = ir(&format!(
        "interface Mixin {{
           /** @throws {{TypeError}} */
           parse(text: string): number;
           /** @tw-abi u8 */
           readonly level: number;
         }}
         interface C extends Mixin {{}}
         declare var C: {CTOR};"
    ));
    let class = class_of(&text, "C");
    assert!(
        class.contains("parse(text: str): f64 throws TypeErr;"),
        "{text}"
    );
    assert!(class.contains("get level(): u8;"), "{text}");
}

#[test]
fn a_copy_is_written_where_the_class_is() {
    let text = ir("declare namespace a {
           interface Item {}
           interface Mixin { item(): Item; }
         }
         declare namespace b {
           interface Item {}
           interface C extends a.Mixin {}
           var C: { prototype: C; new (): C };
         }");
    assert!(
        text.contains(
            "  class C implements a.Mixin {\n    new() throws;\n    item(): a.Item throws;\n  }"
        ),
        "{text}"
    );
}

#[test]
fn a_lib_root_has_the_members_of_an_interface_the_lib_leaves_out() {
    let (module, gctx) = crate::parse_source(
        &format!(
            "interface Mixin {{ mix(): void; }}
             interface C extends Mixin {{}}
             declare var C: {CTOR};"
        ),
        None,
    )
    .unwrap();
    let opts = Options {
        lib: Some(LibOptions {
            name: "l".to_string(),
            roots: vec!["C".to_string()],
        }),
        ..Options::default()
    };
    let text = printed(&lower_with(&module, &gctx, &opts));
    assert_eq!(
        class_of(&text, "C"),
        "class C implements Mixin {\n  new() throws;\n  mix() throws;\n}"
    );
    assert!(text.contains("interface Mixin {}"), "{text}");
}

#[test]
fn a_libs_interface_is_implemented_by_a_class_that_declares_its_members() {
    let (module, gctx) = crate::parse_source(
        "interface Mixin { mix(): void; }
         declare class Base { base(): void; }",
        None,
    )
    .unwrap();
    let opts = Options {
        lib: Some(LibOptions {
            name: "l".to_string(),
            roots: ["Mixin", "Base"].map(String::from).to_vec(),
        }),
        ..Options::default()
    };
    let lib = lower_with(&module, &gctx, &opts);
    let (module, gctx) = crate::parse_source(
        &format!("interface C extends Mixin, Base {{}} declare var C: {CTOR};"),
        None,
    )
    .unwrap();
    let opts = Options {
        with: vec![lib.ir],
        ..Options::default()
    };
    let lowered = lower_with(&module, &gctx, &opts);
    let text = ts_gen_abi::text::print(&lowered.ir);
    assert_eq!(
        class_of(&text, "C"),
        "class C extends Base {\n  new() throws;\n}"
    );
    assert_eq!(
        lowered.diagnostics,
        ["`C` implements `Mixin` and has no `mix`, which the input gives it no declaration of, so `Mixin` is left out"]
    );
    // A class that declares the interface's members implements it.
    let (module, gctx) = crate::parse_source(
        &format!("interface C extends Mixin, Base {{ mix(): void; }} declare var C: {CTOR};"),
        None,
    )
    .unwrap();
    let lowered = lower_with(&module, &gctx, &opts);
    let text = ts_gen_abi::text::print(&lowered.ir);
    assert_eq!(
        class_of(&text, "C"),
        "class C extends Base implements Mixin {\n  new() throws;\n  mix() throws;\n}"
    );
    assert_eq!(lowered.diagnostics, [""; 0]);
}

/// The IR of `src` against the standard library, valid against it, and
/// what lowering it warns of.
fn std_ir(src: &str) -> (String, Vec<String>) {
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let opts = Options {
        with: vec![ts_gen_abi::text::parse(crate::STD_IR).unwrap()],
        ..Options::default()
    };
    let lowered = lower_with(&module, &gctx, &opts);
    let text = ts_gen_abi::text::print(&lowered.ir);
    let checks = ts_gen_abi::validate::Options {
        libs: &opts.with,
        ..Default::default()
    };
    if let Err(errors) = ts_gen_abi::validate::validate_with(&lowered.ir, checks) {
        let errors: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
        panic!("{}\n{text}", errors.join("\n"));
    }
    (text, lowered.diagnostics)
}

#[test]
fn a_class_implements_a_class_no_export_reaches() {
    // The class is an interface in the IR, so its members are copied.
    let block = ir(r#"
declare module "pkg" {
  class Base { b(): void; }
  class Pub extends Base { p(): void; }
  export { Pub };
}
"#);
    let (module, gctx) = crate::parse_source(
        "declare class Base { b(): void; }
         declare class Pub extends Base { p(): void; }
         export { Pub };",
        Some("m"),
    )
    .unwrap();
    let file = printed(&lower(&module, &gctx));
    for text in [block, file] {
        assert!(text.contains("interface Base {\n    b() throws;"), "{text}");
        assert!(
            text.contains("class Pub implements Base {\n    p() throws;\n    b() throws;\n  }"),
            "{text}"
        );
    }
}

#[test]
fn a_class_no_export_reaches_extends_what_it_implemented() {
    let text = ir(r#"
declare module "pkg" {
  interface Mixin { m(): void; }
  class Base { b(): void; }
  interface Hidden extends Mixin {}
  class Hidden extends Base { h(): void; }
  export function make(): Hidden;
  export {};
}
"#);
    assert!(
        text.contains("interface Hidden extends Base, Mixin {\n    h() throws;\n  }"),
        "{text}"
    );
}

#[test]
fn a_class_extends_the_class_an_interface_of_its_extends() {
    // An interface extends a class its implementers are instances of.
    let text = ir(&format!(
        "declare class Widget {{ id: string; }}
         interface Mixed extends Widget {{ mixed(): void; }}
         interface C extends Mixed {{}}
         declare var C: {CTOR};"
    ));
    assert_eq!(
        class_of(&text, "C"),
        "class C extends Widget implements Mixed {\n  new() throws;\n  mixed() throws;\n}"
    );
    // A class that extends another has the members alone.
    let text = ir(&format!(
        "declare class Widget {{ id: string; }}
         declare class Other {{}}
         interface Mixed extends Widget {{ mixed(): void; }}
         interface C extends Other, Mixed {{}}
         declare var C: {CTOR};"
    ));
    assert_eq!(
        class_of(&text, "C"),
        "class C extends Other implements Mixed {\n  new() throws;\n  mixed() throws;\n  get id(): str;\n  set id(value: str);\n}"
    );
    let (text, warnings) = std_ir(
        "interface ErrLike extends Error { code: number; }
         declare const CodeErr: { new (code: number): ErrLike };",
    );
    assert_eq!(
        class_of(&text, "CodeErr"),
        "class CodeErr extends Error implements ErrLike {\n  new(code: f64) throws;\n  get code(): f64;\n  set code(value: f64);\n}"
    );
    assert_eq!(warnings, [""; 0]);
}

#[test]
fn an_interface_whose_members_a_class_lacks_is_left_out() {
    // A lib's members aren't read, so a class has those it declares.
    let (text, warnings) = std_ir(&format!(
        "interface Mid extends Iterable<number> {{ mid(): void; }}
         interface C extends Mid {{}}
         declare var C: {CTOR};
         interface Whole extends Mid {{ [Symbol.iterator](): Iterator<number>; }}
         declare var Whole: {{ prototype: Whole; new (): Whole }};"
    ));
    assert_eq!(
        class_of(&text, "C"),
        "class C {\n  new() throws;\n  mid() throws;\n}"
    );
    assert!(
        class_of(&text, "Whole").starts_with("class Whole implements Mid {"),
        "{text}"
    );
    assert_eq!(
        warnings,
        ["`C` implements `Mid` and has no `@@iterator`, which the input gives it no declaration of, so `Mid` is left out"]
    );
    // A member with no value at the arguments it's implemented at.
    let (text, warnings) = std_ir(
        "interface Signal<T> { readonly last: T; emit(value: T): void; }
         interface Tick extends Signal<void> {}
         declare var Tick: { prototype: Tick; new (): Tick };",
    );
    assert_eq!(
        class_of(&text, "Tick"),
        "class Tick {\n  new() throws;\n  emit() throws;\n}"
    );
    assert!(
        warnings.iter().any(|w| w
            == "`Tick` implements `Signal` and has no `last`, which the input gives it no declaration of, so `Signal` is left out"),
        "{warnings:?}"
    );
}

#[test]
fn a_class_implements_an_interface_no_lib_declares() {
    let text = ir(&format!(
        "interface C extends Iterable<string> {{}}
         declare var C: {CTOR};"
    ));
    assert_eq!(
        class_of(&text, "C"),
        "class C implements Iterable<Str> {\n  new() throws;\n}"
    );
    assert!(text.contains("interface Iterable<T> {}"), "{text}");
}

#[test]
fn a_class_implements_the_interface_a_generic_alias_names() {
    let text = ir(&format!(
        "interface Labelled<T> {{ label: T; }}
         type Listed<T> = Labelled<T[]>;
         interface C extends Listed<number> {{}}
         declare var C: {CTOR};"
    ));
    assert_eq!(
        class_of(&text, "C"),
        "class C implements Labelled<Arr<f64>> {\n  new() throws;\n  get label(): arr<f64>;\n  set label(value: arr<f64>);\n}"
    );
}

#[test]
fn a_copys_type_parameter_is_apart_from_the_classes() {
    let text = ir("interface Mapper<T> { map<U>(f: (value: T) => U): U; }
         interface Box<U> extends Mapper<U> {}
         declare var Box: { prototype: Box<any>; new <U>(): Box<U> };");
    assert_lines(&text, &["  map<U2>(f: fn(U) -> U2): U2 throws;"]);
    // Through an interface that is itself at the class's parameter.
    let text = ir(
        "interface M<T> { both<K>(k: K): [K, T]; me<K>(k: K): this; }
         interface N<T> extends M<Map<string, T>> {}
         interface Z<K> extends N<K> {}
         declare var Z: { prototype: Z<any>; new <K>(): Z<K> };",
    );
    assert_lines(
        &text,
        &[
            "  both<K2>(k: K2): (K2, Map<Str, K>) throws;",
            "  me<K2>(k: K2): Z<K> throws;",
        ],
    );
}

#[test]
fn a_class_left_out_gives_the_class_nothing() {
    // `P` leaves `B` out, and with it `N`, which `C` then has of its own.
    let (module, gctx) = crate::parse_source(
        &format!(
            "interface N {{ n(): void; }}
             declare class A {{ a(): void; }}
             interface B extends N {{}}
             declare var B: {{ prototype: B; new (): B }};
             interface P extends A, B {{}}
             declare var P: {{ prototype: P; new (): P }};
             interface C extends P, N {{}}
             declare var C: {CTOR};"
        ),
        None,
    )
    .unwrap();
    let text = printed(&lower(&module, &gctx));
    assert_eq!(
        class_of(&text, "C"),
        "class C extends P implements N {\n  new() throws;\n  n() throws;\n}"
    );
}

#[test]
fn a_copy_keyed_by_a_symbol_follows_the_named_members() {
    let text = ir(&format!(
        "interface Tagged {{ readonly [Symbol.toStringTag]: string; }}
         interface Named {{ toStringTag: number; }}
         interface C extends Tagged, Named {{}}
         declare var C: {CTOR};"
    ));
    assert_eq!(
        class_of(&text, "C"),
        "class C implements Tagged, Named {\n  new() throws;\n  get toStringTag(): f64;\n  set toStringTag(value: f64);\n  @js(symbol = toStringTag)\n  get toStringTag2(): str;\n}"
    );
}

#[test]
fn a_property_is_read_and_written_by_two_interfaces() {
    let text = ir(&format!(
        "interface Read {{ get split(): string; plain(): void; }}
         interface Write {{ set split(value: string); get plain(): string; }}
         interface C extends Read, Write {{}}
         declare var C: {CTOR};"
    ));
    assert_eq!(
        class_of(&text, "C"),
        "class C implements Read, Write {\n  new() throws;\n  get split(): str;\n  plain() throws;\n  set split(value: str);\n}"
    );
    // Element access is one member per key type.
    let text = ir(&format!(
        "interface Listed {{ [i: number]: string; }}
         interface Keyed {{ [k: string]: string; }}
         interface Both {{ [i: number]: string; [k: string]: string; }}
         interface C extends Listed, Keyed {{}}
         declare var C: {CTOR};
         interface D extends Both {{}}
         declare var D: {{ prototype: D; new (): D }};"
    ));
    let members = |name: &str| {
        let class = class_of(&text, name);
        class[class.find('{').unwrap()..].to_string()
    };
    assert_eq!(members("C"), members("D"), "{text}");
    assert!(members("C").contains("key: str"), "{text}");
}

#[test]
fn what_the_class_it_extends_declares_is_not_copied() {
    let text = ir(&format!(
        "declare class Parent {{ shared(): boolean; }}
         interface Mixin {{ shared(): number; mix(): void; }}
         interface C extends Parent, Mixin {{}}
         declare var C: {CTOR};"
    ));
    assert_eq!(
        class_of(&text, "C"),
        "class C extends Parent implements Mixin {\n  new() throws;\n  mix() throws;\n}"
    );
}

#[test]
fn a_copy_states_what_its_member_does_and_its_interfaces_features() {
    // A feature covers what is in its declaration, which a copy is out
    // of. A deprecated interface's members aren't deprecated.
    let text = ir(&format!(
        "/**
          * @tw-feature base
          * @deprecated
          */
         interface Base {{ base(): void; }}
         /** @tw-feature mixin */
         interface Mixin extends Base {{
           /** @deprecated Use `plain`. */
           old(): void;
           /** @tw-feature extra */
           more: string;
           plain(): void;
         }}
         interface C extends Mixin {{}}
         declare var C: {CTOR};"
    ));
    assert_eq!(
        class_of(&text, "C"),
        "class C implements Mixin {
  new() throws;
  @feature(\"mixin\")
  @deprecated(\"Use `plain`.\")
  old() throws;
  @feature(\"mixin\", \"extra\")
  get more(): str;
  @feature(\"mixin\", \"extra\")
  set more(value: str);
  @feature(\"mixin\")
  plain() throws;
  @feature(\"base\")
  base() throws;
}"
    );
}

/// The errors of `src`, the parse's and then the lowering's of its JSDoc
/// tags, with its IR.
fn ir_errors(src: &str) -> (String, Vec<String>) {
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower(&module, &gctx);
    let parse = (gctx.diagnostics.diagnostics.iter())
        .filter(|d| d.level == crate::util::diagnostics::DiagnosticLevel::Error)
        .map(|d| d.message.clone());
    let tags = lowered.stray_tags.iter().map(|t| {
        assert!(!t.overlaid, "{}", t.message);
        t.message.clone()
    });
    let errors = parse.chain(lowered.redeclared.iter().cloned()).chain(tags);
    (text(&lowered), errors.collect())
}

/// The IR of `src` under the `--annotate` side file `side`.
fn ir_annotated(src: &str, side: &str) -> Result<String, Vec<String>> {
    let (module, mut gctx) = crate::parse_source(src, None).unwrap();
    let (annotations, agctx) = crate::parse_source(side, None).unwrap();
    assert!(!agctx.diagnostics.has_errors(), "{side}");
    let errors = crate::parse::annotate::apply(&mut gctx, &module, &annotations, &agctx);
    if !errors.is_empty() {
        return Err(errors);
    }
    let lowered = lower(&module, &gctx);
    let tags = lowered.stray_tags.iter().map(|t| {
        assert!(t.overlaid, "{}", t.message);
        t.message.clone()
    });
    match lowered.stray_tags.is_empty() {
        true => Ok(text(&lowered)),
        false => Err(tags.collect()),
    }
}

#[track_caller]
fn assert_no_line(text: &str, has: &str) {
    assert!(!text.lines().any(|l| l.contains(has)), "`{has}` in\n{text}");
}

#[test]
fn a_static_readonly_numeric_literal_is_a_constant() {
    let class = ir("declare class Shape { static readonly SIDES: 4; constructor(); }");
    assert_lines(&class, &["  static const SIDES: f64 = 4;"]);
    assert_no_line(&class, "enum");
    assert_no_line(&class, "get SIDES");

    let pair = ir("interface Node { readonly nodeType: number; }
         declare var Node: { prototype: Node; new (): Node; readonly ELEMENT_NODE: 1; };");
    assert_lines(
        &pair,
        &[
            "class Node {",
            "  static const ELEMENT_NODE: f64 = 1;",
            "  get nodeType(): f64;",
        ],
    );
    assert_no_line(&pair, "enum");
}

#[test]
fn a_constant_is_a_value_of_its_type() {
    let out = ir("declare class C {
           static readonly BELOW: -1;
           static readonly HALF: 0.5;
           static readonly LARGE: 4294967296;
           static readonly MASK: 0x8000;
           static readonly TENTH: 0.1;
           static readonly HUGE: 1e21;
         }");
    assert_lines(
        &out,
        &[
            "  static const BELOW: f64 = -1;",
            "  static const HALF: f64 = 0.5;",
            "  static const LARGE: f64 = 4294967296;",
            "  static const MASK: f64 = 32768;",
            "  static const TENTH: f64 = 0.1;",
            "  static const HUGE: f64 = 1e21;",
        ],
    );
    assert_no_line(&out, "enum");
}

#[test]
fn an_instance_declaration_of_a_constant_folds_into_it() {
    let pair = ir(
        "interface Node { readonly ELEMENT_NODE: 1; readonly TEXT_NODE: 3; }
         declare var Node: {
           prototype: Node;
           new (): Node;
           readonly ELEMENT_NODE: 1;
           readonly TEXT_NODE: 3;
         };",
    );
    assert_lines(
        &pair,
        &[
            "  static const ELEMENT_NODE: f64 = 1;",
            "  static const TEXT_NODE: f64 = 3;",
        ],
    );
    assert_no_line(&pair, "get ");
    assert_no_line(&pair, "enum");

    let class = ir("declare class C { readonly A: 1; static readonly A: 1; }");
    assert_lines(&class, &["  static const A: f64 = 1;"]);
    assert_no_line(&class, "get A");
}

#[test]
fn an_instance_declaration_that_is_not_the_constant_stays_a_getter() {
    // Another value.
    let other = ir("declare class C { static readonly ORDER: 1; readonly ORDER: 2; }");
    assert_lines(
        &other,
        &[
            "  static const ORDER: f64 = 1;",
            "  get ORDER(): COrder;",
            "enum COrder {",
            "  2;",
        ],
    );
    assert_eq!(other.matches("enum ").count(), 1, "{other}");

    // Optional, or writable.
    let optional = ir("declare class C { static readonly A: 1; readonly A?: 1; }");
    assert_lines(
        &optional,
        &["  static const A: f64 = 1;", "  get A(): CA?;"],
    );
    let writable = ir("declare class C { static readonly A: 1; A: 1; }");
    assert_lines(
        &writable,
        &[
            "  static const A: f64 = 1;",
            "  get A(): CA;",
            "  set A(value: CA);",
        ],
    );

    // A parent's or a mixin's is another declaration's, and the class's
    // copy of it is its member.
    let parent = ir("interface Base { readonly DEPTH: 256; }
         interface Mixin { readonly LEVEL: 3; }
         interface Context extends Base, Mixin { m(): void; }
         declare var Context: {
           prototype: Context;
           new (): Context;
           readonly DEPTH: 256;
           readonly LEVEL: 3;
         };");
    assert_lines(
        &parent,
        &[
            "  get DEPTH(): BaseDepth;",
            "  get LEVEL(): MixinLevel;",
            "  static const DEPTH: f64 = 256;",
            "  static const LEVEL: f64 = 3;",
            "  get DEPTH(): ContextDepth;",
            "  get LEVEL(): ContextLevel;",
        ],
    );
    assert_eq!(parent.matches("enum ").count(), 4, "{parent}");
}

#[test]
fn a_literal_that_is_no_static_readonly_number_is_no_constant() {
    let out = ir(r#"declare class Shape {
           readonly dimensions: 2;
           static count: 3;
           static readonly EITHER: 1 | 2;
           static readonly MAYBE?: 4;
           static readonly LABEL: "shape";
           static readonly CLOSED: true;
           static scale(by: 2): void;
         }"#);
    assert_no_line(&out, "const");
    assert_lines(
        &out,
        &[
            "  get dimensions(): ShapeDimensions;",
            "  static get count(): ShapeCount;",
            "  static set count(value: ShapeCount);",
            "  static get EITHER(): ShapeEither;",
            "  static get MAYBE(): ShapeMaybe?;",
            "  static get LABEL(): ShapeLabel;",
            "  static get CLOSED(): ShapeClosed;",
            "  static scale(by: ShapeBy) throws;",
            "enum ShapeDimensions {",
            "enum ShapeCount {",
            "enum ShapeMaybe {",
        ],
    );

    // An interface has no static side of its own.
    let instance = ir("interface Ext { readonly COLOR: 0x8CE0; m(): void; }");
    assert_lines(
        &instance,
        &["  get COLOR(): ExtColor;", "enum ExtColor {", "  36064;"],
    );
    assert_no_line(&instance, "const");
}

#[test]
fn a_literals_enum_stays_for_what_else_names_it() {
    let out = ir("declare class C {
           static readonly A: 1;
           static readonly B: 2;
           b(): 2;
           static take(x: 1 | 2): void;
         }
         type One = 1;
         declare function one(): One;");
    assert_lines(
        &out,
        &[
            "  static const A: f64 = 1;",
            "  static const B: f64 = 2;",
            "one(): One throws;",
            "enum One {",
        ],
    );
    assert_no_line(&out, "get ");
    // The result of `b`, the parameter of `take` and the alias.
    assert_eq!(out.matches("enum ").count(), 3, "{out}");
}

#[test]
fn a_constant_takes_the_width_its_tag_states() {
    let (out, errors) = ir_errors(
        "declare class C {
           /** @tw-abi u16 */ static readonly KIND: 7;
           /** @tw-abi i8 */ static readonly BELOW: -1;
           /** @tw-abi i64 */ static readonly WIDE: 5000000000;
           /** @tw-abi u64 */ static readonly COUNT: 5;
           /** @tw-abi f32 */ static readonly HALF: 0.5;
           /** @tw-abi u32 */ static readonly ALL: 0xFFFFFFFF;
         }
         interface Node { readonly ELEMENT_NODE: 1; }
         declare var Node: {
           prototype: Node;
           new (): Node;
           /** @tw-abi u16 */ readonly ELEMENT_NODE: 1;
         };",
    );
    assert_eq!(errors, [""; 0]);
    assert_lines(
        &out,
        &[
            "  static const KIND: u16 = 7;",
            "  static const BELOW: i8 = -1;",
            "  static const WIDE: i53 = 5000000000;",
            "  static const COUNT: u53 = 5;",
            "  static const HALF: f32 = 0.5;",
            "  static const ALL: u32 = 4294967295;",
            "  static const ELEMENT_NODE: u16 = 1;",
        ],
    );
    assert_no_line(&out, "enum");
}

#[test]
fn a_width_that_does_not_hold_the_literal_is_an_error() {
    for (tag, value) in [
        ("u16", "-1"),
        ("u16", "0.5"),
        ("u8", "256"),
        ("f32", "0.1"),
        ("i64", "0.5"),
    ] {
        let (out, errors) = ir_errors(&format!(
            "declare class C {{ /** @tw-abi {tag} */ static readonly A: {value}; }}"
        ));
        assert_eq!(
            errors,
            [format!(
                "`@tw-abi {tag}` on `A`: `{value}` cannot cross as `{tag}` (a literal takes a scalar that holds its value exactly)"
            )],
        );
        assert_lines(&out, &[&format!("  static const A: f64 = {value};")]);
    }
}

/// What lowering says of a `@tw-abi` tag on a literal that is no constant.
fn stray(scalar: &str, at: &str, literal: &str) -> String {
    format!(
        "`@tw-abi {scalar}` on `{at}`: `{literal}` cannot cross as `{scalar}` (the tag states the \
         scalar of a constant, and this literal is none)"
    )
}

/// `src` without its `@tw-abi` JSDoc.
fn untagged(src: &str) -> String {
    let mut out = String::new();
    let mut rest = src;
    while let Some(at) = rest.find("/** @tw-abi") {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        rest = &rest[rest.find("*/").unwrap() + 2..];
    }
    out + rest
}

#[test]
fn a_width_on_a_literal_that_is_no_constant_is_an_error() {
    for (src, errors) in [
        // An instance's, as a mixin declares it.
        (
            "interface I { /** @tw-abi u16 */ readonly kind: 7; }",
            vec![stray("u16", "I.kind", "7")],
        ),
        // The instance's declaration of a constant, which is left out.
        (
            "interface Node { /** @tw-abi u8 */ readonly TEXT_NODE: 3; }
             declare var Node: { prototype: Node; new (): Node; readonly TEXT_NODE: 3; };",
            vec![stray("u8", "Node.TEXT_NODE", "3")],
        ),
        // A writable static: a getter and a setter of one tag.
        (
            "declare class C { /** @tw-abi u8 */ static count: 3; }",
            vec![stray("u8", "C.count", "3")],
        ),
        (
            "interface I { /** @tw-abi u16 */ level: 3 | null; }",
            vec![stray("u16", "I.level", "3")],
        ),
        // A result and a parameter.
        (
            "interface I { /** @tw-abi u8 */ m(): 2; }",
            vec![stray("u8", "I.m", "2")],
        ),
        (
            "interface I { /** @tw-abi x: u8 */ m(x: 1): void; }",
            vec![stray("u8", "I.m.x", "1")],
        ),
        (
            "/** @tw-abi u16 */ declare function f(): 7;",
            vec![stray("u16", "f", "7")],
        ),
        (
            "/** @tw-abi n: u16 */ declare function f(n: 7): void;",
            vec![stray("u16", "f.n", "7")],
        ),
        (
            "/** @tw-abi u16 */ declare function f(): Promise<7>;",
            vec![stray("u16", "f", "7")],
        ),
        // A variable that is written.
        (
            "/** @tw-abi u16 */ declare let seven: 7;",
            vec![stray("u16", "seven", "7")],
        ),
        // `f64` is a scalar a tag states as any other.
        (
            "interface I { /** @tw-abi f64 */ readonly kind: 7; }",
            vec![stray("f64", "I.kind", "7")],
        ),
    ] {
        let (out, found) = ir_errors(src);
        assert_eq!(found, errors, "{src}");
        // The tag is ignored.
        assert_eq!(out, ir(&untagged(src)), "{src}");
    }
}

#[test]
fn a_width_on_a_static_declaration_that_stays_a_getter_is_an_error() {
    for (src, errors) in [
        // Optional.
        (
            "declare class C { /** @tw-abi u8 */ static readonly MAYBE?: 4; }",
            vec![stray("u8", "C.MAYBE", "4")],
        ),
        // Under a name the IR escapes.
        (
            "declare class C { /** @tw-abi u8 */ static readonly \"new\": 1; }",
            vec![stray("u8", "C.new", "1")],
        ),
        // Named as a type of its container.
        (
            "/** @tw-abi u8 */ declare const Mode: 1;
             interface Mode { m(): void; }",
            vec![stray("u8", "Mode", "1")],
        ),
        (
            "declare namespace N {
               /** @tw-abi u8 */ const Level: 2;
               interface Level { m(): void; }
             }",
            vec![stray("u8", "N.Level", "2")],
        ),
        // Beside another property of its name.
        (
            "declare class C { /** @tw-abi u8 */ static readonly A: 1; }
             declare namespace C { let A: 1; }",
            vec![stray("u8", "C.A", "1")],
        ),
        // An object of constants that is the value it was.
        (
            "declare var Usage: { /** @tw-abi u8 */ readonly READ: 1; };
             declare namespace Usage { const READ: 2; }",
            vec![stray("u8", "Usage.READ", "1")],
        ),
        (
            "declare var Any: { /** @tw-abi u8 */ readonly A: 1; };",
            vec![stray("u8", "Any.A", "1")],
        ),
        (
            "declare var Flags: { /** @tw-abi u8 */ readonly A: 1; };
             declare function take(flags: typeof Flags): void;",
            vec![stray("u8", "Flags.A", "1")],
        ),
    ] {
        let (out, found) = ir_errors(src);
        assert_eq!(found, errors, "{src}");
        // The tag is ignored, and its literal the getter it was.
        assert_eq!(out, ir(&untagged(src)), "{src}");
    }

    // One name and value stated as two scalars is two constants of the
    // name, so neither is one, where untagged they are one constant.
    let (out, errors) = ir_errors(
        "declare class C { /** @tw-abi u8 */ static readonly A: 1; }
         declare namespace C { /** @tw-abi u16 */ const A: 1; }",
    );
    assert_eq!(errors, [stray("u8", "C.A", "1"), stray("u16", "C.A", "1")]);
    assert_lines(&out, &["  static get A(): CA;"]);
    assert_no_line(&out, "const ");

    // A constant beside it keeps the scalar its own tag states.
    let (out, errors) = ir_errors(
        "declare class C {
           /** @tw-abi u8 */ static readonly A: 1;
           /** @tw-abi u8 */ static readonly B: 2;
         }
         declare namespace C { let A: 1; /** @tw-abi u8 */ const B: 2; }
         declare namespace N {
           class C { /** @tw-abi u8 */ static readonly A: 1; }
           namespace Inner { /** @tw-abi u16 */ const A: 1; }
         }
         declare enum Mode { Only = \"only\" }
         declare var Mode: { /** @tw-abi u8 */ readonly ON: 1; };",
    );
    assert_eq!(errors, [stray("u8", "C.A", "1")]);
    assert_lines(
        &out,
        &[
            "  static const B: u8 = 2;",
            "    static const A: u8 = 1;",
            "    const A: u16 = 1;",
            "  static const ON: u8 = 1;",
        ],
    );
}

#[test]
fn a_namespaces_stray_tag_is_named_by_its_path() {
    let (_, errors) = ir_errors(
        "declare namespace Two {
           /** @tw-abi u8 */ const A: 1;
           interface A { m(): void; }
         }
         declare namespace Outer.Inner {
           /** @tw-abi u16 */ const Level: 2;
           interface Level { m(): void; }
           var Usage: { /** @tw-abi u8 */ readonly READ: 1; };
           namespace Usage { const READ: 2; }
         }
         /** @tw-abi u8 */ declare const Mode: 3;
         interface Mode { m(): void; }",
    );
    assert_eq!(
        errors,
        [
            stray("u8", "Outer.Inner.Usage.READ", "1"),
            stray("u8", "Two.A", "1"),
            stray("u16", "Outer.Inner.Level", "2"),
            stray("u8", "Mode", "3"),
        ]
    );
}

#[test]
fn declarations_of_one_constant_are_one_constant() {
    // Untagged, as before.
    let plain = ir("declare namespace Two { const A: 1; }
         declare namespace Two { const A: 1; }");
    assert_eq!(plain, "ir 1;\n\nnamespace Two {\n  const A: f64 = 1;\n}\n");

    // The scalar is the one stated among them, whichever states it.
    for src in [
        "declare namespace Two { /** @tw-abi u8 */ const A: 1; }
         declare namespace Two { const A: 1; }",
        "declare namespace Two { const A: 1; }
         declare namespace Two { /** @tw-abi u8 */ const A: 1; }",
        "declare namespace Two { /** @tw-abi u8 */ const A: 1; }
         declare namespace Two { const A: 1; }
         declare namespace Two { /** @tw-abi u8 */ const A: 1; }",
    ] {
        let (out, errors) = ir_errors(src);
        assert_eq!(errors, [""; 0], "{src}");
        assert_eq!(
            out, "ir 1;\n\nnamespace Two {\n  const A: u8 = 1;\n}\n",
            "{src}"
        );
    }
    for src in [
        "declare class C { /** @tw-abi u8 */ static readonly A: 1; }
         declare namespace C { const A: 1; }",
        "declare class C { static readonly A: 1; }
         declare namespace C { /** @tw-abi u8 */ const A: 1; }",
        "declare class C { /** @tw-abi u8 */ static readonly A: 1; readonly A: 1; }
         declare namespace C { const A: 1; }
         declare namespace C { /** @tw-abi u8 */ const A: 1; }",
    ] {
        let (out, errors) = ir_errors(src);
        assert_eq!(errors, [""; 0], "{src}");
        assert_eq!(
            out, "ir 1;\n\nclass C {\n  static const A: u8 = 1;\n}\n",
            "{src}"
        );
    }

    // At the top level, in a module and among an enum's statics.
    let (out, errors) = ir_errors(
        "/** @tw-abi u8 */ declare const A: 1;
         declare const A: 1;
         declare enum Mode { Only = \"only\" }
         declare namespace Mode { const ON: 1; }
         declare namespace Mode { /** @tw-abi u16 */ const ON: 1; }
         declare module \"m\" { export const B: 1; }
         declare module \"m\" { /** @tw-abi i8 */ export const B: 1; }",
    );
    assert_eq!(errors, [""; 0]);
    assert_lines(
        &out,
        &[
            "const A: u8 = 1;",
            "  static const ON: u16 = 1;",
            "  const B: i8 = 1;",
        ],
    );
    assert_eq!(out.matches("const ").count(), 3, "{out}");
    assert_no_line(&out, "get ");

    // It takes the first doc among them.
    let doc = ir("declare namespace Two { const A: 1; }
         declare namespace Two { /** One. */ const A: 1; }
         declare namespace Two { /** Again. */ const A: 1; }");
    assert_eq!(
        doc,
        "ir 1;\n\nnamespace Two {\n  /// One.\n  const A: f64 = 1;\n}\n"
    );
}

#[test]
fn one_constant_stated_as_two_scalars_is_one_getter() {
    for (src, errors) in [
        (
            "declare namespace Two { /** @tw-abi u8 */ const A: 1; }
             declare namespace Two { /** @tw-abi u16 */ const A: 1; }",
            vec![stray("u8", "Two.A", "1"), stray("u16", "Two.A", "1")],
        ),
        // `f64` is stated as any other is.
        (
            "declare namespace Two { /** @tw-abi f64 */ const A: 1; }
             declare namespace Two { const A: 1; }
             declare namespace Two { /** @tw-abi u8 */ const A: 1; }",
            vec![stray("f64", "Two.A", "1"), stray("u8", "Two.A", "1")],
        ),
        (
            "declare class Two { /** @tw-abi u8 */ static readonly A: 1; }
             declare namespace Two { /** @tw-abi u16 */ const A: 1; }
             declare namespace Two { const A: 1; }",
            vec![stray("u8", "Two.A", "1"), stray("u16", "Two.A", "1")],
        ),
    ] {
        // `text` validates the IR.
        let (out, found) = ir_errors(src);
        assert_eq!(found, errors, "{src}");
        assert_eq!(out.matches("get A(): ").count(), 1, "{src}:\n{out}");
        assert_no_line(&out, "const ");
    }
}

#[test]
fn an_instances_declaration_stays_where_a_folded_static_leaves_no_constant() {
    // The namespace's tag makes the static a getter after the class is
    // lowered, so the instance's property declares no constant again.
    let (out, errors) = ir_errors(
        "declare class C { /** @tw-abi u8 */ static readonly A: 1; readonly A: 1; }
         declare namespace C { /** @tw-abi u16 */ const A: 1; }",
    );
    assert_eq!(errors, [stray("u8", "C.A", "1"), stray("u16", "C.A", "1")]);
    assert_lines(&out, &["  static get A(): CA;", "  get A(): CA;"]);
    assert_no_line(&out, "const ");

    let written = ir("declare class C { static readonly A: 1; readonly A: 1; }
         declare namespace C { let A: 1; }");
    assert_lines(
        &written,
        &[
            "  static get A(): CA;",
            "  get A(): CA;",
            "  static set A(value: CA);",
        ],
    );
    assert_no_line(&written, "const ");

    // Where the fold leaves the constant, it is left out as before.
    let folded = ir("declare class C { readonly A: 1; }
         declare namespace C { const A: 1; }");
    assert_eq!(
        folded,
        "ir 1;\n\nclass C {\n  static const A: f64 = 1;\n}\n"
    );
}

/// The IR of the input files `files`, in their order, each a name and its
/// source, with the errors.
fn ir_errors_of(files: &[(&str, &str)], lib_name: Option<&str>) -> (String, Vec<String>) {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    files.hash(&mut hash);
    let dir = std::env::temp_dir().join(format!(
        "ts-gen-lower-files-{}-{:x}",
        std::process::id(),
        hash.finish()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let paths: Vec<_> = files.iter().map(|(name, _)| dir.join(name)).collect();
    for (path, (_, src)) in paths.iter().zip(files) {
        std::fs::write(path, src).unwrap();
    }
    let parsed = crate::parse::parse_dts_files(&paths, lib_name);
    std::fs::remove_dir_all(&dir).unwrap();
    let (module, gctx) = parsed.unwrap();
    let lowered = lower(&module, &gctx);
    let parse = (gctx.diagnostics.diagnostics.iter())
        .filter(|d| d.level == crate::util::diagnostics::DiagnosticLevel::Error)
        .map(|d| d.message.clone());
    let tags = lowered.stray_tags.iter().map(|t| t.message.clone());
    let errors = parse.chain(lowered.redeclared.iter().cloned()).chain(tags);
    (text(&lowered), errors.collect())
}

/// One constant of each shape a file declares one in, its width stated
/// as `tag`: a variable, a namespace's `const`, a property of an object
/// of constants, and a static of a `declare var` static side.
fn constants_stating(tag: &str) -> String {
    format!(
        "{tag} declare const A: 1;
         declare namespace N {{ {tag} const B: 1; }}
         declare var U: {{ {tag} readonly READ: 1; }};
         interface K {{ readonly X: 1 }}
         declare var K: {{ new(): K; prototype: K; {tag} readonly X: 1; }};"
    )
}

#[test]
fn a_constant_two_files_declare_is_of_the_scalar_either_states() {
    let plain = constants_stating("");
    let tagged = constants_stating("/** @tw-abi u8 */");
    for files in [
        [("a.d.ts", &*plain), ("b.d.ts", &*tagged)],
        [("a.d.ts", &*tagged), ("b.d.ts", &*plain)],
        [("a.d.ts", &*tagged), ("b.d.ts", &*tagged)],
    ] {
        let (out, errors) = ir_errors_of(&files, None);
        assert_eq!(errors, [""; 0], "{files:?}");
        assert_lines(
            &out,
            &[
                "const A: u8 = 1;",
                "  const B: u8 = 1;",
                "  const READ: u8 = 1;",
                "  static const X: u8 = 1;",
            ],
        );
        assert_eq!(out.matches("const ").count(), 4, "{files:?}:\n{out}");
        assert_no_line(&out, "get ");
    }
    let (out, errors) = ir_errors_of(&[("a.d.ts", &plain), ("b.d.ts", &plain)], None);
    assert_eq!(errors, [""; 0]);
    assert_eq!(out.matches(": f64 = 1;").count(), 4, "{out}");
}

#[test]
fn a_constant_two_files_state_as_two_scalars_is_one_getter() {
    let narrow = constants_stating("/** @tw-abi u8 */");
    let wide = constants_stating("/** @tw-abi u16 */");
    let mut expected: Vec<String> = ["A", "N.B", "U.READ", "K.X"]
        .iter()
        .flat_map(|at| [stray("u8", at, "1"), stray("u16", at, "1")])
        .collect();
    expected.sort();
    for files in [
        [("a.d.ts", &*narrow), ("b.d.ts", &*wide)],
        [("a.d.ts", &*wide), ("b.d.ts", &*narrow)],
    ] {
        let (out, mut errors) = ir_errors_of(&files, None);
        errors.sort();
        assert_eq!(errors, expected, "{files:?}");
        assert_lines(
            &out,
            &[
                "get A(): AOne;",
                "  get B(): BOne;",
                "  get READ(): ReadOne;",
                "  static get X(): KX;",
                // No constant's declaration again, so the getter it was.
                "  get X(): KX;",
            ],
        );
        assert_eq!(out.matches("get ").count(), 5, "{files:?}:\n{out}");
        assert_no_line(&out, "const ");
    }
}

#[test]
fn a_static_side_declared_twice_states_its_constants_scalar_once() {
    for (first, second) in [
        ("/** @tw-abi u8 */", ""),
        ("", "/** @tw-abi u8 */"),
        ("/** @tw-abi u8 */", "/** @tw-abi u8 */"),
    ] {
        let src = format!(
            "interface K {{ readonly X: 1 }}
             declare var K: {{ new(): K; prototype: K; {first} readonly X: 1; }};
             declare var K: {{ new(): K; prototype: K; {second} readonly X: 1; }};"
        );
        let (out, errors) = ir_errors(&src);
        assert_eq!(errors, [""; 0], "{src}");
        assert_lines(&out, &["  static const X: u8 = 1;"]);
        assert_eq!(out.matches(" X").count(), 1, "{src}:\n{out}");
    }
    let (out, errors) = ir_errors(
        "interface K { readonly X: 1 }
         declare var K: { new(): K; prototype: K; /** @tw-abi u8 */ readonly X: 1; };
         declare var K: { new(): K; prototype: K; /** @tw-abi u16 */ readonly X: 1; };",
    );
    assert_eq!(errors, [stray("u8", "K.X", "1"), stray("u16", "K.X", "1")]);
    assert_lines(&out, &["  static get X(): KX;"]);
    assert_no_line(&out, "const ");
}

/// The error of the constant `at`, declared as `first` and again as
/// `other`.
fn redeclared(at: &str, first: &str, other: &str) -> String {
    format!(
        "`{at}` is declared as `{first}` and again as `{other}` (a constant has one value, and \
         the first declared is kept)"
    )
}

#[test]
fn a_constant_declared_again_with_another_value_is_an_error() {
    for (src, at, kept) in [
        (
            "declare const A: 1;
             declare const A: 2;",
            "A",
            "const A: f64 = 1;",
        ),
        (
            "declare namespace N { const A: 1; }
             declare namespace N { const A: 2; }",
            "N.A",
            "  const A: f64 = 1;",
        ),
        (
            "declare namespace Outer.Inner { const A: 1; const A: 2; }",
            "Outer.Inner.A",
            "    const A: f64 = 1;",
        ),
        (
            "declare var U: { readonly A: 1; };
             declare var U: { readonly A: 2; };",
            "U.A",
            "  const A: f64 = 1;",
        ),
        (
            "declare class C { static readonly A: 1; static readonly A: 2; }",
            "C.A",
            "  static const A: f64 = 1;",
        ),
        (
            "declare class C { static readonly A: 1; }
             declare namespace C { const A: 2; }",
            "C.A",
            "  static const A: f64 = 1;",
        ),
        (
            "interface K { m(): void; }
             declare var K: { new(): K; prototype: K; readonly A: 1; };
             declare var K: { new(): K; prototype: K; readonly A: 2; };",
            "K.A",
            "  static const A: f64 = 1;",
        ),
        (
            "declare enum Mode { Only = \"only\" }
             declare namespace Mode { const A: 1; const A: 2; }",
            "Mode.A",
            "  static const A: f64 = 1;",
        ),
    ] {
        // `text` validates the IR.
        let (out, errors) = ir_errors(src);
        assert_eq!(errors, [redeclared(at, "1", "2")], "{src}");
        assert_lines(&out, &[kept]);
        assert_eq!(out.matches(" A").count(), 1, "{src}:\n{out}");
    }

    // Each later value once, and the first's scalar is its own.
    let (out, errors) = ir_errors(
        "declare namespace N { /** @tw-abi u8 */ const A: 1; }
         declare namespace N { /** @tw-abi u16 */ const A: 2; const A: 0.5; }
         declare namespace N { const A: 2; const A: 1; }",
    );
    assert_eq!(
        errors,
        [redeclared("N.A", "1", "2"), redeclared("N.A", "1", "0.5")]
    );
    assert_eq!(out, "ir 1;\n\nnamespace N {\n  const A: u8 = 1;\n}\n");

    // An instance's declaration of the first folds as it did.
    let (out, errors) = ir_errors(
        "declare class C { static readonly A: 1; readonly A: 1; }
         declare namespace C { const A: 2; }",
    );
    assert_eq!(errors, [redeclared("C.A", "1", "2")]);
    assert_eq!(out, "ir 1;\n\nclass C {\n  static const A: f64 = 1;\n}\n");
}

#[test]
fn a_constant_another_file_declares_with_another_value_is_an_error() {
    let of = |value: &str| {
        format!(
            "declare const A: {value};
             declare namespace N {{ const B: {value}; }}
             declare var U: {{ readonly READ: {value}; }};
             interface K {{ m(): void; }}
             declare var K: {{ new(): K; prototype: K; readonly X: {value}; }};"
        )
    };
    let (one, two) = (of("1"), of("2"));
    for (files, first, other) in [
        ([("a.d.ts", &*one), ("b.d.ts", &*two)], "1", "2"),
        ([("a.d.ts", &*two), ("b.d.ts", &*one)], "2", "1"),
    ] {
        let (out, mut errors) = ir_errors_of(&files, None);
        let mut expected: Vec<String> = ["A", "N.B", "U.READ", "K.X"]
            .iter()
            .map(|at| redeclared(at, first, other))
            .collect();
        expected.sort();
        errors.sort();
        assert_eq!(errors, expected, "{files:?}");
        assert_eq!(out.matches("const ").count(), 4, "{files:?}:\n{out}");
        assert_eq!(
            out.matches(&format!(": f64 = {first};")).count(),
            4,
            "{files:?}:\n{out}"
        );
        assert_no_line(&out, "get ");
    }

    // A property that only the later file declares is one of the object.
    let (out, errors) = ir_errors_of(
        &[
            ("a.d.ts", "declare var U: { readonly A: 1; };"),
            (
                "b.d.ts",
                "declare var U: { readonly A: 1; /** @tw-abi u8 */ readonly B: 2; };",
            ),
        ],
        None,
    );
    assert_eq!(errors, [""; 0]);
    assert_eq!(
        out,
        "ir 1;\n\nnamespace U {\n  const A: f64 = 1;\n  const B: u8 = 2;\n}\n"
    );
}

#[test]
fn a_width_on_an_exported_classs_literal_is_an_error() {
    let (module, mut gctx) = crate::parse_source("declare class Dep { m(): void; }", None).unwrap();
    let path = std::env::temp_dir().join(format!("ts-gen-stray-{}.d.ts", std::process::id()));
    let provides = "export class Shape {
           static readonly SIDES: 4;
           /** @tw-abi u8 */ static readonly KIND: 7;
           constructor();
         }
         export const VERSION: 3;
         export const api: { f(): void; readonly LEVEL: 2; };";
    std::fs::write(&path, provides).unwrap();
    let resolved = crate::provides::resolve(path.to_str().unwrap(), &module, &mut gctx);
    std::fs::remove_file(&path).unwrap();
    let opts = Options {
        provides: resolved.unwrap(),
        ..Options::default()
    };
    let lowered = lower_with(&module, &gctx, &opts);
    let tags: Vec<&str> = (lowered.stray_tags.iter())
        .map(|t| t.message.as_str())
        .collect();
    assert_eq!(tags, [stray("u8", "Shape.KIND", "7")]);
    // An export's value is one JS reads, so it is no constant, and an
    // exported namespace holds functions alone.
    let out = text(&lowered);
    assert_lines(
        &out,
        &[
            "export namespace api {",
            "export class Shape {",
            "  static get SIDES(): ShapeSides;",
            "  static get KIND(): ShapeKind;",
        ],
    );
    assert_no_line(&out, "const ");
}

#[test]
fn a_side_file_states_a_constants_width() {
    let input = "interface Node { readonly ELEMENT_NODE: 1; }
         declare var Node: { prototype: Node; new (): Node; readonly ELEMENT_NODE: 1; };
         declare class Shape { static readonly SIDES: 4; static readonly BELOW: -1; }";
    let out = ir_annotated(
        input,
        "declare class Node { /** @tw-abi u16 */ static readonly ELEMENT_NODE: number; }
         declare class Shape { /** @tw-abi u8 */ static readonly SIDES: 4; }",
    )
    .unwrap();
    assert_lines(
        &out,
        &[
            "  static const ELEMENT_NODE: u16 = 1;",
            "  static const SIDES: u8 = 4;",
            "  static const BELOW: f64 = -1;",
        ],
    );
    assert_no_line(&out, "get ");

    // The instance's declaration is none of the constant, whichever
    // type the side file writes.
    for side in [
        "interface Node { /** @tw-abi u16 */ readonly ELEMENT_NODE: number; }",
        "interface Node { /** @tw-abi u16 */ readonly ELEMENT_NODE: 1; }",
    ] {
        let errors = ir_annotated(input, side).unwrap_err();
        assert_eq!(errors, [stray("u16", "Node.ELEMENT_NODE", "1")], "{side}");
    }
    // As is a static that is no constant.
    let errors = ir_annotated(
        "declare class C { static count: 3; m(): 2; }",
        "declare class C {
           /** @tw-abi u8 */ static count: number;
           /** @tw-abi u8 */ m(): number;
         }",
    )
    .unwrap_err();
    assert_eq!(
        errors,
        [stray("u8", "C.count", "3"), stray("u8", "C.m", "2")]
    );

    let errors = ir_annotated(
        input,
        "declare class Shape { /** @tw-abi u16 */ static readonly BELOW: number; }",
    )
    .unwrap_err();
    assert_eq!(
        errors,
        ["`Shape` static property `BELOW`: type `-1` cannot cross as `@tw-abi u16` (a literal takes a scalar that holds its value exactly)"]
    );
}

#[test]
fn a_const_variable_of_a_numeric_literal_is_a_constant() {
    let out = ir("declare namespace GPUBufferUsage {
           const MAP_READ: 1;
           /** @tw-abi u32 */ const MAP_WRITE: 2;
           let cursor: 5;
           var depth: 6;
           const LABEL: \"usage\";
           const EITHER: 1 | 2;
         }
         /** The version. */
         declare const VERSION: 3;
         declare var REVISION: 4;");
    assert_lines(
        &out,
        &[
            "namespace GPUBufferUsage {",
            "  const MAP_READ: f64 = 1;",
            "  const MAP_WRITE: u32 = 2;",
            "  get cursor(): CursorFive;",
            "  set cursor(value: CursorFive);",
            "  get depth(): DepthSix;",
            "  set depth(value: DepthSix);",
            "  get LABEL(): LabelUsage;",
            "  get EITHER(): EitherKind;",
            "/// The version.",
            "const VERSION: f64 = 3;",
            "get REVISION(): RevisionFour;",
            "set REVISION(value: RevisionFour);",
        ],
    );
    assert_no_line(&out, "get MAP_");
    assert_no_line(&out, "get VERSION");
}

#[test]
fn a_literal_whose_read_is_tagged_to_throw_is_no_constant() {
    let out = ir(r#"declare class Shape {
           /** @throws {RangeError} */
           static readonly LIMIT: 9;
         }
         /** @throws {RangeError} */
         declare const GUARDED: 3;
         /** @throws {RangeError} */
         declare var Flags: { readonly A: 1 };
         /** @throws when detached */
         declare const PLAIN: 4;"#);
    assert_lines(
        &out,
        &[
            "  static get LIMIT(): ShapeLimit throws RangeErr;",
            "get GUARDED(): GuardedThree throws RangeErr;",
            "get Flags(): Flags2 throws RangeErr;",
            "set Flags(value: Flags2);",
            "const PLAIN: f64 = 4;",
        ],
    );
    assert_eq!(out.matches("const ").count(), 1, "{out}");
    assert_no_line(&out, "namespace");
}

#[test]
fn a_literal_variable_of_a_module_is_set_where_js_assigns_it() {
    let out = ir(r#"declare module "m" {
           export const LEVEL: 2;
           export let cursor: 5;
           export var Kept: { readonly READ: 1 };
           export function take(k: typeof Kept): void;
           export namespace config { let depth: 7; const MAX: 8; }
         }"#);
    assert_lines(
        &out,
        &[
            "  const LEVEL: f64 = 2;",
            "  get cursor(): CursorFive;",
            "  get Kept(): Kept2;",
            "    get depth(): DepthSeven;",
            "    set depth(value: DepthSeven);",
            "    const MAX: f64 = 8;",
        ],
    );
    assert_no_line(&out, "set cursor");
    assert_no_line(&out, "set Kept");
}

#[test]
fn a_modules_constant_is_one_it_exports() {
    let (module, gctx) = crate::parse_source(
        "export declare const VERSION: 3;
         declare const LOCAL: 4;
         declare const _PORT: 80;
         export { _PORT as PORT };
         export declare namespace Usage { const READ: 1; }
         export declare class Shape { static readonly SIDES: 4; }",
        Some("lib"),
    )
    .unwrap();
    let out = printed(&lower(&module, &gctx));
    assert_lines(
        &out,
        &[
            "module \"lib\" {",
            "  const VERSION: f64 = 3;",
            "  const _PORT: f64 = 80;",
            "    const READ: f64 = 1;",
            "    static const SIDES: f64 = 4;",
            "  export { VERSION, _PORT as PORT, Usage, Shape };",
        ],
    );
    assert_no_line(&out, "LOCAL");
    assert_no_line(&out, "enum");
}

#[test]
fn a_namespaces_constant_folds_into_the_class_of_its_name() {
    let out = ir("declare class Usage { readonly READ: 1; }
         declare namespace Usage { const READ: 1; const WRITE: 2; let level: 3; }");
    assert_lines(
        &out,
        &[
            "class Usage {",
            "  static const READ: f64 = 1;",
            "  static const WRITE: f64 = 2;",
            "  static get level(): UsageLevel;",
        ],
    );
    assert_no_line(&out, "namespace");
    assert_no_line(&out, "get READ");
}

#[test]
fn an_object_of_constants_is_a_namespace_of_them() {
    let out = ir("/** Which nodes to show. */
         declare var Filter: {
           /** Accepts the node. */
           readonly ACCEPT: 1;
           readonly REJECT: 2;
           /** @tw-abi u32 */
           readonly SHOW_ALL: 0xFFFFFFFF;
         };
         declare let Level: { readonly LOW: 0; };
         declare const Depth: { readonly DEEP: -1; };");
    assert_eq!(
        out,
        "ir 1;

namespace Filter {
  /// Accepts the node.
  const ACCEPT: f64 = 1;
  const REJECT: f64 = 2;
  const SHOW_ALL: u32 = 4294967295;
}

namespace Level {
  const LOW: f64 = 0;
}

namespace Depth {
  const DEEP: f64 = -1;
}
"
    );
}

#[test]
fn an_object_of_constants_sits_beside_the_type_of_its_name() {
    // lib.dom's `NodeFilter`: a union alias and a value of one name.
    let out = ir("interface Node {}
         type NodeFilter = ((node: Node) => number) | { acceptNode(node: Node): number; };
         declare var NodeFilter: { readonly FILTER_ACCEPT: 1; readonly FILTER_REJECT: 2; };
         declare function walk(filter: NodeFilter): void;");
    assert_lines(
        &out,
        &[
            "namespace NodeFilter {",
            "  const FILTER_ACCEPT: f64 = 1;",
            "  const FILTER_REJECT: f64 = 2;",
            "walk(filter: NodeFilter) throws;",
            "enum NodeFilter {",
        ],
    );
    assert_no_line(&out, "get ");
    assert_no_line(&out, "NodeFilter2");
    assert_eq!(out.matches("enum ").count(), 1, "{out}");

    // It folds into an `enum` of its name, as a namespace of that name
    // does, though TypeScript rejects the two.
    let folded = ir("declare enum Mode { Only = \"only\" }
         declare var Mode: { readonly ON: 1; };");
    assert_eq!(
        folded,
        "ir 1;\n\nenum Mode {\n  @js(\"only\") Only;\n  static const ON: f64 = 1;\n}\n"
    );

    let beside = ir("interface Opts { depth?: number; }
         declare namespace Opts { interface Inner { a: string; } }
         declare var Opts: { readonly DEEP: 9; };");
    assert_lines(
        &beside,
        &[
            "namespace Opts {",
            "  interface Inner {",
            "  const DEEP: f64 = 9;",
        ],
    );
    assert_eq!(beside.matches("namespace ").count(), 1, "{beside}");
}

#[test]
fn an_object_of_constants_is_exported_as_its_namespace() {
    let (module, gctx) = crate::parse_source(
        "export declare var Filter: { readonly ACCEPT: 1; };
         declare var Hidden: { readonly A: 1; };
         export declare namespace Outer { var Inner: { readonly B: 2; }; }
         export {};",
        Some("lib"),
    )
    .unwrap();
    let out = printed(&lower(&module, &gctx));
    assert_lines(
        &out,
        &[
            "  namespace Filter {",
            "    const ACCEPT: f64 = 1;",
            "    namespace Inner {",
            "      const B: f64 = 2;",
            "  export { Filter, Outer };",
        ],
    );
    // One the module keeps to itself has no value, as any variable.
    assert_no_line(&out, "const A:");
    assert_no_line(&out, "namespace Hidden");
}

#[test]
fn an_object_with_any_other_member_is_a_value_of_its_interface() {
    for members in [
        "readonly A: 1; readonly b: string;",
        "readonly A: 1; B: 2;",
        "readonly A: 1; readonly B?: 2;",
        "readonly A: 1; readonly B: 2 | 3;",
        "readonly A: 1; readonly B: \"b\";",
        "readonly A: 1; m(): void;",
    ] {
        let out = ir(&format!("declare var Mixed: {{ {members} }};"));
        assert!(out.contains("\nget Mixed(): "), "{out}");
        assert!(out.contains("\nset Mixed(value: "), "{out}");
        assert_no_line(&out, "const");
        assert_no_line(&out, "namespace");
    }
    // The static side of an interface of its name is a class's.
    let merged = ir("interface Both { m(): void; }
         declare var Both: { prototype: Both; readonly A: 1; };");
    assert_lines(&merged, &["class Both {", "  static const A: f64 = 1;"]);
    assert_no_line(&merged, "namespace");
}

#[test]
fn a_constant_the_ir_has_no_form_for_stays_a_getter() {
    // Named as a type of its container.
    let typed = ir("declare const Mode: 1;
         interface Mode { m(): void; }
         declare namespace N { const Level: 2; interface Level { m(): void; } }");
    assert_lines(
        &typed,
        &[
            "@js(name = \"Mode\")",
            "get mode(): ModeOne;",
            "  @js(name = \"Level\")",
            "  get level(): LevelTwo;",
        ],
    );
    assert_no_line(&typed, "const");

    // Beside another property of its name.
    let twice = ir("declare class C { static readonly A: 1; }
         declare namespace C { let A: 1; let B: 3; const B: 3; }");
    assert_no_line(&twice, "const");

    // Beside the getter it would be, which it declares again.
    let again = ir("declare namespace G { const B: 1; let B: 1; }
         declare const T: 2;
         declare var T: 2;");
    assert_eq!(again.matches("get B(): ").count(), 1, "{again}");
    assert_eq!(again.matches("get T(): ").count(), 1, "{again}");
    assert_no_line(&again, "const");

    // Beside a value of its name that a namespace of the object's holds.
    let held = ir("declare var Usage: { readonly READ: 1; };
         declare namespace Usage { const READ: 2; }");
    assert_lines(&held, &["get Usage(): Usage2;", "  const READ: f64 = 2;"]);
    assert_eq!(held.matches("const ").count(), 1, "{held}");

    // A name the IR escapes.
    let escaped = ir("declare namespace N { const str: 1; }
         declare class C { static readonly \"new\": 1; }
         declare var Any: { readonly A: 1; };");
    assert_lines(
        &escaped,
        &[
            "  const str: f64 = 1;",
            "  @js(name = \"new\")",
            "  static get new_(): CNew;",
            "get Any(): Any2;",
        ],
    );
    assert_no_line(&escaped, "const new");
    assert_no_line(&escaped, "const A");
}

#[test]
fn a_constant_takes_its_static_declarations_doc() {
    let out = ir("interface Node {
           /** An instance's. */ readonly ELEMENT_NODE: 1;
           /** A text node. */ readonly TEXT_NODE: 3;
         }
         declare var Node: {
           prototype: Node;
           new (): Node;
           /** An element. */ readonly ELEMENT_NODE: 1;
           readonly TEXT_NODE: 3;
         };");
    assert_lines(
        &out,
        &[
            "  /// An element.",
            "  static const ELEMENT_NODE: f64 = 1;",
            "  /// A text node.",
            "  static const TEXT_NODE: f64 = 3;",
        ],
    );
    assert_no_line(&out, "An instance's.");
}

#[test]
fn a_symbol_keyed_literal_is_no_constant() {
    let out = ir("declare class S {
           static readonly [Symbol.iterator]: 17;
           static readonly [Symbol.foo]: 1;
           static get [Symbol.toStringTag](): 3;
           static readonly A: 1;
         }
         interface W { m(): void; }
         declare var W: {
           prototype: W;
           new (): W;
           readonly [Symbol.iterator]: 3;
           readonly B: 2;
         };");
    assert_lines(
        &out,
        &[
            "  @js(symbol = iterator)",
            "  static get iterator(): SIterator;",
            "  @js(symbol = toStringTag)",
            "  static get toStringTag(): SToStringTag;",
            "  static const A: f64 = 1;",
            "  static const B: f64 = 2;",
        ],
    );
    assert_eq!(out.matches("const ").count(), 2, "{out}");
    assert_no_line(&out, "[Symbol.");
    // A symbol that is no well-known one has no IR form.
    assert_no_line(&out, "foo");

    // An object with a symbol-keyed property is no object of constants.
    let object = ir("declare var V: { readonly [Symbol.iterator]: 3; readonly A: 1; };");
    assert!(object.contains("\nget V(): "), "{object}");
    assert_no_line(&object, "const ");
    assert_no_line(&object, "namespace");
}

#[test]
fn a_literal_that_is_no_finite_number_is_no_constant() {
    let (module, gctx) = crate::parse_source(
        "declare class C {
           static readonly BELOW: -1e400;
           static readonly ABOVE: 1e400;
           static readonly MOST: 1.7976931348623157e308;
         }
         declare const INF: 1e400;
         declare var Limits: { readonly TOP: 1e400; };",
        None,
    )
    .unwrap();
    let lowered = lower(&module, &gctx);
    let out = ts_gen_abi::text::print(&lowered.ir);
    assert_lines(
        &out,
        &[
            "  static get BELOW(): CBelow;",
            "  static get ABOVE(): CAbove;",
            "  static const MOST: f64 = 1.7976931348623157e308;",
            "get Limits(): Limits2;",
        ],
    );
    assert!(out.contains("\nget INF(): "), "{out}");
    assert_eq!(out.matches("const ").count(), 1, "{out}");
    // The IR has no literal of it, as before.
    assert!(ts_gen_abi::validate::validate(&lowered.ir).is_err());
}

#[test]
fn an_object_of_constants_a_type_query_names_stays_a_value() {
    let out = ir("declare var Flags: { readonly A: 1; };
         declare function take(flags: typeof Flags): void;
         declare namespace NS { var Inner: { readonly B: 2; }; }
         declare var one: typeof NS.Inner.B;
         declare var Other: { readonly C: 3; };");
    assert_lines(
        &out,
        &[
            "get Flags(): Flags2;",
            "set Flags(value: Flags2);",
            "take(flags: Any) throws;",
            "  get Inner(): Inner2;",
            "namespace Other {",
            "  const C: f64 = 3;",
        ],
    );
    assert_eq!(out.matches("const ").count(), 1, "{out}");
    assert_no_line(&out, "namespace Flags");
    assert_no_line(&out, "namespace Inner");
}

/// The object of constants `Flags` stays a value under `rest`, which
/// names it in a `typeof` query.
#[track_caller]
fn assert_queried(rest: &str) {
    let src = format!(
        "declare var Flags: {{ readonly A: 1; }};
         declare var Other: {{ readonly C: 3; }};
         {rest}"
    );
    let (module, gctx) = crate::parse_source(&src, None).unwrap();
    let out = text(&lower(&module, &gctx));
    assert_lines(&out, &["namespace Other {", "  const C: f64 = 3;"]);
    assert!(out.contains("get Flags(): Flags2;"), "{rest}:\n{out}");
    assert!(out.contains("set Flags(value: Flags2);"), "{rest}:\n{out}");
    assert_eq!(out.matches("const ").count(), 1, "{rest}:\n{out}");
}

#[test]
fn a_type_query_in_a_functions_constraint_names_a_value() {
    assert_queried("declare function c<T extends typeof Flags>(x: T): T;");
    assert_queried("interface I { m<T extends typeof Flags>(x: T): T; }");
    assert_queried("declare var f: <T extends typeof Flags>(x: T) => T;");
}

#[test]
fn a_type_query_in_a_classs_constraint_names_a_value() {
    assert_queried("declare class C<T extends typeof Flags> { m(): T; }");
    assert_queried("interface I<T extends typeof Flags> { m(): T; }");
    assert_queried("type Held<T extends typeof Flags> = T[];");
}

#[test]
fn a_type_query_in_a_default_names_a_value() {
    assert_queried("declare function d<T = typeof Flags>(x: T): T;");
    assert_queried("declare class C<T = typeof Flags> { m(): T; }");
}

#[test]
fn a_type_query_in_a_type_predicate_names_a_value() {
    assert_queried("declare function is(x: unknown): x is typeof Flags;");
    assert_queried("interface I { is(x: unknown): asserts x is typeof Flags; }");
}

#[test]
fn a_type_query_in_a_call_signature_names_a_value() {
    assert_queried("interface Call { (flags: typeof Flags): void; }");
    assert_queried("interface Make { new (flags: typeof Flags): Make; }");
    assert_queried("interface Keyed { [key: string]: typeof Flags; }");
}

#[test]
fn a_type_query_in_a_conditional_type_names_a_value() {
    assert_queried("type Cond<T> = T extends typeof Flags ? 1 : 2;");
    assert_queried("type Cond<T> = T extends string ? typeof Flags : never;");
}

#[test]
fn a_type_query_in_a_mapped_or_indexed_type_names_a_value() {
    assert_queried("type Flag = typeof Flags[keyof typeof Flags];");
    assert_queried("type Named = { [K in keyof typeof Flags]: string };");
}

#[test]
fn a_type_query_of_a_nested_path_names_each_segment() {
    assert_queried(
        "declare namespace NS { var Flags: { readonly B: 2; }; }
         declare function n<T extends typeof NS.Flags>(x: T): T;",
    );
    assert_queried("declare function a<T extends typeof Flags.A>(x: T): T;");
    // An import type's qualifier is a path into its module.
    assert_queried("declare function i<T extends typeof import(\"m\").Flags>(x: T): T;");
}

#[test]
fn a_type_query_in_a_dropped_declaration_names_a_value() {
    // Whichever declaration writes it, lowered or not.
    assert_queried(
        "declare module \"m\" { function hidden(flags: typeof Flags): void; export {}; }",
    );
    assert_queried("declare class D extends Base<typeof Flags> {}");
}

#[test]
fn a_type_query_in_the_provides_file_names_a_value() {
    let src = "declare var Flags: { readonly A: 1; };
         declare var Other: { readonly C: 3; };";
    let out = ir_providing(src, "export function take(flags: typeof Flags): void;");
    assert_lines(
        &out,
        &[
            "get Flags(): Flags2;",
            "set Flags(value: Flags2);",
            "namespace Other {",
        ],
    );
    assert_eq!(out.matches("const ").count(), 1, "{out}");
    let constraint = ir_providing(
        src,
        "export class Held<T extends typeof Flags> { m(): void; }",
    );
    assert_lines(&constraint, &["get Flags(): Flags2;"]);
}

#[test]
fn a_type_query_in_a_side_file_names_a_value() {
    let out = ir_annotated(
        "declare var Flags: { readonly A: 1; };
         interface I { flags(): object; }",
        "interface I { /** @retype */ flags(): typeof Flags; }",
    )
    .unwrap();
    assert_lines(&out, &["get Flags(): Flags2;"]);
    assert_no_line(&out, "const ");
}

#[test]
fn a_type_query_of_an_import_alias_names_what_it_aliases() {
    assert_queried("declare namespace N { import F = Flags; function take(x: typeof F): void; }");
    // Each segment of the path it aliases.
    assert_queried(
        "declare namespace NS { var Flags: { readonly B: 2; }; }
         declare namespace N { import F = NS.Flags; function take(x: typeof F): void; }",
    );
    // An alias of an alias.
    assert_queried(
        "declare namespace N {
           import F = Flags;
           import G = F;
           function take(x: typeof G.A): void;
         }",
    );
}

#[test]
fn a_type_query_of_a_renamed_export_names_what_it_exports() {
    assert_queried(
        "declare module \"a\" { const Flags: { readonly A: 1; }; export { Flags as Bits }; }
         declare module \"b\" {
           import { Bits } from \"a\";
           export function take(x: typeof Bits): void;
         }",
    );
    // Exported again from another module, and imported under a third name.
    assert_queried(
        "declare module \"a\" { export const Flags: { readonly A: 1; }; }
         declare module \"c\" { export { Flags as Bits } from \"a\"; }
         declare module \"b\" {
           import { Bits as B } from \"c\";
           export function take(x: typeof B): void;
         }",
    );
}

#[test]
fn a_type_query_of_a_renamed_import_names_what_it_imports() {
    let a = "export declare const Flags: { readonly A: 1; };
         export declare const Other: { readonly C: 3; };";
    let b = "import { Flags as F } from \"./a\";
         export declare function take(x: typeof F): void;";
    for files in [
        [("a.d.ts", a), ("b.d.ts", b)],
        [("b.d.ts", b), ("a.d.ts", a)],
    ] {
        let (out, errors) = ir_errors_of(&files, Some("lib"));
        assert_eq!(errors, [""; 0]);
        assert_lines(
            &out,
            &[
                "  get Flags(): Flags2;",
                "  namespace Other {",
                "    const C: f64 = 3;",
            ],
        );
        assert_eq!(out.matches("const ").count(), 1, "{out}");
    }

    // A default import is one of `default`, which the module exports a
    // value as.
    let a = "declare const Flags: { readonly A: 1; };
         export default Flags;
         export declare const Other: { readonly C: 3; };";
    let b = "import F from \"./a\";
         export declare function take(x: typeof F): void;";
    let (out, errors) = ir_errors_of(&[("a.d.ts", a), ("b.d.ts", b)], Some("lib"));
    assert_eq!(errors, [""; 0]);
    assert_lines(&out, &["  get Flags(): Flags2;", "    const C: f64 = 3;"]);
    assert_eq!(out.matches("const ").count(), 1, "{out}");
}

#[test]
fn a_type_query_indexed_by_a_string_literal_names_it() {
    assert_queried("declare function take(x: (typeof globalThis)[\"Flags\"]): void;");
    assert_queried("declare function take(x: (typeof import(\"m\"))[\"Flags\"]): void;");
    assert_queried(
        "declare namespace NS { var Flags: { readonly B: 2; }; }
         declare function take(x: (typeof globalThis)[\"NS\"][\"Flags\"]): void;",
    );
}

#[test]
fn a_name_a_type_query_reaches_another_way_is_not_followed() {
    // An index that is no string literal written in place.
    let out = ir("declare var Flags: { readonly A: 1; };
         type Key = \"Flags\";
         declare function take(x: (typeof globalThis)[Key]): void;");
    assert_lines(&out, &["namespace Flags {", "  const A: f64 = 1;"]);
    assert_no_line(&out, "get Flags");
}

#[test]
fn an_attr_states_no_width_of_a_literal_that_is_no_constant() {
    let stray_tags = |attr: &str| {
        let (module, mut gctx) = crate::parse_source(
            "declare class Shape { static readonly SIDES: 4; readonly dimensions: 2; }",
            None,
        )
        .unwrap();
        let attrs = crate::parse::attr::parse_all(&[attr.to_string()]).unwrap();
        let errors = crate::parse::attr::apply(&mut gctx, &module, &attrs, None);
        assert_eq!(errors, [""; 0]);
        lower(&module, &gctx).stray_tags
    };
    assert_eq!(stray_tags("Shape.SIDES=abi(u8)"), []);
    assert_eq!(
        stray_tags("Shape.dimensions=abi(u8)"),
        [super::StrayTag {
            message: stray("u8", "Shape.dimensions", "2"),
            overlaid: true,
        }]
    );
}

/// The IR of `src` with the `--attr` pairs `attrs`, or their errors.
fn ir_attr(src: &str, attrs: &[&str]) -> Result<String, Vec<String>> {
    let (module, mut gctx) = crate::parse_source(src, None).unwrap();
    let attrs: Vec<String> = attrs.iter().map(|a| a.to_string()).collect();
    let attrs = crate::parse::attr::parse_all(&attrs).unwrap();
    let errors = crate::parse::attr::apply(&mut gctx, &module, &attrs, None);
    match errors.is_empty() {
        true => Ok(printed(&lower(&module, &gctx))),
        false => Err(errors),
    }
}

/// A constant in each form it lowers from, and a property beside it.
const TAGGED_CONSTANTS: &str = r#"
declare class Shape { static readonly SIDES: 4; static readonly label: string; }
interface Node { readonly ELEMENT_NODE: 1; }
declare var Node: { prototype: Node; new (): Node; readonly ELEMENT_NODE: 1; readonly TEXT_NODE: 3; };
declare namespace Usage { const MAP_READ: 1; }
declare const VERSION: 3;
declare const version: string;
declare var Filter: { readonly ACCEPT: 1; };
declare module "m" { export const LEVEL: 2; }
"#;

#[test]
fn a_constant_states_the_tags_of_its_declaration() {
    let out = ir(r#"
declare class Shape {
  /**
   * How many sides.
   * @tw-feature geometry
   */
  static readonly SIDES: 4;
  /** @deprecated Use `SIDES`. */
  static readonly EDGES: 4;
  /** @deprecated */
  static get OLD(): 5;
}
interface Node { readonly nodeType: number; }
declare var Node: {
  prototype: Node;
  new (): Node;
  /**
   * @tw-feature dom
   * @tw-feature nodes
   * @deprecated
   */
  readonly ELEMENT_NODE: 1;
};
declare namespace Usage {
  /** @tw-feature gpu */
  const MAP_READ: 1;
  /**
   * Mapped to write.
   * @deprecated Use `MAP_READ`.
   */
  const MAP_WRITE: 2;
}
/**
 * The version.
 * @tw-feature meta
 * @deprecated
 */
declare const VERSION: 3;
declare module "m" {
  /**
   * @tw-feature levels
   * @deprecated It is fixed.
   */
  export const LEVEL: 2;
}
"#);
    assert!(
        !out.contains("/// @") && !out.contains("tw-feature"),
        "{out}"
    );
    for decl in [
        "  /// How many sides.\n  @feature(\"geometry\")\n  static const SIDES: f64 = 4;",
        "  @deprecated(\"Use `SIDES`.\")\n  static const EDGES: f64 = 4;",
        "  @deprecated\n  static const OLD: f64 = 5;",
        "  @feature(\"dom\", \"nodes\")\n  @deprecated\n  static const ELEMENT_NODE: f64 = 1;",
        "  @feature(\"gpu\")\n  const MAP_READ: f64 = 1;",
        "  /// Mapped to write.\n  @deprecated(\"Use `MAP_READ`.\")\n  const MAP_WRITE: f64 = 2;",
        "/// The version.\n@feature(\"meta\")\n@deprecated\nconst VERSION: f64 = 3;",
        "  @feature(\"levels\")\n  @deprecated(\"It is fixed.\")\n  const LEVEL: f64 = 2;",
    ] {
        assert!(out.contains(decl), "no\n{decl}\nin\n{out}");
    }
}

#[test]
fn a_side_file_and_an_attr_state_the_feature_of_a_constant() {
    let side = r#"
declare class Shape { /** @tw-feature geometry */ static readonly SIDES: number; }
declare class Node {
  /** @tw-feature dom */
  static readonly ELEMENT_NODE: number;
  /** @tw-feature text */
  static readonly TEXT_NODE: 3;
}
/** @tw-feature meta */
declare const VERSION: unknown;
/** @tw-feature filters */
declare const Filter: unknown;
/** @tw-feature levels */
declare const LEVEL: unknown;
"#;
    let attrs = [
        "Shape.SIDES=feature(geometry),Node.TEXT_NODE=feature(text)",
        "VERSION=feature(meta),Filter=feature(filters),LEVEL=feature(levels)",
    ];
    let annotated = ir_annotated(TAGGED_CONSTANTS, side).unwrap();
    let attributed = ir_attr(TAGGED_CONSTANTS, &attrs).unwrap();
    for (out, both) in [(&annotated, true), (&attributed, false)] {
        for decl in [
            "  @feature(\"geometry\")\n  static const SIDES: f64 = 4;",
            "  @feature(\"text\")\n  static const TEXT_NODE: f64 = 3;",
            "@feature(\"meta\")\nconst VERSION: f64 = 3;",
            "@feature(\"filters\")\nnamespace Filter {\n  const ACCEPT: f64 = 1;",
            "  @feature(\"levels\")\n  const LEVEL: f64 = 2;",
        ] {
            assert!(out.contains(decl), "no\n{decl}\nin\n{out}");
        }
        // Only a side file's `static` names the static of the two.
        let element = "  @feature(\"dom\")\n  static const ELEMENT_NODE: f64 = 1;";
        assert_eq!(out.contains(element), both, "{out}");
    }
    assert_eq!(
        ir_attr(TAGGED_CONSTANTS, &["Node.ELEMENT_NODE=feature(dom)"]).unwrap_err(),
        [
            "`Node.ELEMENT_NODE=feature`: `Node.ELEMENT_NODE` is both a property and a static \
          property; annotate it with a side file, where `static` says which"
        ]
    );
    // What a namespace or an object of constants declares has no path.
    for (attr, name) in [
        ("Usage.MAP_READ=feature(gpu)", "Usage"),
        ("Filter.ACCEPT=feature(a)", "Filter"),
    ] {
        assert_eq!(
            ir_attr(TAGGED_CONSTANTS, &[attr]).unwrap_err(),
            [format!(
                "`{}`: no declaration named `{name}`",
                attr.split('(').next().unwrap()
            )]
        );
    }
}

#[test]
fn an_object_of_constants_states_its_tags_as_its_namespace() {
    let out = ir(r#"
/**
 * What a filter says.
 * @tw-feature filters
 * @deprecated Use `Filter`.
 */
declare var NodeFilter: {
  /** @tw-feature accept */
  readonly FILTER_ACCEPT: 1;
  /** @deprecated */
  readonly FILTER_REJECT: 2;
};
declare module "m" {
  /** @tw-feature flags */
  export const Flags: { readonly A: 1; };
}
"#);
    for decl in [
        "@feature(\"filters\")\n@deprecated(\"Use `Filter`.\")\nnamespace NodeFilter {\n  \
         @feature(\"accept\")\n  const FILTER_ACCEPT: f64 = 1;\n  \
         @deprecated\n  const FILTER_REJECT: f64 = 2;\n}",
        "  @feature(\"flags\")\n  namespace Flags {\n    const A: f64 = 1;",
    ] {
        assert!(out.contains(decl), "no\n{decl}\nin\n{out}");
    }

    // The variable is a block of the namespace of its name.
    let beside = ir("
/** @tw-feature a
 * @deprecated */
declare var Flags: { readonly A: 1; };
/** @tw-feature b */
declare namespace Flags { function f(): void; }
/** @deprecated */
declare var Bits: { readonly A: 1; };
/** @deprecated twice */
declare var Bits: { readonly B: 2; };
");
    assert!(
        beside.contains("@feature(\"a\", \"b\")\nnamespace Flags {"),
        "{beside}"
    );
    // Deprecated when each of them is, with the first note there is.
    assert!(
        beside.contains("@deprecated(\"twice\")\nnamespace Bits {"),
        "{beside}"
    );
    assert_eq!(beside.matches("@deprecated").count(), 1, "{beside}");

    // Folded into an `enum`, its constants keep its features, as the
    // values of a namespace merged into a class do.
    let folded = ir("declare enum Mode { Only = \"only\" }
/** @tw-feature modes
 * @deprecated */
declare var Mode: { /** @tw-feature on */ readonly ON: 1; readonly OFF: 0; };");
    assert_eq!(
        folded,
        "ir 1;\n\nenum Mode {\n  @js(\"only\") Only;\n  @feature(\"modes\", \"on\")\n  \
         static const ON: f64 = 1;\n  @feature(\"modes\")\n  static const OFF: f64 = 0;\n}\n"
    );
}

#[test]
fn the_instances_declaration_of_a_constant_is_left_out_with_its_tags() {
    let out = ir(r#"
interface Node {
  /**
   * @tw-feature instances
   * @deprecated Read it of `Node`.
   */
  readonly ELEMENT_NODE: 1;
  /**
   * A text node.
   * @tw-feature instances
   * @deprecated
   */
  readonly TEXT_NODE: 3;
  /** A comment. */
  readonly COMMENT_NODE: 8;
}
declare var Node: {
  prototype: Node;
  new (): Node;
  /**
   * @tw-feature dom
   * @deprecated Gone.
   */
  readonly ELEMENT_NODE: 1;
  readonly TEXT_NODE: 3;
  /** @deprecated */
  readonly COMMENT_NODE: 8;
};
"#);
    assert_eq!(
        out,
        "ir 1;\n\nclass Node {\n  new() throws;\n  @feature(\"dom\")\n  @deprecated(\"Gone.\")\n  \
         static const ELEMENT_NODE: f64 = 1;\n  /// A text node.\n  \
         static const TEXT_NODE: f64 = 3;\n  /// A comment.\n  @deprecated\n  \
         static const COMMENT_NODE: f64 = 8;\n}\n"
    );
}

#[test]
fn a_constant_declared_again_states_what_a_declaration_of_several_blocks_does() {
    let out = ir(r#"
declare namespace N {
  /** @deprecated first */
  const A: 1;
  /** @tw-feature a */
  const B: 2;
  /** @deprecated */
  const C: 3;
}
declare namespace N {
  /** @deprecated second */
  const A: 1;
  /**
   * The second.
   * @tw-feature b
   * @tw-feature a
   */
  const B: 2;
  const C: 3;
}
declare class K {
  /** @deprecated */
  static readonly X: 1;
  static readonly Y: 2;
}
/** @tw-feature extra */
declare namespace K {
  /** @deprecated */
  const X: 1;
  /** @tw-feature more */
  const Y: 2;
}
"#);
    assert_eq!(
        out,
        "ir 1;\n\nnamespace N {\n  @deprecated(\"first\")\n  const A: f64 = 1;\n  \
         /// The second.\n  @feature(\"a\", \"b\")\n  const B: f64 = 2;\n  const C: f64 = 3;\n}\n\n\
         class K {\n  @feature(\"extra\")\n  @deprecated\n  static const X: f64 = 1;\n  \
         @feature(\"extra\", \"more\")\n  static const Y: f64 = 2;\n}\n"
    );
}

#[test]
fn an_implemented_interfaces_literal_is_the_classes_member_beside_its_constant() {
    // The class has a member of each property it implements (IR.md §4),
    // so its copy of one is no declaration of the constant.
    let (text, warnings) = std_ir(
        "interface Base { readonly DEPTH: 256; }
         interface Mixin { readonly LEVEL: 3; mix(): void; }
         interface Context extends Base, Mixin { m(): void; }
         declare var Context: {
           prototype: Context;
           new (): Context;
           readonly DEPTH: 256;
           readonly LEVEL: 3;
         };",
    );
    assert_eq!(
        class_of(&text, "Context"),
        "class Context implements Base, Mixin {
  new() throws;
  static const DEPTH: f64 = 256;
  static const LEVEL: f64 = 3;
  m() throws;
  get DEPTH(): ContextDepth;
  get LEVEL(): ContextLevel;
  mix() throws;
}"
    );
    assert_eq!(warnings, [""; 0]);

    // Nor is its own declaration of the interface's property.
    let (text, warnings) = std_ir(
        "interface Level { readonly LEVEL: 3; }
         interface Own extends Level { readonly LEVEL: 3; readonly ONLY: 4; }
         declare var Own: {
           prototype: Own;
           new (): Own;
           readonly LEVEL: 3;
           readonly ONLY: 4;
         };",
    );
    assert_eq!(
        class_of(&text, "Own"),
        "class Own implements Level {
  new() throws;
  static const LEVEL: f64 = 3;
  static const ONLY: f64 = 4;
  get LEVEL(): OwnLevel;
}"
    );
    assert_eq!(warnings, [""; 0]);
}

#[test]
fn an_interfaces_constants_are_its_own() {
    // A static is the interface's alone (IR.md §4): a class implementing
    // it has the instance's property, and no constant it doesn't declare.
    let (text, warnings) = std_ir(&format!(
        "interface Mixin {{ readonly LEVEL: 3; mix(): void; }}
         declare var Mixin: {{ readonly LEVEL: 3; readonly OTHER: 4 }};
         interface C extends Mixin {{}}
         declare var C: {CTOR};
         interface Own extends Mixin {{}}
         declare var Own: {{ prototype: Own; new (): Own; readonly OTHER: 4 }};"
    ));
    assert_lines(
        &text,
        &[
            "namespace Mixin {",
            "  const LEVEL: f64 = 3;",
            "  const OTHER: f64 = 4;",
        ],
    );
    assert_eq!(
        class_of(&text, "C"),
        "class C implements Mixin {
  new() throws;
  get LEVEL(): CLevel;
  mix() throws;
}"
    );
    assert_eq!(
        class_of(&text, "Own"),
        "class Own implements Mixin {
  new() throws;
  static const OTHER: f64 = 4;
  get LEVEL(): OwnLevel;
  mix() throws;
}"
    );
    assert_eq!(warnings, [""; 0]);
}

#[test]
fn a_copy_beside_a_constant_states_its_own_tags_and_the_constant_its_own() {
    let text = ir("/** @tw-feature gl */
         interface Mixin {
           /** @deprecated Use `Context.LEVEL`. */
           readonly LEVEL: 3;
         }
         interface Context extends Mixin {}
         declare var Context: {
           prototype: Context;
           new (): Context;
           /** @tw-feature levels */
           readonly LEVEL: 3;
         };");
    assert_eq!(
        class_of(&text, "Context"),
        "class Context implements Mixin {
  new() throws;
  @feature(\"levels\")
  static const LEVEL: f64 = 3;
  @feature(\"gl\")
  @deprecated(\"Use `Context.LEVEL`.\")
  get LEVEL(): ContextLevel;
}"
    );
}

#[test]
fn a_class_no_export_reaches_has_no_constant_for_its_instances_to_declare() {
    // Its statics have no JS value, and what its instances read is there.
    let text = ir("declare module \"m\" {
           class Hidden { static readonly LEVEL: 3; readonly LEVEL: 3; hide(): void; }
           class Shown extends Hidden { static readonly LEVEL: 3; show(): void; }
           export { Shown };
         }");
    assert_lines(
        &text,
        &[
            "  interface Hidden {",
            "    get LEVEL(): HiddenLevel;",
            "    hide() throws;",
            "  class Shown implements Hidden {",
            "    static const LEVEL: f64 = 3;",
            "    show() throws;",
            "    get LEVEL(): ShownLevel;",
        ],
    );
    assert_no_line(&text, "    static const LEVEL: f64 = 3;\n    hide");
}

#[test]
fn a_copys_own_type_parameter_is_bounded_at_its_interfaces_arguments() {
    let (text, _) = std_ir(
        "interface Mapper<T> {
           pick<U extends T>(u: U): U;
           or<V = T>(v?: V): V;
           then<A = T, B = never>(ok?: (value: T) => A, fail?: (reason: any) => B): Mapper<A | B>;
         }
         interface Item { n: number }
         interface Fixed extends Mapper<Item> {}
         declare var Fixed: { prototype: Fixed; new (): Fixed };
         interface Listed<T> extends Mapper<Array<T>> {}
         declare var Listed: { prototype: Listed<any>; new <T>(): Listed<T> };
         interface Text extends Mapper<string> {}
         declare var Text: { prototype: Text; new (): Text };",
    );
    let fixed = class_of(&text, "Fixed");
    assert!(fixed.contains("pick<U: Item>(u: U): U throws;"), "{text}");
    assert!(fixed.contains("or<V = Item>(v: V): V throws;"), "{text}");
    assert!(fixed.contains("then<A = Item, B = unit>("), "{text}");
    // An array bounds no type parameter, and is a default.
    let listed = class_of(&text, "Listed");
    assert!(listed.contains("pick<U>(u: U): U throws;"), "{text}");
    assert!(listed.contains("or<V = Arr<T>>(v: V): V throws;"), "{text}");
    let text = class_of(&text, "Text");
    assert!(text.contains("pick<U>(u: U): U throws;"), "{text}");
    assert!(text.contains("or<V = Str>(v: V): V throws;"), "{text}");
}

#[test]
fn a_copy_names_a_declaration_past_a_type_parameter_of_its_name() {
    let (text, _) = std_ir(
        "interface Item { n: number }
         interface HasItem { item(): Item; put(i: Item): void; each<U2>(f: (i: Item) => U2): U2 }
         interface Queue<Item> extends HasItem { value: Item }
         declare var Queue: { prototype: Queue<any>; new <Item>(): Queue<Item> };
         interface U2 { u: number }
         interface Renamed<T> { map<U>(f: (value: T) => U): U2 }
         interface Box<U> extends Renamed<U> {}
         declare var Box: { prototype: Box<any>; new <U>(): Box<U> };
         declare namespace shop {
           interface Item { price: number }
           interface Stocked { stock(): Item }
           interface Shelf<Item> extends Stocked { top: Item }
           var Shelf: { prototype: Shelf<any>; new <Item>(): Shelf<Item> };
         }",
    );
    let queue = class_of(&text, "Queue");
    assert!(queue.contains("get value(): Item;"), "{text}");
    assert!(queue.contains("item(): .Item throws;"), "{text}");
    assert!(queue.contains("put(i: .Item) throws;"), "{text}");
    assert!(
        queue.contains("each<U2>(f: fn(.Item) -> U2): U2 throws;"),
        "{text}"
    );
    // The copy's own `U` is `U2`, which the interface `U2` isn't.
    let boxed = class_of(&text, "Box");
    assert!(
        boxed.contains("map<U2>(f: fn(U) -> U2): .U2 throws;"),
        "{text}"
    );
    let shelf = class_of(&text, "Shelf");
    assert!(shelf.contains("stock(): shop.Item throws;"), "{text}");
}

#[test]
fn a_copy_names_a_made_up_class_past_a_type_parameter_of_its_name() {
    let (text, _) = std_ir(
        "interface Inner<T> { inner(f: <U>(x: U, t: T) => U): void }
         interface Box<U, V> extends Inner<V> { u: U }
         declare var Box: { prototype: Box<any, any>; new <U, V>(): Box<U, V> };",
    );
    assert!(
        class_of(&text, "Box").contains("inner(f: fn(.U, V) -> .U) throws;"),
        "{text}"
    );
}

#[test]
fn a_class_implements_a_libs_interface_without_its_optional_members() {
    let (text, warnings) = std_ir(
        "interface Walker extends IterableIterator<string> {
           next(): IteratorResult<string>;
           [Symbol.iterator](): Walker;
         }
         declare var Walker: { prototype: Walker; new (): Walker };
         interface Maybe { must(): void; may?(): void; label?: string }
         interface Bare {}
         interface Has extends Maybe { must(): void }
         declare var Has: { prototype: Has; new (): Has };",
    );
    assert!(
        text.contains("class Walker implements IterableIterator<Str> {"),
        "{text}"
    );
    assert!(
        !warnings.iter().any(|w| w.contains("left out")),
        "{warnings:?}"
    );
    assert!(
        text.contains("interface Maybe {\n  must() throws;\n  @js(optional)\n  may() throws;"),
        "{text}"
    );
    // A copy is as optional as its member.
    assert!(
        class_of(&text, "Has").contains("  @js(optional)\n  may() throws;"),
        "{text}"
    );
}

#[test]
fn a_class_states_the_class_it_extends_once() {
    let (module, gctx) = crate::parse_source(
        "declare class Base {}
         interface Mix { mixed(): void }
         declare class A extends Base {}
         interface A extends Base, Mix {}",
        None,
    )
    .unwrap();
    let lowered = lower(&module, &gctx);
    let text = printed(&lowered);
    assert_eq!(
        class_of(&text, "A"),
        "class A extends Base implements Mix {\n  mixed() throws;\n}"
    );
    assert_eq!(lowered.diagnostics, [""; 0]);
}

/// The declaration of the interface or class `name` in `text`, with its
/// attributes and its `type`.
fn decl_of<'t>(text: &'t str, name: &str) -> &'t str {
    let head = [" ", "<"]
        .iter()
        .find_map(|after| text.find(&format!("interface {name}{after}")))
        .unwrap_or_else(|| panic!("no interface {name} in\n{text}"));
    let start = text[..head].rfind("\n\n").map_or(0, |at| at + 2);
    let end = text[head..].find("\n}").unwrap();
    &text[start..head + end + 2]
}

const EVENTS: &str = "interface Event { readonly type: string; }
     interface CloseEvent extends Event { readonly code: number; }";

#[test]
fn a_map_reached_by_its_keys_alone_is_a_type_interface() {
    let text = ir(&format!(
        "{EVENTS}
         interface SocketEventMap {{ close: CloseEvent; open: Event; }}
         declare class Socket {{
           addEventListener<K extends keyof SocketEventMap>(type: K, listener: (ev: SocketEventMap[K]) => void): void;
         }}"
    ));
    assert_eq!(
        decl_of(&text, "SocketEventMap"),
        "type interface SocketEventMap {\n  get close(): CloseEvent;\n  get open(): Event;\n}"
    );
    // What the index reads is a value, and whole.
    assert!(
        decl_of(&text, "CloseEvent").starts_with("@js(instance = [code])\ninterface CloseEvent"),
        "{text}"
    );
}

#[test]
fn a_map_a_signature_names_too_stays_whole() {
    let text = ir("interface Options { capture?: boolean; once?: boolean; }
         declare class Target {
           set<K extends keyof Options>(key: K, value: Options[K]): void;
           configure(options: Options): void;
         }");
    assert_eq!(
        decl_of(&text, "Options"),
        "interface Options {\n  @js(object)\n  new();\n  get capture(): bool?;\n  set capture(value: bool);\n  get once(): bool?;\n  set once(value: bool);\n}"
    );
}

#[test]
fn a_map_extends_a_map_and_a_value_extends_a_value() {
    let text = ir(&format!(
        "{EVENTS}
         interface AbortMap {{ abort: Event; }}
         interface TaskMap extends AbortMap {{ prioritychange: CloseEvent; }}
         interface BaseBag {{ base?: string; }}
         interface Bag extends BaseBag {{ own?: string; }}
         declare class Signal {{
           on<K extends keyof TaskMap>(type: K, listener: (ev: TaskMap[K]) => void): void;
           has<K extends keyof BaseBag>(key: K): boolean;
           take(bag: Bag): void;
         }}"
    ));
    assert_eq!(
        decl_of(&text, "AbortMap"),
        "type interface AbortMap {\n  get abort(): Event;\n}"
    );
    assert_eq!(
        decl_of(&text, "TaskMap"),
        "type interface TaskMap extends AbortMap {\n  get prioritychange(): CloseEvent;\n}"
    );
    // A parent is a value's: `Bag` is one, so `BaseBag` is.
    assert!(decl_of(&text, "BaseBag").starts_with("interface BaseBag {\n  @js(object)\n  new();"));
}

#[test]
fn a_map_indexed_by_a_result_alone_is_a_type_interface() {
    let text = ir("interface Anchor { href: string; }
         interface TagMap { a: Anchor; }
         declare class Doc {
           createElement<K extends keyof TagMap>(tag: K): TagMap[K];
         }");
    assert_eq!(
        decl_of(&text, "TagMap"),
        "type interface TagMap {\n  get a(): Anchor;\n}"
    );
    assert!(text.contains("createElement<K in keyof TagMap>(tag: K): TagMap[K] = Anchor throws;"));
}

#[test]
fn an_open_map_and_a_generic_map_are_type_interfaces() {
    let text = ir(&format!(
        "{EVENTS}
         interface Item {{ id: number; }}
         interface OpenMap {{ [name: string]: Event; }}
         interface GenericMap<T> {{ item: T; }}
         declare class Bus {{
           open<K extends keyof OpenMap>(type: K): void;
           generic<K extends keyof GenericMap<Item>>(type: K, value: GenericMap<Item>[K]): void;
         }}"
    ));
    assert_eq!(
        decl_of(&text, "OpenMap"),
        "type interface OpenMap {\n  @js(index)\n  at(key: str): Event?;\n}"
    );
    assert_eq!(
        decl_of(&text, "GenericMap"),
        "type interface GenericMap<T> {\n  get item(): T;\n}"
    );
    // The index reads `T`, so the argument is a value.
    assert!(decl_of(&text, "Item").contains("new(id: f64);"), "{text}");
}

#[test]
fn a_map_with_a_js_value_stays_whole() {
    let text = ir(&format!(
        "{EVENTS}
         declare class ClassMap {{ open: Event; }}
         interface VarMap {{ open: Event; }}
         declare var VarMap: {{ prototype: VarMap; new(): VarMap; }};
         declare class Bus {{
           a<K extends keyof ClassMap>(type: K): void;
           b<K extends keyof VarMap>(type: K): void;
         }}"
    ));
    assert!(
        text.contains("class ClassMap {\n  get open(): Event;\n  set open"),
        "{text}"
    );
    assert!(text.contains("class VarMap {\n  new() throws;"), "{text}");
    assert!(!text.contains("type interface"), "{text}");
}

#[test]
fn a_typeof_query_names_a_value_and_reaches_no_type() {
    // The variable is real, and what it is typed is a value: a map a
    // `typeof` query keys is so one too.
    let text = ir("interface Table { depth: number; }
         declare const table: Table;
         declare function at<K extends keyof typeof table>(key: K): void;");
    assert!(text.contains("\ninterface Table {\n  @js(object"), "{text}");
    // The query itself reads as `Any`, which names nothing.
    let text = ir("interface Settings { depth: number; }
         declare function get<K extends keyof Settings>(key: K): Settings[K];
         declare function all(): typeof get;");
    assert!(
        text.contains("type interface Settings {\n  get depth(): f64;\n}"),
        "{text}"
    );
    assert!(text.contains("all(): Any throws;"), "{text}");
}

const EMPTIES: &str = "declare class A {}
declare class B {}
declare class Base {}
declare class Left extends Base {}
declare class Right extends Base {}";

/// A `null` of one property and an `undefined` of another are both on
/// what a lookup states: each is a property's absence, and neither is
/// the other's.
#[test]
fn a_lookup_states_the_empties_of_every_property_it_reads() {
    let text = ir(&format!(
        "{EMPTIES}
interface Two {{ a: A | null; b?: A }}
interface Three {{ a: A | null; b?: A; c: B }}
interface Apart {{ a: A | null; b?: B }}
interface Family {{ a: Left | null; b?: Right }}
interface Scalars {{ n: number | null; s?: string }}
interface Under {{ a: A; b: A | null; c: A | undefined }}
declare function two<K extends keyof Two>(key: K): Two[K];
declare function three<K extends keyof Three>(key: K): Three[K];
declare function apart<K extends keyof Apart>(key: K): Apart[K];
declare function family<K extends keyof Family>(key: K): Family[K];
declare function scalars<K extends keyof Scalars>(key: K): Scalars[K];
declare function under<K extends keyof Under>(key: K): Under[K];"
    ));
    assert_lines(
        &text,
        &[
            // One type.
            "two<K in keyof Two>(key: K): Two[K] = A?! throws;",
            "under<K in keyof Under>(key: K): Under[K] = A?! throws;",
            // The enum of them, which has no empty as an arm.
            "three<K in keyof Three>(key: K): Three[K] = ThreeKind?! throws;",
            "apart<K in keyof Apart>(key: K): Apart[K] = ApartKind?! throws;",
            "scalars<K in keyof Scalars>(key: K): Scalars[K] = ScalarsKind?! throws;",
            // The class they extend.
            "family<K in keyof Family>(key: K): Family[K] = Base?! throws;",
        ],
    );
    assert_eq!(enum_arms(&text, "ThreeKind"), ["A(A);", "B(B);"]);
    assert_eq!(enum_arms(&text, "ApartKind"), ["A(A);", "B(B);"]);
    assert_eq!(enum_arms(&text, "ScalarsKind"), ["F64(f64);", "Str(str);"]);
}

/// Properties that share one empty state that one alone, and those with
/// none state none.
#[test]
fn a_lookup_states_the_one_empty_its_properties_share() {
    let text = ir(&format!(
        "{EMPTIES}
interface Nulls {{ a: A | null; b: A | null }}
interface NullKinds {{ a: A | null; b: B | null }}
interface NullFamily {{ a: Left | null; b: Right | null }}
interface OneNull {{ a: A; b: A | null }}
interface Options {{ a?: A; b?: A }}
interface OptionKinds {{ a?: A; b?: B }}
interface OptionFamily {{ a?: Left; b?: Right }}
interface OneOption {{ a: A; b?: B }}
interface Folded {{ a?: A | null; b: A }}
interface Full {{ a: A; b: B }}
declare function nulls<K extends keyof Nulls>(key: K): Nulls[K];
declare function nullKinds<K extends keyof NullKinds>(key: K): NullKinds[K];
declare function nullFamily<K extends keyof NullFamily>(key: K): NullFamily[K];
declare function oneNull<K extends keyof OneNull>(key: K): OneNull[K];
declare function options<K extends keyof Options>(key: K): Options[K];
declare function optionKinds<K extends keyof OptionKinds>(key: K): OptionKinds[K];
declare function optionFamily<K extends keyof OptionFamily>(key: K): OptionFamily[K];
declare function oneOption<K extends keyof OneOption>(key: K): OneOption[K];
declare function folded<K extends keyof Folded>(key: K): Folded[K];
declare function full<K extends keyof Full>(key: K): Full[K];"
    ));
    assert_lines(
        &text,
        &[
            "nulls<K in keyof Nulls>(key: K): Nulls[K] = A! throws;",
            "nullKinds<K in keyof NullKinds>(key: K): NullKinds[K] = NullKindsKind! throws;",
            "nullFamily<K in keyof NullFamily>(key: K): NullFamily[K] = Base! throws;",
            "oneNull<K in keyof OneNull>(key: K): OneNull[K] = A! throws;",
            "options<K in keyof Options>(key: K): Options[K] = A? throws;",
            "optionKinds<K in keyof OptionKinds>(key: K): OptionKinds[K] = OptionKindsKind? throws;",
            "optionFamily<K in keyof OptionFamily>(key: K): OptionFamily[K] = Base? throws;",
            "oneOption<K in keyof OneOption>(key: K): OneOption[K] = OneOptionKind? throws;",
            // One property's `null` and `undefined` are one absence
            // unless `--strict-nullable` keeps them apart.
            "folded<K in keyof Folded>(key: K): Folded[K] = A? throws;",
            "full<K in keyof Full>(key: K): Full[K] = FullKind throws;",
        ],
    );
    let strict = strict_ir(&format!(
        "{EMPTIES}
interface Folded {{ a?: A | null; b: A }}
interface Mixed {{ a?: A | null; b: B | null; c?: B }}
declare function folded<K extends keyof Folded>(key: K): Folded[K];
declare function mixed<K extends keyof Mixed>(key: K): Mixed[K];"
    ));
    assert_lines(
        &strict,
        &[
            "folded<K in keyof Folded>(key: K): Folded[K] = A?! throws;",
            "mixed<K in keyof Mixed>(key: K): Mixed[K] = MixedKind?! throws;",
        ],
    );
}

/// What a lookup states is the same wherever it is written: a result, a
/// parameter, a callback's parameter and its result, and a member's as a
/// function's.
#[test]
fn a_lookup_states_every_empty_in_each_position() {
    let text = ir(&format!(
        "{EMPTIES}
interface Two {{ a: A | null; b?: A }}
interface Three {{ a: A | null; b?: A; c: B }}
declare function on<K extends keyof Two>(key: K, handler: (v: Two[K]) => void): Two[K];
declare function put<K extends keyof Three>(key: K, value: Three[K]): void;
declare function make<K extends keyof Three>(key: K, make: () => Three[K]): void;
declare class Store {{
  get<K extends keyof Two>(key: K): Promise<Two[K]>;
  each<K extends keyof Three>(key: K, handler: (v: Three[K]) => void): Three[K][];
}}"
    ));
    assert_lines(
        &text,
        &[
            "on<K in keyof Two>(key: K, handler: fn(Two[K] = A?!)): Two[K] = A?! throws;",
            "put<K in keyof Three>(key: K, value: Three[K] = ThreeKind?!) throws;",
            "make<K in keyof Three>(key: K, make: fn() -> Three[K] = ThreeKind?!) throws;",
            "  get<K in keyof Two>(key: K): future<Two[K] = A?!>;",
            "  each<K in keyof Three>(key: K, handler: fn(Three[K] = ThreeKind?!)): arr<Three[K] = ThreeKind?!> throws;",
        ],
    );
    assert_eq!(enums(&text), ["ThreeKind"], "{text}");
}

#[test]
fn a_map_in_a_namespace_or_a_module_is_a_type_interface() {
    let text = ir(&format!(
        "{EVENTS}
         declare namespace NS {{
           interface Map {{ open: Event; }}
           function on<K extends keyof Map>(type: K): void;
         }}
         declare module \"pkg\" {{
           interface Map {{ open: Event; }}
           export function on<K extends keyof Map>(type: K): void;
         }}"
    ));
    let (ns, module) = text.split_once("module \"pkg\"").unwrap();
    assert!(
        ns.contains("  type interface Map {\n    get open(): Event;\n  }"),
        "{text}"
    );
    assert!(
        module.contains("  type interface Map {\n    get open(): Event;\n  }"),
        "{text}"
    );
}

#[test]
fn a_dictionary_only_a_maps_property_names_is_whole_either_way() {
    let text = ir("interface Read { depth: number; }
         interface Unread { depth: number; }
         interface Indexed { detail: Read; }
         interface Keyed { detail: Unread; }
         declare class Bus {
           indexed<K extends keyof Indexed>(type: K, value: Indexed[K]): void;
           keyed<K extends keyof Keyed>(type: K): void;
         }");
    assert_eq!(
        decl_of(&text, "Indexed"),
        "type interface Indexed {\n  get detail(): Read;\n}"
    );
    assert_eq!(
        decl_of(&text, "Keyed"),
        "type interface Keyed {\n  get detail(): Unread;\n}"
    );
    // The index reads `Read` as a value. Nothing reaches `Unread`, which
    // is kept as what nothing reaches is.
    for name in ["Read", "Unread"] {
        assert_eq!(
            decl_of(&text, name),
            format!("interface {name} {{\n  @js(object = {{ depth = depth }})\n  new(depth: f64);\n  get depth(): f64;\n  set depth(value: f64);\n}}")
        );
    }
}

#[test]
fn what_nothing_reaches_is_kept_whole_with_what_it_names() {
    let text = ir(&format!(
        "{EVENTS}
         interface Alone {{ a: string; }}
         interface Held {{ open: Event; }}
         interface Holder {{ held: Held; }}
         declare function on<K extends keyof Held>(type: K): void;"
    ));
    assert_eq!(
        decl_of(&text, "Alone"),
        "interface Alone {\n  @js(object = { a = a })\n  new(a: str);\n  get a(): str;\n  set a(value: str);\n}"
    );
    // `Holder` is kept whole, and its property is a value of `Held`.
    assert!(
        decl_of(&text, "Held").starts_with("interface Held {\n  @js(object"),
        "{text}"
    );
}

#[test]
fn a_map_named_a_root_stays_whole() {
    let src = format!(
        "{EVENTS}
         interface SocketEventMap {{ open: Event; }}
         declare function on<K extends keyof SocketEventMap>(type: K): void;"
    );
    let opts = Options {
        roots: vec!["SocketEventMap".into()],
        ..Default::default()
    };
    assert!(ir(&src).contains("type interface SocketEventMap {"));
    let text = ir_with(&src, &opts);
    assert!(
        decl_of(&text, "SocketEventMap").starts_with("interface SocketEventMap {\n  @js(object"),
        "{text}"
    );
}

/// `--no-type-interfaces` is `--root` for every interface of the input.
#[test]
fn with_no_type_interfaces_the_input_states_none() {
    let src = format!(
        "{EVENTS}
         interface SocketEventMap {{ open: Event; }}
         interface Further extends SocketEventMap {{ close: CloseEvent; }}
         declare function on<K extends keyof Further>(type: K): void;"
    );
    let stated = ir(&src);
    assert!(
        stated.contains("type interface SocketEventMap {"),
        "{stated}"
    );
    assert!(
        stated.contains("type interface Further extends"),
        "{stated}"
    );
    let none = Options {
        type_interfaces: false,
        ..Default::default()
    };
    let text = ir_with(&src, &none);
    assert!(!text.contains("type interface"), "{text}");
    assert!(
        decl_of(&text, "SocketEventMap").starts_with("interface SocketEventMap {\n  @js(object"),
        "{text}"
    );
    let rooted = Options {
        roots: vec!["SocketEventMap".into(), "Further".into()],
        ..Default::default()
    };
    assert_eq!(text, ir_with(&src, &rooted));
}

/// A lib's `type interface` is the lib's to state, whatever the input
/// states of its own: it stays one, so an interface of the input that
/// extends it is no value's either.
#[test]
fn a_libs_type_interface_stays_with_no_type_interfaces() {
    let lib = "ir 1;\nlib maps;\n\ninterface Event {\n  get type(): str;\n}\n\ntype interface LibMap {\n  get open(): Event;\n}\n";
    let lib = ts_gen_abi::text::parse(lib).unwrap();
    let lower = |src: &str| {
        let (module, gctx) = crate::parse_source(src, None).unwrap();
        let opts = Options {
            with: vec![lib.clone()],
            type_interfaces: false,
            ..Options::default()
        };
        let lowered = lower_with(&module, &gctx, &opts);
        let checks = ts_gen_abi::validate::Options {
            libs: &opts.with,
            ..Default::default()
        };
        let errors = ts_gen_abi::validate::validate_with(&lowered.ir, checks).err();
        let errors: Vec<String> = errors.iter().flatten().map(|e| e.message.clone()).collect();
        (ts_gen_abi::text::print(&lowered.ir), errors)
    };
    let (text, errors) = lower(
        "interface Own { close: Event; }
         declare function on<K extends keyof LibMap>(type: K): void;
         declare function own<K extends keyof Own>(type: K): void;",
    );
    assert_eq!(errors, [""; 0], "{text}");
    assert!(text.contains("\ninterface Own {\n  @js(object"), "{text}");
    // An heir of the lib's map is one by the lib's statement, not the
    // input's read.
    let (text, errors) = lower("interface OwnMap extends LibMap { close: Event; }");
    assert_eq!(errors, [""; 0], "{text}");
    assert!(
        text.contains("\ntype interface OwnMap extends LibMap {\n  get close(): Event;\n}"),
        "{text}"
    );
    // One the input keys too is no less an heir.
    let (text, errors) = lower(
        "interface OwnMap extends LibMap { close: Event; }
         interface More extends OwnMap { error: Event; }
         declare class Sock { on<K extends keyof OwnMap>(k: K): OwnMap[K]; more(k: keyof More): void; }",
    );
    assert_eq!(errors, [""; 0], "{text}");
    assert!(
        text.contains("\ntype interface OwnMap extends LibMap {")
            && text.contains("\ntype interface More extends OwnMap {"),
        "{text}"
    );
    let (text, errors) = lower(
        "interface OwnMap extends LibMap { close: Event; }
         declare function all(): OwnMap;",
    );
    assert!(
        matches!(&errors[..], [e, ..] if e.starts_with("the lib `maps` declares `LibMap` a `type interface`")),
        "{errors:?}\n{text}"
    );
}

#[test]
fn a_declaration_the_lib_has_too_reads_no_parameter_as_a_map() {
    let map = "interface M { a: string; b: number }
         declare function key<K extends keyof M>(k: K): M[K];";
    let own = "interface Own<T> { extra(): void }\ndeclare function all(): Own<M>;";
    let (text, _) = std_ir(&format!("{map}\n{own}"));
    assert!(text.contains("\ntype interface M {"), "{text}");
    for reopened in [
        "interface Promise<T> { cancel(): void }\ndeclare function all(): Promise<M>;",
        "interface PromiseLike<T> { cancel(): void }\ndeclare function all(): PromiseLike<M>;",
        "interface Set<T> { shuffle(): void }\ndeclare function all(): Set<M>;",
        "interface Map<K, V> { shuffle(): void }\ndeclare function all(): Map<string, M>;",
        "interface WeakMap<K, V> { extra(): void }\ndeclare function all(): WeakMap<object, M>;",
        "interface Iterable<T> { extra(): void }\ndeclare function all(): Iterable<M>;",
        "interface ArrayLike<T> { extra(): void }\ndeclare function all(): ArrayLike<M>;",
        "interface ReadableStream<R> { extra(): void }\ndeclare function all(): ReadableStream<M>;",
        "interface Record<K, V> { extra(): void }\ndeclare function all(): Record<string, M>;",
    ] {
        let (text, _) = std_ir(&format!("{map}\n{reopened}"));
        assert!(text.contains("\ninterface M {"), "{reopened}\n{text}");
    }
    // One the input gives a JS value of its own is all there is of it.
    let whole = "interface ReadableStream<R> { at<K extends keyof R>(k: K): R[K] }
         declare var ReadableStream: { new <R>(): ReadableStream<R> };
         declare function all(): ReadableStream<M>;";
    let (text, _) = std_ir(&format!("{map}\n{whole}"));
    assert!(text.contains("\ntype interface M {"), "{text}");
}

#[test]
fn a_lookup_whose_key_is_left_open_states_no_index() {
    let map = "interface E { type: string }
         interface M { a: E; b: E }";
    let (text, _) = std_ir(&format!(
        "{map}
         type Listener<K extends keyof M> = (e: M[K]) => void;
         declare class S {{ on<K extends keyof M>(k: K, l: Listener<K>): void; }}"
    ));
    assert!(
        text.contains("on<K in keyof M>(k: K, l: fn(Any)) throws;"),
        "{text}"
    );
    let (text, _) = std_ir(&format!(
        "{map}
         declare class S {{ get<K extends keyof M>(k: K): M[K] | string; }}"
    ));
    assert!(
        text.contains("enum SGetResult {\n  Str(str);\n  Any(Any);\n}"),
        "{text}"
    );
}

#[test]
fn an_interface_a_class_implements_is_a_values() {
    let text = ir(&format!(
        "{EVENTS}
         interface Handlers {{ onopen: Event; }}
         interface C extends Handlers {{}}
         declare var C: {CTOR};
         declare function on<K extends keyof Handlers>(type: K): void;"
    ));
    assert!(
        class_of(&text, "C").starts_with("class C implements Handlers {"),
        "{text}"
    );
    assert!(
        decl_of(&text, "Handlers").starts_with("interface Handlers {\n  @js(object"),
        "{text}"
    );
}

#[test]
fn a_type_interface_keeps_its_features_and_deprecation() {
    let text = ir(&format!(
        "{EVENTS}
         /**
          * @tw-feature sockets
          * @deprecated Use `on`.
          */
         interface SocketEventMap {{
           /** @tw-feature extra */
           open: Event;
         }}
         declare function on<K extends keyof SocketEventMap>(type: K): void;"
    ));
    assert_eq!(
        decl_of(&text, "SocketEventMap"),
        "@feature(\"sockets\")\n@deprecated(\"Use `on`.\")\ntype interface SocketEventMap {\n  @feature(\"extra\")\n  get open(): Event;\n}"
    );
}

#[test]
fn a_libs_type_interface_is_a_map_to_the_ir_that_names_it() {
    let lib = "ir 1;\nlib maps;\n\ninterface Event {\n  get type(): str;\n}\n\ntype interface LibMap {\n  get open(): Event;\n}\n\non<K in keyof LibMap>(type: K);\n";
    let lib = ts_gen_abi::text::parse(lib).unwrap();
    let lower = |src: &str| {
        let (module, gctx) = crate::parse_source(src, None).unwrap();
        let opts = Options {
            with: vec![lib.clone()],
            ..Options::default()
        };
        let lowered = lower_with(&module, &gctx, &opts);
        let checks = ts_gen_abi::validate::Options {
            libs: &opts.with,
            ..Default::default()
        };
        let errors = ts_gen_abi::validate::validate_with(&lowered.ir, checks).err();
        let errors = errors.unwrap_or_default();
        let errors: Vec<String> = errors.iter().map(|e| e.message.clone()).collect();
        (ts_gen_abi::text::print(&lowered.ir), errors)
    };
    // A map of the IR that extends the lib's is one too.
    let (text, errors) = lower(
        "interface OwnMap extends LibMap { close: Event; }
         declare function own<K extends keyof OwnMap>(type: K, listener: (ev: OwnMap[K]) => void): void;",
    );
    assert_eq!(errors, [""; 0], "{text}");
    assert!(
        text.contains("type interface OwnMap extends LibMap {\n  get close(): Event;\n}"),
        "{text}"
    );
    // So is one nothing names, and what extends it in turn: a value of
    // either would be one of the lib's map.
    let (text, errors) = lower(
        "interface OwnMap extends LibMap { close: Event; }
         interface Further extends OwnMap { error: Event; }",
    );
    assert_eq!(errors, [""; 0], "{text}");
    assert!(
        text.contains("type interface OwnMap extends LibMap {\n  get close(): Event;\n}"),
        "{text}"
    );
    assert!(
        text.contains("type interface Further extends OwnMap {\n  get error(): Event;\n}"),
        "{text}"
    );
    // The lib binds nothing of its map, so no value of it crosses here.
    let (text, errors) = lower("declare function take(map: LibMap): void;");
    assert_eq!(
        errors,
        ["the lib `maps` declares `LibMap` a `type interface`, which no value is, and `take` names it where a value crosses: the lib keeps it whole as one of its roots (`ts-gen --root LibMap`)"],
        "{text}"
    );
    let (text, errors) = lower(
        "interface OwnMap extends LibMap { close: Event; }
         declare function take(map: OwnMap): void;",
    );
    assert_eq!(
        errors,
        ["the lib `maps` declares `LibMap` a `type interface`, which no value is, and `OwnMap` names it where a value crosses: the lib keeps it whole as one of its roots (`ts-gen --root LibMap`)"],
        "{text}"
    );
}

#[test]
fn a_cycle_of_generics_is_walked_the_same_in_every_order() {
    let head = "interface Ev { type: string; }
         interface M { open: Ev; }";
    let x = "interface X<T extends Record<string, Ev>> { p: Y<T>; }";
    let y = "interface Y<T extends Record<string, Ev>> { q: Z<T>; }";
    let z = "interface Z<T extends Record<string, Ev>> {
           f<K extends keyof T>(k: K): void;
           g<K extends keyof X<T>>(k: K, v: X<T>[K]): void;
         }";
    for order in [
        [x, y, z],
        [x, z, y],
        [y, x, z],
        [y, z, x],
        [z, x, y],
        [z, y, x],
    ] {
        for root in ["X", "Y", "Z"] {
            let src = format!(
                "{head}\n{}\ndeclare const root: {root}<M>;",
                order.join("\n")
            );
            let text = ir(&src);
            assert_eq!(
                decl_of(&text, "M"),
                "type interface M {\n  get open(): Ev;\n}",
                "{src}"
            );
        }
    }
}

#[test]
fn a_lookups_erased_type_is_walked_with_what_states_it() {
    // `Children<M>[K] = TreeNode<M>` is stated once the unions are named:
    // the walk is over the IR that has it.
    let text = ir("interface Ev { type: string; }
         interface MyEvents { open: Ev; close: Ev; }
         interface TreeNode<M extends Record<string, Ev>> {
           on<K extends keyof M>(type: K, cb: (e: M[K]) => void): void;
           child<K extends keyof Children<M>>(side: K): Children<M>[K];
         }
         interface Children<M extends Record<string, Ev>> { left: TreeNode<M>; right: TreeNode<M>; }
         declare const root: TreeNode<MyEvents>;");
    assert!(
        text.contains(
            "child<K in keyof Children<M>>(side: K): Children<M>[K] = TreeNode<M> throws;"
        ),
        "{text}"
    );
    assert!(text.contains("type interface MyEvents {"), "{text}");
}

/// `M` with a `keyof` of it, and `rest`: whether `M` is left the
/// dictionary it is declared.
#[track_caller]
fn whole_beside(rest: &str) -> bool {
    let text = ir(&format!(
        "interface E {{ type: string; }}
         interface M {{ a: E; b: E; }}
         declare function k<K extends keyof M>(k: K): void;
         {rest}"
    ));
    let whole = text.contains("\ninterface M {\n  @js(object");
    assert!(whole || text.contains("\ntype interface M {"), "{text}");
    whole
}

#[test]
fn what_a_type_read_as_no_type_of_its_own_names_is_a_value() {
    // Each is read as less than it is written, and what is left names no
    // `M`: the source still does.
    for erased in [
        "declare function g(): M extends object ? M : never;",
        "declare function g(x: unknown): x is M;",
        "declare function g(x: unknown): asserts x is M;",
        "declare function g(this: M, x: string): void;",
        "declare function g(cb: (this: M) => void): void;",
        "declare function g(x: new () => M): void;",
        "declare function g(x: Iterator<string, M>): void;",
        "declare function g<T>(x: T & M): void;",
        "declare class C implements M { a: E; b: E; }",
        "interface Box<T> { v: T; } declare function g(x: Box<M> extends object ? string : number): void;",
    ] {
        assert!(whole_beside(erased), "{erased}");
    }
    // An object of a map's keys is read as the map where the producer
    // evaluates it, so the `keyof` of a mapped type's keys is a value's.
    for mapped in [
        "declare function g(x: { [P in keyof M as `get${P}`]: M[P] }): void;",
        "declare function g(x: { [P in keyof M]: M[P] }): void;",
        "type Handlers = { [K in keyof M]?: (e: M[K]) => void };
         declare function listen(h: Handlers): void;",
    ] {
        assert!(whole_beside(mapped), "{mapped}");
    }
    // A `keyof`, an index's object and a parameter's constraint type no
    // value of it, and neither does an interface that extends it.
    for map in [
        "declare function g(k: keyof M): void;",
        "declare function g(v: M[\"a\"]): void;",
        "declare function g<K extends keyof M>(v: M[K]): void;",
        "interface Sub extends M { c: E; } declare function h<K extends keyof Sub>(k: K): void;",
    ] {
        assert!(!whole_beside(map), "{map}");
    }
}

#[test]
fn a_type_parameter_a_type_read_as_no_type_names_is_a_value() {
    let store = |member: &str| {
        let text = ir(&format!(
            "interface E {{ type: string; }}
             interface M {{ a: E; b: E; }}
             declare class Store<T extends Record<string, any>> {{
               get<K extends keyof T>(k: K): T[K];
               {member}
             }}
             declare const s: Store<M>;"
        ));
        let whole = text.contains("\ninterface M {\n  @js(object");
        assert!(whole || text.contains("\ntype interface M {"), "{text}");
        whole
    };
    assert!(!store(""));
    for erased in [
        "all(): { [P in keyof T]: T[P] };",
        "all(): T extends object ? T : never;",
        "all(): T & { extra: string };",
        "is(x: unknown): x is T;",
        "each(cb: (this: T) => void): void;",
    ] {
        assert!(store(erased), "{erased}");
    }
    // A signature's own parameter of that name is no parameter of the class.
    assert!(!store("map<T>(x: T extends object ? T : never): void;"));
}

/// [`whole_beside`], against the std lib.
#[track_caller]
fn whole_beside_std(rest: &str) -> bool {
    let opts = Options {
        with: vec![ts_gen_abi::text::parse(crate::STD_IR).unwrap()],
        ..Options::default()
    };
    let src = format!(
        "interface E {{ type: string; }}
         interface M {{ a: E; b: E; }}
         declare function k<K extends keyof M>(k: K): void;
         {rest}"
    );
    let (module, gctx) = crate::parse_source(&src, None).unwrap();
    let text = ts_gen_abi::text::print(&lower_with(&module, &gctx, &opts).ir);
    let whole = text.contains("\ninterface M {\n  @js(object");
    assert!(whole || text.contains("\ntype interface M {"), "{text}");
    whole
}

#[test]
fn a_bound_and_a_default_the_ir_drops_name_values() {
    for erased in [
        "declare function v<T extends M[]>(xs: T): void;",
        "declare function v<T extends M | undefined>(x: T): T;",
        "interface Other { x: number; } declare function v<T extends M | Other>(x: T): T;",
        "interface Other { x: number; } declare function v<T extends M & Other>(x: T): T;",
        "declare function v<T extends () => M>(make: T): void;",
        "declare function v<T extends Promise<M>>(p: T): T;",
        "declare function v<T extends Record<string, M>>(p: T): T;",
        "declare function v<T extends [M, string]>(x: T): void;",
        "declare function v<T extends { m: M }>(x: T): void;",
        "declare function v<T extends new () => M>(ctor: T): void;",
        "declare function v<T extends (this: M) => void>(x: T): void;",
        "declare function v<T extends (M extends object ? M : never)>(x: T): void;",
        "type Unwrap<T> = T extends Promise<infer U> ? U : T;
         declare function v<T extends Unwrap<M>>(x: T): void;",
        "type Mutable<T> = { -readonly [K in keyof T]: T[K] };
         declare function v<T extends Mutable<M>>(x: T): void;",
        "interface I { v<T extends M[]>(x: T): void; } declare const i: I;",
        "declare class C<T extends M[]> { all(): T; } declare const c: C<M[]>;",
        "declare class C<T = M[]> { all(): T; } declare const c: C;",
        "declare class C<T = M extends object ? M : never> { get(): T; } declare const c: C;",
        "type F<T = M> = () => T; declare const f: F;",
    ] {
        assert!(whole_beside_std(erased), "{erased}");
    }
}

#[test]
fn the_object_of_a_lookup_read_as_less_is_a_value() {
    for erased in [
        "declare function v(): Array<M>[number];",
        "declare function v(x: M[][number]): void;",
        "declare function v(): ReadonlyArray<M>[number];",
        "declare function v(): [M, string][0];",
        "declare function v(x: Parameters<(m: M) => void>[0]): void;",
        "interface Holder<T> { held: T; }
         declare function v(): Holder<Holder<M>>[\"held\"][\"held\"];",
        "interface Holder<T> { held: T; } declare class Box<T> { readonly held: T; }
         declare function v(): (Holder<M> | Box<M>)[\"held\"];",
        "declare function v(): Record<string, M>[string];",
        "declare const v: Promise<M>[\"then\"];",
        "declare function v(): { a: M }[\"a\"];",
    ] {
        assert!(whole_beside_std(erased), "{erased}");
    }
    // The map of a lookup the lowering evaluates is a map.
    assert!(!whole_beside_std("declare function v(): M[\"a\"];"));
}

#[test]
fn an_argument_of_a_type_the_ir_takes_none_of_is_a_value() {
    for erased in [
        "type Unwrap<T> = T extends Promise<infer U> ? U : T; declare function v(): Unwrap<M>;",
        "type Mutable<T> = { -readonly [K in keyof T]: T[K] }; declare function v(): Mutable<M>;",
        "declare function v(x: Iterator<string, M>): void;",
        "declare function v(): InstanceType<new () => M>;",
        "declare function make<T>(): T; declare const v: typeof make<M>;",
        "declare function v(): typeof import(\"./x\").make<M>;",
        "declare function v(): import(\"./x\").Box<M>;",
        "type Id<T> = T; declare function v(this: Id<M>): void;",
        "interface F { new (): M; } declare const f: F;",
        "declare const sym: unique symbol; declare class C { [sym]: M; }",
        "declare function v(x: string): void; declare function v(this: M, x: number): void;",
        "declare class C { check(): asserts this is M; }",
    ] {
        assert!(whole_beside_std(erased), "{erased}");
    }
}

#[test]
fn a_parent_the_ir_drops_is_a_value_of_its_heir() {
    for erased in [
        "interface L extends Array<M> { extra: string; } declare function v(): L;",
        "declare class L extends Array<M> { }",
        "declare class C implements M { a: E; b: E; }",
    ] {
        assert!(whole_beside_std(erased), "{erased}");
    }
}

#[test]
fn a_parent_a_pass_over_the_ir_leaves_out_is_a_value_of_its_heir() {
    let (module, gctx) = crate::parse_source(
        "interface Mixin<T> { mix(): T; }
         declare class Base { base(): void; }",
        None,
    )
    .unwrap();
    let opts = Options {
        lib: Some(LibOptions {
            name: "l".to_string(),
            roots: ["Mixin", "Base"].map(String::from).to_vec(),
        }),
        ..Options::default()
    };
    let lib = lower_with(&module, &gctx, &opts);
    let src = "interface E { type: string; }
         interface M { a: E; b: E; }
         declare function k<K extends keyof M>(k: K): void;
         interface C extends Mixin<M>, Base {}
         declare var C: { new(): C; prototype: C; };";
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let opts = Options {
        with: vec![lib.ir],
        ..Options::default()
    };
    let lowered = lower_with(&module, &gctx, &opts);
    let text = ts_gen_abi::text::print(&lowered.ir);
    assert_eq!(
        lowered.diagnostics,
        ["`C` implements `Mixin` and has no `mix`, which the input gives it no declaration of, so `Mixin` is left out"]
    );
    assert!(text.contains("\ninterface M {\n  @js(object"), "{text}");
}

#[test]
fn an_erased_type_names_what_its_scope_resolves() {
    // Through an alias and a namespace, as a type the IR states is.
    for named in [
        "type N = M; declare function v(this: N): void;",
        "declare namespace NS { type N = M; } declare function v(this: NS.N): void;",
        "declare namespace NS { function v(this: M): void; }",
    ] {
        assert!(whole_beside(named), "{named}");
    }
    // A namesake a namespace declares is no `M` of the root, and neither
    // is a type parameter.
    for other in [
        "declare namespace Other { interface M { x: number } function take(this: M): void; }",
        "declare class Box<M> { m(this: M): void; }",
        "declare function w<M>(this: M): void;",
    ] {
        assert!(!whole_beside(other), "{other}");
    }
    // The lib's `Iterator` drops an argument, whatever a namespace
    // declares by its name.
    assert!(whole_beside_std(
        "declare function v(x: Iterator<string, M>): void;
         declare namespace Util { interface Iterator { n: number } }"
    ));
}

#[test]
fn an_argument_of_a_utility_type_is_a_value() {
    // The producer makes an interface of `M`'s members, and the source
    // names `M` where it does: a value's, as at any generic of a lib.
    for copied in [
        "declare function v<T extends Partial<M>>(x: T): T;",
        "interface L extends Partial<M> { extra: string; } declare function v(): L;",
        "declare function v(): Pick<M, \"a\">;",
    ] {
        assert!(whole_beside(copied), "{copied}");
    }
    // An index inside a conditional type is an index.
    assert!(!whole_beside(
        "declare class Emitter {
           emit<K extends keyof M>(k: K, ...args: M[K] extends undefined ? [] : [M[K]]): void;
         }"
    ));
}

#[test]
fn what_an_unreached_declaration_erases_roots_nothing() {
    // Nothing that exists at runtime reaches these, so each is kept as it
    // is declared: a type one of them erases makes none of them real.
    for src in [
        "interface HTMLElement { id: string; ownerDocument: Document }
         interface HTMLElementTagNameMap { a: HTMLElement; div: HTMLElement }
         interface Document {
           createElement<K extends keyof HTMLElementTagNameMap>(tagName: K): HTMLElementTagNameMap[K];
         }",
        "interface Ev { type: string }
         interface Opts { a: Ev; b?: Ev }
         interface Api { get<K extends keyof Opts>(k: K): void; self(): Api }",
        "interface Ev { type: string }
         interface Opts { a: Ev; b?: Ev }
         interface Api { get<K extends keyof Opts>(k: K): void; is(x: unknown): x is Api }",
    ] {
        let text = ir(src);
        assert!(!text.contains("type interface"), "{text}");
    }
    // Reached, what it erases is a value where it is.
    let text = ir("interface Ev { type: string }
         interface M { a: Ev }
         interface Api { get<K extends keyof M>(k: K): void; is(x: unknown): x is M }
         declare const api: Api;");
    assert!(!text.contains("type interface"), "{text}");
}

#[test]
fn a_map_that_loses_what_binds_is_warned_of() {
    let lower = |src: &str| {
        let (module, gctx) = crate::parse_source(src, None).unwrap();
        let lowered = lower(&module, &gctx);
        (text(&lowered), lowered.diagnostics)
    };
    let (text, warnings) = lower(
        "interface Api { fetch(url: string): void; close(): void; name: string; }
         declare function call<K extends keyof Api>(method: K): void;",
    );
    let map = "type interface Api {\n  get name(): str;\n}";
    assert!(text.contains(map), "{text}");
    assert_eq!(
        warnings,
        ["`Api`: nothing but a `keyof` or an index names it, so it is a `type interface` without its `fetch` and `close`; `--root Api` keeps it whole"]
    );
    // A dictionary's constructor and setters build and write a value, and
    // a map has none.
    let (text, warnings) = lower(
        "interface Settings { depth: number; }
         declare function get<K extends keyof Settings>(key: K): Settings[K];",
    );
    assert!(text.contains("type interface Settings {"), "{text}");
    assert_eq!(warnings, [""; 0]);
}

#[test]
fn a_map_warns_of_nothing_it_no_longer_states() {
    let head = "interface Ev { type: string; }
         interface Other { x: number; }";
    let map = "interface M { b: Ev | Other; }";
    let lower = |src: &str, with: &[ts_gen_abi::ir::Ir]| {
        let (module, gctx) = crate::parse_source(&format!("{head}\n{src}"), None).unwrap();
        let opts = Options {
            with: with.to_vec(),
            ..Options::default()
        };
        lower_with(&module, &gctx, &opts).diagnostics
    };
    // No value is read into the property of a map.
    let keyed = "declare function keyed<K extends keyof M>(k: K): boolean;";
    let warnings = lower(&format!("{map}\n{keyed}"), &[]);
    assert_eq!(warnings, [""; 0]);
    // One is where an index reads it.
    let on = "declare function on<K extends keyof M>(k: K, cb: (v: M[K]) => void): void;";
    let warnings = lower(&format!("{map}\n{on}"), &[]);
    assert_eq!(
        warnings,
        ["`on(K,fn(M[K]))`: parameter `cb` reads `MB`, whose arms `Ev` and `Other` can't be told apart (an object): each reads as `Ev`"]
    );
    // A map has no constructor to require nothing.
    let lib = "ir 1;\nlib maps;\n\ntype interface LibMap {\n  get open(): str;\n}\n";
    let lib = ts_gen_abi::text::parse(lib).unwrap();
    let warnings = lower(
        "interface OwnMap extends LibMap { close: Ev; }
         declare function own<K extends keyof OwnMap>(k: K): void;",
        std::slice::from_ref(&lib),
    );
    assert_eq!(warnings, [""; 0]);
    // One nothing names is a map for the lib's it extends, and says what
    // that takes from it: no root keeps a lib's map whole.
    let warnings = lower(
        "interface OwnMap extends LibMap { close: Ev; fire(): void }
         interface Dict extends LibMap { close: Ev; }",
        std::slice::from_ref(&lib),
    );
    assert_eq!(
        warnings,
        [
            "`OwnMap`: nothing names it and it extends a lib's `type interface`, which no value is, so it is one without its setters and `fire`",
            "`Dict`: nothing names it and it extends a lib's `type interface`, which no value is, so it is one without its `new` and setters",
        ]
    );
    // A map's namesake elsewhere keeps what it warns of.
    let warnings = lower(
        "interface M extends Array<Ev> { x: string }
         declare namespace NS {
           interface M { a: Ev }
           function k<K extends keyof M>(k: K): void;
         }",
        &[],
    );
    assert_eq!(
        warnings,
        ["`M`: its parent `Array<Ev>` isn't an interface of the input, so `new()` builds the empty object and requires nothing"]
    );
}

#[test]
fn what_a_provides_file_names_where_a_value_is_typed_is_a_value() {
    let src = "interface Settings { depth: number }
         declare function get<K extends keyof Settings>(key: K): Settings[K];";
    let text = ir_providing(src, "export function is(x: unknown): x is Settings;");
    assert!(
        text.contains("\ninterface Settings {\n  @js(object"),
        "{text}"
    );
}

/// What the parse notes of a type it reads less of than was written
/// changes which interfaces are values, and nothing else of the IR.
#[test]
fn what_is_read_less_of_changes_nothing_else_of_the_ir() {
    let lowers_alike = |with: &str, without: &str| {
        let m = "interface M { a: string } interface Ev { type: string }
                 interface Map2 { a: Ev; b: M }\n";
        assert_eq!(
            ir(&format!("{m}{with}")),
            ir(&format!("{m}{without}")),
            "{with}"
        );
    };
    // A keyed result, a made-up name and an intersection's parts.
    lowers_alike(
        "declare class C { g<K extends keyof Map2>(this: M, k: K): Map2[K]; }",
        "declare class C { g<K extends keyof Map2>(k: K): Map2[K]; }",
    );
    lowers_alike(
        "declare function g<K extends keyof Map2>(this: M, k: K): Map2[K];",
        "declare function g<K extends keyof Map2>(k: K): Map2[K];",
    );
    lowers_alike(
        "declare class C { m(this: M): Promise<{ a: string }>; n(): Promise<{ a: string }>; }",
        "declare class C { m(): Promise<{ a: string }>; n(): Promise<{ a: string }>; }",
    );
    lowers_alike(
        "declare class C { m(this: M): string | null; test(x: unknown): x is M; }",
        "declare class C { m(): string | null; test(x: unknown): boolean; }",
    );
    let text = ir("interface M { a: string } interface Ev { type: string }
         declare function f(x: (new () => M) & Ev): void;");
    assert_lines(&text, &["f(x: Any) throws;"]);

    // A tag of a side file and of `--attr` is on the member all the same.
    let m = "interface M { a: string }\n";
    let with = format!(
        "{m}declare class C {{ size(this: M): number; maybe(this: M): string | null; }}
         declare function f(this: M): number;"
    );
    let without = format!(
        "{m}declare class C {{ size(): number; maybe(): string | null; }}
         declare function f(): number;"
    );
    let side = "declare class C {
           /** @tw-abi u32 */ size(): number;
           /** @tw-nullish */ maybe(): string | null;
         }
         /** @tw-abi u32 */
         declare function f(): number;";
    let annotated = ir_annotated(&with, side).unwrap();
    assert_eq!(annotated, ir_annotated(&without, side).unwrap());
    assert_lines(
        &annotated,
        &["  size(): u32 throws;", "  maybe(): str? throws;"],
    );
    let attrs = ["C.size=abi(u32)", "f=abi(u32)"];
    assert_eq!(
        ir_attr(&with, &attrs).unwrap(),
        ir_attr(&without, &attrs).unwrap()
    );

    // A function `--provides` exports with a `this` parameter.
    let provides = |f: &str| ir_providing("interface M { a: string }", f);
    assert_eq!(
        provides("export function f(this: M): Promise<number>;"),
        provides("export function f(): Promise<number>;")
    );
}

/// [`whole_beside_std`], of each of `erased`: those that leave `M` a map.
fn reduced_of<'a>(erased: &[&'a str]) -> Vec<&'a str> {
    let reduced = erased.iter().filter(|rest| !whole_beside_std(rest));
    reduced.copied().collect()
}

#[test]
fn an_erased_type_of_an_alias_or_a_union_is_followed() {
    assert_eq!(
        reduced_of(&[
            // An alias that lowers to an enum, and one that isn't lowered.
            "type Listener = string | ((this: M, ev: E) => void);",
            "type G = M extends object ? M : never;",
        ]),
        [""; 0]
    );
    let opts = Options {
        roots: vec!["Listener".into()],
        ..Options::default()
    };
    let text = ir_with(
        "interface E { type: string; } interface M { a: E; }
         declare function k<K extends keyof M>(k: K): void;
         type Listener = string | ((this: M, ev: E) => void);",
        &opts,
    );
    assert!(text.contains("\ninterface M {\n  @js(object"), "{text}");
}

#[test]
fn two_erased_types_that_read_alike_each_name_what_they_name() {
    let n = "interface N { b: E } declare function kn<K extends keyof N>(k: K): void;";
    let erased = [
        "declare function f(x: (N extends object ? N : never) | (M extends object ? M : never)): void;",
        "declare function f(x: (new () => N) | (new () => M)): void;",
        "declare function f(x: string | ((this: N) => void) | ((this: M) => void)): void;",
        "declare function f(x: (new () => N) & (new () => M)): void;",
        "declare function f(x: Array<new () => N> | Array<new () => M>): void;",
        "interface F { (x: unknown): x is N } interface F { (x: unknown): x is M }
         declare const f: F;",
    ];
    let erased: Vec<String> = erased.iter().map(|e| format!("{n} {e}")).collect();
    let erased: Vec<&str> = erased.iter().map(String::as_str).collect();
    assert_eq!(reduced_of(&erased), [""; 0]);
}

#[test]
fn a_member_the_parse_drops_is_a_value_of_its_declaration_in_any_block() {
    assert_eq!(
        reduced_of(&[
            "interface F { a: string } interface F { new (x: M): F } declare const f: F;",
            "declare const sym: unique symbol;
             interface F { a: string } interface F { [sym]: M } declare const f: F;",
            "declare const sym: unique symbol;
             interface F { a(): string } interface F { [sym](): M; b(): void }
             declare const f: F;",
            "interface F { a: string } interface F { (x: M): void; m(): void }
             declare const f: F;",
            // The static side of a class, named and written inline.
            "interface X { id: string }
             interface XConstructor { new(): X; (x: M): X; readonly prototype: X }
             declare var X: XConstructor;",
            "declare const sym: unique symbol; interface X { id: string }
             declare var X: { prototype: X; new(): X; [sym]: M };",
            "interface X { id: string }
             declare var X: { prototype: X; new(): X; (x: M): X; };",
            "interface X { id: string }
             declare var X: { prototype: X; new(): X; [k: string]: M; };",
            "declare const sym: unique symbol; interface X { id: string }
             interface XConstructor { new(): X; readonly prototype: X; [sym]: M }
             declare var X: XConstructor;",
            "declare const sym: unique symbol; interface X { id: string }
             interface XConstructor { new(): X; readonly prototype: X; [sym](): M }
             declare var X: XConstructor;",
            "interface X { id: string }
             interface XConstructor { new(): X; readonly prototype: X; <T extends M>(x: T): X }
             declare var X: XConstructor;",
        ]),
        [""; 0]
    );
}

#[test]
fn what_a_signature_read_as_less_is_written_with_is_a_value() {
    assert_eq!(
        reduced_of(&[
            // A bound, a default and a `this` of a signature that is
            // dropped, or read without its type parameters.
            "declare function f(cb: <T extends M>(x: T) => void): void;",
            "declare function f(cb: <T = M>(x: T) => void): void;",
            "declare function f(): { m(this: M): void };",
            "declare function f(): { m<T extends M>(x: T): void };",
            "interface I { <T extends M>(x: T): void; b: string } declare const i: I;",
            "interface I { (this: M): void; b: string } declare const i: I;",
            "declare function f(x: new <T extends M>() => T): void;",
            "declare const v: { m<T extends M>(x: T): void }[\"m\"];",
            "declare const v: { m(this: M): void; n: string };",
            // A construct signature's type parameter that is the class's.
            "interface X<T> { id: T }
             interface XConstructor { new <T extends M>(x: T): X<T>; readonly prototype: X<any> }
             declare var X: XConstructor;",
            "interface X<T> { id: T }
             declare var X: { new <T extends M>(x: T): X<T>; prototype: X<any> };",
            "interface X<T> { id: T }
             declare var X: { new <T extends M = M>(x: T): X<T>; prototype: X<any> };",
            "declare function v<T>(x: T extends (infer U extends M) ? U : never): void;",
            // A parent that is evaluated to nothing.
            "interface L extends Omit<M[], \"length\"> { extra: string }
             declare function v(): L;",
            "interface L extends Omit<M, never>, Pick<M[], \"length\"> { }
             declare function v(): L;",
            // A method of what a parent is evaluated from.
            "interface M2 { m(): M; a: string }
             declare function k2<K extends keyof M2>(k: K): void;
             interface L extends Partial<M2> { extra: string }
             declare function v(): L;",
        ]),
        [""; 0]
    );
}

/// An erased type that is a generic of the input at its arguments names
/// each as the generic names its parameter.
#[test]
fn an_argument_of_an_erased_generic_is_named_as_its_parameter_is() {
    let reduced = |rest: &str| {
        let text = ir(&format!(
            "interface Ev {{ type: string }} interface SockMap {{ open: Ev }}\n{rest}"
        ));
        let reduced = text.contains("\ntype interface SockMap {");
        assert!(reduced || text.contains("\ninterface SockMap {"), "{text}");
        reduced
    };
    let emitter = |this: &str| {
        format!(
            "declare class Emitter<M extends Record<string, Ev>> {{
               on<K extends keyof M>(type: K, listener: ({this}ev: M[K]) => void): void;
             }}"
        )
    };
    let sock = "on<K extends keyof SockMap>(type: K, listener: (ev: SockMap[K]) => void): void;";
    // A `this` that is the class at its own parameter, and a parent the
    // class implements.
    assert!(reduced(&format!(
        "{} declare class Sock extends Emitter<SockMap> {{ }}",
        emitter("this: Emitter<M>, ")
    )));
    assert!(reduced(&format!(
        "{} declare class Sock implements Emitter<SockMap> {{ {sock} }}",
        emitter("")
    )));
    // One that names its parameter where a value is typed has it a value.
    assert!(!reduced(&format!(
        "declare class Holder<M> {{ held: M; }} {}
         declare class Sock implements Emitter<SockMap> {{ {sock} take(this: Holder<SockMap>): void; }}",
        emitter("")
    )));
}

/// A type parameter of the holder that only an erased type names, as the
/// argument of a generic that keys it, is a value still: the IR alone has
/// it named by nothing, and what is erased only adds to that.
#[test]
fn a_parameter_passed_to_a_generic_that_keys_it_is_a_map_whatever_the_ir_states() {
    let emitter = |bound: &str| {
        format!(
            "interface Ev {{ type: string }} interface Bound {{ a: Ev }}
             declare class Emitter<T extends {bound}> {{
               on<K extends keyof T>(type: K, listener: (ev: T[K]) => void): void;
             }}"
        )
    };
    let record = "Record<string, Ev>";
    for (bound, holder) in [
        (record, "declare class Sock<X extends Record<string, Ev>> { m(this: Emitter<X>): void }"),
        (record, "declare class Sock<X extends Record<string, Ev>> { m(x: unknown): x is Emitter<X> }"),
        (record, "declare class Sock<X extends Record<string, Ev>> { m(cb: (this: Emitter<X>) => void): void }"),
        (record, "interface Sock<X extends Record<string, Ev>> { m(this: Emitter<X>): void }"),
        ("Bound", "declare class Sock<X extends Bound> { m(this: Emitter<X>): void }"),
    ] {
        // A bound is a value's. `ir` holds what is lowered to the
        // validator, which has no member of `Sock` name `X`.
        let text = ir(&format!("{}\n{holder}", emitter(bound)));
        assert!(text.contains("\ninterface Bound {"), "{text}");
    }
    let sock_map = |used: &str| {
        let text = ir(&format!(
            "{}\ninterface SockMap {{ open: Ev }}\n{used}",
            emitter(record)
        ));
        let whole = text.contains("\ninterface SockMap {");
        assert!(
            whole || text.contains("\ntype interface SockMap {"),
            "{text}"
        );
        whole
    };
    // No `SockMap` crosses where an `Emitter` of it does, though the IR
    // states neither.
    for passed in [
        "declare class Sock<X extends Record<string, Ev>> { m(this: Emitter<X>): void }
         declare const s: Sock<SockMap>;",
        "interface Plugin<M extends Record<string, Ev>> { install(this: Emitter<M>): void }
         declare class Sock extends Emitter<SockMap> { use(p: Plugin<SockMap>): void }",
    ] {
        assert!(!sock_map(passed), "{passed}");
    }
    for valued in [
        "declare class Sock<X extends Record<string, Ev>> { m(this: X): void }
         declare const s: Sock<SockMap>;",
        // An argument of an alias is a value's.
        "type Listener<M extends Record<string, Ev>> = (this: Emitter<M>, ev: Ev) => void;
         declare class Sock extends Emitter<SockMap> { add(l: Listener<SockMap>): void }",
    ] {
        assert!(sock_map(valued), "{valued}");
    }
}

/// An arm of a union that is a type parameter reads as `Any` in the enum,
/// so the parameter is a value there, as where it is written alone: what
/// a state holder takes is its state or a function of it.
#[test]
fn a_type_parameter_a_union_arm_reads_less_of_is_a_value() {
    let whole = |holder: &str, held: &str| {
        let text = ir(&format!(
            "interface Ev {{ type: string }}
             interface Settings {{ depth: number; label: string }}
             {holder}\n{held}"
        ));
        let whole = text.contains("\ninterface Settings {");
        assert!(
            whole || text.contains("\ntype interface Settings {"),
            "{text}"
        );
        whole
    };
    let store = |kind: &str, next: &str| {
        format!(
            "{kind} Store<T extends Record<string, unknown>> {{
               get<K extends keyof T>(key: K): T[K];
               set(next: {next}): void;
             }}"
        )
    };
    let value = "declare const settings: Store<Settings>;";
    for next in [
        "T | ((prev: T) => T)",
        "T | string",
        "T | Ev",
        "T | T[]",
        "Promise<T> | T",
    ] {
        for kind in ["declare class", "interface"] {
            assert!(whole(&store(kind, next), value), "{kind}: {next}");
        }
        let heir = "declare class Mine extends Store<Settings> {}";
        assert!(whole(&store("declare class", next), heir), "{next}");
    }
    // One an arm doesn't lose is as it is named.
    for next in ["T[K] | null", "string | undefined"] {
        let next = next.replace("T[K]", "T[keyof T]");
        assert!(!whole(&store("declare class", &next), value), "{next}");
    }
    assert!(whole(&store("declare class", "T | null"), value));
}

/// What the parse read less of in a declaration is read less of in each
/// place the evaluator copies its members to or instantiates its type
/// at, whose holder may be reached where the declaration isn't.
#[test]
fn what_a_declaration_reads_less_of_is_so_where_it_is_copied_to() {
    // The members of an interface that is keyed alone.
    let keyed = |make: &str, copy: &str| {
        format!(
            "interface I {{ make: {make}; b: string }}
             declare function kk<K extends keyof I>(k: K): void;
             {copy}"
        )
    };
    let copies = [
        "declare function f(): Pick<I, \"make\">;",
        "declare function f(x: Partial<I>): void;",
        "declare function f(): I[\"make\"];",
        "declare function f(): Readonly<I>;",
        "declare function f(): Omit<I, \"b\">;",
        "interface J extends Partial<I> {} declare const j: J;",
    ];
    for copy in copies {
        assert!(whole_beside_std(&keyed("new () => M", copy)), "{copy}");
    }
    for make in ["(this: M) => void", "(x: unknown) => x is M"] {
        assert!(whole_beside_std(&keyed(make, copies[0])), "{make}");
    }
    // A copy of what names nothing less leaves the map one.
    assert!(!whole_beside_std(&keyed("new () => E", copies[0])));
    // The type of a generic alias at its arguments.
    let object = "{ test: (x: unknown) => x is T; n: number }";
    for of in ["{} | null", "{}[]", "Promise<{}>", "{} | string"] {
        let of = of.replace("{}", object);
        let alias = format!("type O<T> = {of}; declare class D {{ p: O<M> }}");
        assert!(whole_beside_std(&alias), "{alias}");
    }
    assert!(whole_beside_std(
        "type H<T> = { [K in keyof T]: (this: T, ev: T[K]) => void };
         declare function on(h: H<M>): void;"
    ));
    // Through an alias that passes its parameter on.
    assert!(whole_beside_std(&format!(
        "type O<T> = {object} | null; type P<U> = O<U> | string;
         declare class D {{ p: P<M> }}"
    )));
    // An argument of an alias is a value's, whatever the alias writes.
    assert!(whole_beside_std(
        "type O<T> = { n: number } | null; declare class D { p: O<M> }"
    ));
    // An argument that is the reader's type parameter is a value of it,
    // for what the reader is given.
    assert!(whole_beside_std(&format!(
        "type O<T> = {object} | null; declare class D<X> {{ p: O<X> }}
         declare const d: D<M>;"
    )));
    // It is a value where it is written, whatever reads the copy.
    assert!(whole_beside_std(&keyed(
        "new () => M",
        "interface J { x: Pick<I, \"make\"> }
         declare function kj<K extends keyof J>(k: K): void;"
    )));
}

/// The `as` clause of a mapped type is written in it as its keys and its
/// values are, and the whole reads as an untyped value.
#[test]
fn the_as_clause_of_a_mapped_type_names_a_value() {
    assert!(whole_beside_std(
        "declare function f(): { [K in \"a\" as M extends object ? K : never]: string };"
    ));
}

/// A function type's bounds are converted once, however deep one is
/// written in its own: twice each would double with every level.
#[test]
fn a_function_type_in_its_own_bound_is_read_once() {
    let mut written = "M".to_string();
    for _ in 0..48 {
        written = format!("<T extends {written}>(x: T) => void");
    }
    let started = std::time::Instant::now();
    assert!(whole_beside_std(&format!(
        "declare function f(x: {written}): void;"
    )));
    assert!(whole_beside_std(&format!(
        "declare class C {{ m{}: void; }}",
        written.strip_suffix(" => void").unwrap()
    )));
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
}

/// Whether `Settings` of `src` is whole, lowered against the std lib and
/// held to the validator.
#[track_caller]
fn settings_whole(src: &str) -> bool {
    let opts = Options {
        with: vec![ts_gen_abi::text::parse(crate::STD_IR).unwrap()],
        ..Options::default()
    };
    let src = format!("interface Settings {{ depth: number; label: string }}\n{src}");
    let (module, gctx) = crate::parse_source(&src, None).unwrap();
    let lowered = lower_with(&module, &gctx, &opts);
    let text = ts_gen_abi::text::print(&lowered.ir);
    let checks = ts_gen_abi::validate::Options {
        libs: &opts.with,
        ..Default::default()
    };
    if let Err(errors) = ts_gen_abi::validate::validate_with(&lowered.ir, checks) {
        let errors: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("{}\n{text}", errors.join("\n"));
    }
    let whole = text.contains("\ninterface Settings {\n  @js(object");
    assert!(
        whole || text.contains("\ntype interface Settings {"),
        "{text}"
    );
    whole
}

/// A generic that keys its parameter has a value of it cross in ways the
/// IR states less of than is written, or states of another declaration:
/// the source names it a value in each.
#[test]
fn a_value_of_a_keyed_parameter_keeps_its_argument_whole() {
    let keyed = "get<K extends keyof T>(key: K): T[K];";
    let store = |members: &str| {
        format!("declare class Store<T extends Record<string, unknown>> {{ {keyed} {members} }}")
    };
    assert!(!settings_whole(&format!(
        "{}\ndeclare const settings: Store<Settings>;",
        store("")
    )));
    for valued in [
        // A function's own parameter bounded by it, and its predicate.
        format!(
            "{}\ndeclare function createStore<S extends Settings>(init: S | (() => S)): Store<S>;",
            store("")
        ),
        format!(
            "{}\ndeclare function isSettings<S extends Settings>(store: Store<S>, x: unknown): x is S;",
            store("")
        ),
        // An arm of a union, in an interface, beside a member that
        // passes the parameter on, and in a class that extends the one
        // that keys it.
        format!(
            "interface Store<T extends Record<string, unknown>> {{
               {keyed}
               set(next: T | ((prev: T) => T)): void;
             }}
             declare const settings: Store<Settings>;"
        ),
        format!(
            "interface Store<T extends Record<string, unknown>> {{
               {keyed}
               set(next: T | ((prev: T) => T)): void;
               scope(prefix: string): Store<T>;
             }}
             declare const settings: Store<Settings>;"
        ),
        format!(
            "declare class Emitter<T extends Record<string, unknown>> {{ {keyed} }}
             declare class Store<T extends Record<string, unknown>> extends Emitter<T> {{
               set(next: T | ((prev: T) => T)): void;
             }}
             declare const settings: Store<Settings>;"
        ),
        // A predicate, of an alias of an object type and of an interface.
        format!(
            "type Schema<T extends Record<string, unknown>> = {{ {keyed} is(x: unknown): x is T; }};
             declare const settings: Schema<Settings>;"
        ),
        format!(
            "interface Schema<T extends Record<string, unknown>> {{ {keyed} is(x: unknown): x is T; }}
             declare const settings: Schema<Settings>;"
        ),
        // An argument of an interface and of an alias that hold it.
        format!(
            "interface Result<D> {{ data: D }}
             {}
             declare const settings: Store<Settings>;",
            store("load(): Promise<Result<T> | null>;")
        ),
        format!(
            "type Result<D> = {{ data: D }} | null;
             {}
             declare const settings: Store<Settings>;",
            store("load(): Promise<Result<T>>;")
        ),
        // The constructor of an abstract class, which the IR has none of.
        format!(
            "declare abstract class Store<T extends Record<string, unknown>> {{
               constructor(init: T);
               {keyed}
             }}
             declare class App extends Store<Settings> {{}}"
        ),
        // A `var`'s constructor at its own parameters, which are the
        // interface's.
        format!(
            "interface Store<T extends Record<string, unknown>> {{ {keyed} }}
             declare var Store: {{
               new <T extends Record<string, unknown>>(init: T): Store<T>;
               prototype: Store<any>;
             }};
             declare class App {{ m(this: Store<Settings>): void }}"
        ),
    ] {
        assert!(settings_whole(&valued), "{valued}");
    }
}

#[test]
fn a_nested_inline_type_carries_the_type_parameters_it_names() {
    let nested = ir("declare class Store<T> { nested(): { data: { value: T } }; }");
    assert_lines(
        &nested,
        &[
            "  nested(): StoreNestedReturn<T> throws;",
            "interface StoreNestedReturn<T> {",
            "  get data(): StoreNestedReturnData<T>;",
            "interface StoreNestedReturnData<T> {",
        ],
    );
    let parent = ir("interface Options<T> { initial: T; name: string }
         declare class Store<T> { opts(o: Options<T> & { extra: string }): void; }");
    assert_lines(
        &parent,
        &[
            "  opts(o: StoreO<T>) throws;",
            "interface StoreO<T> extends Options<T> {",
        ],
    );
    let arms = ir("declare class Store<T> { opts(o: { a: { init: T | (() => T) } }): void; }");
    assert_lines(
        &arms,
        &[
            "  opts(o: StoreO<T>) throws;",
            "interface StoreO<T> {",
            "  get a(): StoreOA<T>;",
            "interface StoreOA<T> {",
        ],
    );
}

/// A side file's `@throws` and the type of its `@retype` member are the
/// input's member's, and what they name is a value. What the side file
/// writes besides is no reference of the input's.
#[test]
fn what_a_side_file_has_a_member_throw_or_be_typed_is_a_value() {
    let input = "interface E { type: string }
         interface M { a: E; b: E }
         declare function key<K extends keyof M>(k: K): M[K];
         declare class C { m(): void; readonly p: unknown; q(m: string): void; }";
    let whole = |side: &str| {
        let text = ir_annotated(input, side).unwrap();
        let whole = text.contains("\ninterface M {\n  @js(object");
        assert!(whole || text.contains("\ntype interface M {"), "{text}");
        whole
    };
    assert!(whole("declare class C { /** @throws {M} */ m(): void; }"));
    assert!(whole(
        "declare class C { /** @retype */ readonly p: M | null; }"
    ));
    assert!(!whole(
        "declare class C { /** @tw-feature c */ q(m: string): void; }"
    ));
}

/// A declaration is what the parse merges it into, wherever its parts
/// are written: a reference to any of them is one to it.
#[test]
fn a_reference_is_to_the_declaration_the_parse_merges() {
    let whole = |src: &str| {
        let text = ir(&format!("interface E {{ type: string }}\n{src}"));
        let whole = text.contains("interface M {\n") && !text.contains("type interface M {");
        assert!(whole || text.contains("type interface M {"), "{text}");
        whole
    };
    let global = |rest: &str| {
        format!(
            "export {{}};
             declare global {{
               interface M {{ a: E }}
               function key<K extends keyof M>(k: K): M[K];
             }}
             {rest}"
        )
    };
    assert!(!whole(&global("")));
    assert!(whole(&global("export declare function f(m: M): void;")));
    assert!(whole(&global("declare global { function f(m: M): void; }")));

    let namespace = |rest: &str| {
        format!(
            "declare namespace N {{
               interface M {{ a: E }}
               function key<K extends keyof M>(k: K): M[K];
             }}
             {rest}"
        )
    };
    assert!(!whole(&namespace("")));
    assert!(whole(&namespace("declare function f(m: N.M): void;")));
    assert!(whole(&namespace(
        "declare namespace N { function f(m: M): void; }"
    )));
    // A namesake is another declaration.
    assert!(!whole(&namespace(
        "declare namespace O { interface M { b: E } function f(m: M): void; }"
    )));

    let module = |rest: &str| {
        format!(
            "declare module \"m\" {{
               interface M {{ a: E }}
               export function key<K extends keyof M>(k: K): M[K];
             }}
             {rest}"
        )
    };
    assert!(!whole(&module("")));
    assert!(whole(&module(
        "declare module \"m\" { export function f(m: M): void; }"
    )));

    // A class and the interface that merges into it, and an interface
    // and the static side of its `var`, whose own parameter is no
    // parameter of the interface.
    let keyed = "get<K extends keyof T>(k: K): T[K];";
    let m = "interface M { a: E }";
    assert!(!whole(&format!(
        "{m} declare class C<T> {{ {keyed} }} interface C<T> {{ n: number }}
         declare const c: C<M>;"
    )));
    assert!(whole(&format!(
        "{m} declare class C<T> {{ {keyed} }} interface C<T> {{ all(): T }}
         declare const c: C<M>;"
    )));
    assert!(!whole(&format!(
        "{m} interface S<T> {{ {keyed} }}
         declare var S: {{ new <T>(): S<T>; from<T>(x: T): S<T> }};
         declare const s: S<M>;"
    )));
    assert!(whole(&format!(
        "{m} interface S<T> {{ {keyed} }}
         declare var S: {{ new <T>(init: T): S<T> }};
         declare const s: S<M>;"
    )));
}

/// The IR of `src` and what lowering it warns of.
fn warned(src: &str) -> (String, Vec<String>) {
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower(&module, &gctx);
    (printed(&lowered), lowered.diagnostics)
}

/// The struct `name` of `text`.
fn struct_of<'t>(text: &'t str, name: &str) -> &'t str {
    let at = text
        .find(&format!("struct {name} {{"))
        .unwrap_or_else(|| panic!("no struct {name} in\n{text}"));
    let end = text[at..].find("\n}").unwrap();
    &text[at..at + end + 2]
}

/// `src` is lowered as it is without its `@tw-struct` tags, with the
/// one warning that `name` stays `kind`, as `why`.
#[track_caller]
fn assert_no_struct(src: &str, name: &str, kind: &str, why: &str) {
    let (text, warnings) = warned(src);
    let untagged = src.replace("@tw-struct", "");
    assert_ne!(untagged, src);
    let (plain, expected) = warned(&untagged);
    assert_eq!(text, plain);
    let own: Vec<&String> = (warnings.iter())
        .filter(|w| !expected.contains(w))
        .collect();
    let want = format!("`{name}`: `@tw-struct` leaves it {kind}, as {why}");
    assert_eq!(own, [&want], "\n{text}");
}

#[test]
fn a_tagged_dictionary_is_a_struct_wherever_it_is_named() {
    let (text, warnings) = warned(
        "/**
          * A point.
          * @tw-struct
          */
         interface Point { x: number; y: number; label?: string; }
         /** @tw-struct */
         interface Segment { from: Point; to: Point; tags: string[]; }
         interface Shape { origin: Point; outline?: Point[]; }
         type PointOrName = Point | string;
         type Origin = Point;
         declare class Canvas {
           constructor();
           draw(p: Point): Point;
           path(): Point[];
           segment(s?: Segment): Segment | undefined;
           measure(): Promise<Segment>;
           each(cb: (p: Point) => void): void;
           byName(): Map<string, Point>;
           find(at: PointOrName): PointOrName;
           pair(): [Point, Origin];
           at: Point | null;
         }",
    );
    assert_eq!(
        struct_of(&text, "Point"),
        "struct Point {\n  x: f64;\n  y: f64;\n  label: str?;\n}"
    );
    assert_eq!(
        struct_of(&text, "Segment"),
        "struct Segment {\n  from: Point;\n  to: Point;\n  tags: arr<str>;\n}"
    );
    assert_lines(
        &text,
        &[
            "/// A point.",
            "  draw(p: Point): Point throws;",
            "  path(): arr<Point> throws;",
            "  segment(): Segment? throws;",
            "  segment(s: Segment): Segment? throws;",
            "  measure(): future<Segment>;",
            "  each(cb: fn(Point)) throws;",
            "  byName(): Map<Str, Point> throws;",
            "  find(at: PointOrName): PointOrName throws;",
            "  pair(): (Point, Point) throws;",
            "  get at(): Point!;",
            "  set at(value: Point!);",
            // A property of a dictionary that is none.
            "  new(origin: Point);",
            "  get origin(): Point;",
            "  get outline(): arr<Point>?;",
            "  Point(Point);",
            "type Origin = Point;",
        ],
    );
    // It is a type alone: no constructor, getter or setter of its own.
    assert_no_line(&text, "interface Point");
    assert_no_line(&text, "get x()");
    assert_no_line(&text, "set x(");
    assert_eq!(warnings, [""; 0]);

    // A field is nullable as its getter is.
    let src = "/** @tw-struct */
         interface Gap { width?: number | null; end: number | null; start?: number; }";
    assert_eq!(
        struct_of(&ir(src), "Gap"),
        "struct Gap {\n  width: f64?;\n  end: f64!;\n  start: f64?;\n}"
    );
    assert_eq!(
        struct_of(&strict_ir(src), "Gap"),
        "struct Gap {\n  width: f64?!;\n  end: f64!;\n  start: f64?;\n}"
    );
}

#[test]
fn a_structs_fields_are_its_properties_a_parents_before_its_own() {
    let src = "interface Named { /** Its name. */ name: string; id?: number; }
         interface Held<T> { value: T; all: T[]; }
         /**
          * @deprecated Use `Account`.
          * @tw-feature users
          * @tw-struct
          */
         interface User extends Named, Held<number> {
           /**
            * Its age.
            * @tw-abi u8
            * @deprecated Use `born`.
            */
           age: number;
           id: string;
           \"content-type\"?: string | null;
           new: boolean;
           get total(): number;
           set total(value: number);
           readonly tags: readonly string[];
           kind: \"guest\" | \"member\";
           role: number | string;
           /** @tw-nullish */
           note: string | null;
         }
         declare function load(): User;";
    let (text, warnings) = warned(src);
    assert_eq!(
        struct_of(&text, "User"),
        "struct User {
  /// Its name.
  name: str;
  value: f64;
  all: arr<F64>;
  /// Its age.
  @deprecated(\"Use `born`.\")
  age: u8;
  id: str;
  \"content-type\": str?;
  new: bool;
  total: f64;
  tags: arr<str>;
  kind: UserKind;
  role: UserRole;
  note: str?;
}"
    );
    assert_lines(
        &text,
        &[
            "@feature(\"users\")",
            "@deprecated(\"Use `Account`.\")",
            // Its parents stay what they are, and it extends neither.
            "interface Named {",
            "interface Held<T> {",
            "/// A value of `User.kind`.",
            "enum UserKind {",
            "/// A value of `User.role`.",
            "enum UserRole {",
        ],
    );
    assert_eq!(warnings, [""; 0]);

    // Three states are kept where they're asked for.
    let strict = strict_ir(src);
    assert_lines(&strict, &["  \"content-type\": str?!;", "  note: str?;"]);
}

#[test]
fn an_alias_of_one_object_type_is_a_struct() {
    let (text, warnings) = warned(
        "interface Options { name: string; size?: number; readonly fixed: boolean; }
         /** @tw-struct */
         type Size = { readonly width: number; height: number | null; };
         /** @tw-struct */
         type Sized = Pick<Options, \"name\" | \"size\">;
         declare function resize(to: Size, of: Sized): Size;",
    );
    assert_eq!(
        struct_of(&text, "Size"),
        "struct Size {\n  width: f64;\n  height: f64!;\n}"
    );
    assert_eq!(
        struct_of(&text, "Sized"),
        "struct Sized {\n  name: str;\n  size: f64?;\n}"
    );
    assert_lines(&text, &["resize(to: Size, of: Sized): Size throws;"]);
    assert_eq!(warnings, [""; 0]);
}

#[test]
fn a_struct_is_declared_where_its_interface_would_be() {
    let (text, warnings) = warned(
        "declare namespace Geo {
           /** @tw-struct */
           interface Rect { min: number; max: number; }
           function area(r: Rect): number;
         }
         declare module \"shapes\" {
           /** @tw-struct */
           export interface Circle { r: number; }
           export function make(r: Geo.Rect): Circle;
         }
         /** @tw-struct */
         interface Any { a: number; }
         declare function use(r: Geo.Rect, a: Any): void;",
    );
    assert_lines(
        &text,
        &[
            "  struct Rect {",
            "  area(r: Rect): f64 throws;",
            "  struct Circle {",
            "  make(r: Geo.Rect): Circle throws;",
            // A type export, as an interface's is.
            "  export { make, Circle };",
            "struct Any_ {",
            "use(r: Geo.Rect, a: Any_) throws;",
        ],
    );
    assert_eq!(warnings, [""; 0]);
}

#[test]
fn a_declaration_that_is_no_dictionary_is_no_struct() {
    let alone = "a struct has properties alone";
    for (src, name, kind, why) in [
        (
            "/** @tw-struct */ declare class Shape { area: number; }",
            "Shape",
            "a class",
            "a struct is an interface, or an alias of one object type".to_string(),
        ),
        (
            "/** @tw-struct */ type Name = string; declare function f(n: Name): void;",
            "Name",
            "an alias",
            "a struct is an interface, or an alias of one object type".to_string(),
        ),
        (
            "/** @tw-struct */ type Level = \"low\" | \"high\"; declare function f(l: Level): void;",
            "Level",
            "an enum",
            "a struct is an interface, or an alias of one object type".to_string(),
        ),
        (
            "/** @tw-struct */ declare function f(): void;",
            "f",
            "a function",
            "a struct is an interface, or an alias of one object type".to_string(),
        ),
        (
            "/** @tw-struct */ interface Box<T> { value: T; }",
            "Box",
            "an interface",
            "a struct has no type parameters".to_string(),
        ),
        (
            "/** @tw-struct */ interface Api { name: string; fetch(): void; }",
            "Api",
            "an interface",
            format!("its `fetch` is a method, and {alone}"),
        ),
        (
            "/** @tw-struct */ interface Call { (x: number): void; }
             declare function on(call: Call): void;",
            "Call",
            "an alias",
            "a struct is an interface, or an alias of one object type".to_string(),
        ),
        (
            "/** @tw-struct */ interface Thing { size: number; }
             declare var Thing: { prototype: Thing; new (): Thing; readonly count: number; };",
            "Thing",
            "a class",
            "a struct is an interface, or an alias of one object type".to_string(),
        ),
        (
            "declare class Resource { id: string; }
             /** @tw-struct */ interface Handle extends Resource { label: string; }",
            "Handle",
            "an interface",
            "its parent `Resource` isn't a dictionary of the input, whose properties a struct \
             has as its own"
                .to_string(),
        ),
        (
            "interface Fetcher { fetch(): void; }
             /** @tw-struct */ interface Stub extends Fetcher { id: string; }",
            "Stub",
            "an interface",
            "its parent `Fetcher` isn't a dictionary of the input, whose properties a struct \
             has as its own"
                .to_string(),
        ),
        (
            "/** @tw-struct */ interface Failure extends Error { code: number; }",
            "Failure",
            "an interface",
            "its parent `Error` isn't a dictionary of the input, whose properties a struct has \
             as its own"
                .to_string(),
        ),
        (
            "/** @tw-struct */ interface Bag { [key: string]: number; a: number; }",
            "Bag",
            "an interface",
            "it has an index signature, and a struct has the fields it declares alone".to_string(),
        ),
        (
            "interface Open { [key: string]: number; }
             /** @tw-struct */ interface Closed extends Open { a: number; }",
            "Closed",
            "an interface",
            "its parent `Open` has an index signature, and a struct has the fields it declares \
             alone"
                .to_string(),
        ),
        (
            "/** @tw-struct */ interface Keyed { a: number; [Symbol.iterator](): Iterator<number>; }",
            "Keyed",
            "an interface",
            "it has `[Symbol.iterator]`, keyed by a symbol, and a field is named by a string"
                .to_string(),
        ),
        (
            "/** @tw-struct */ interface Sink { a: number; set level(value: number); }",
            "Sink",
            "an interface",
            "it writes `level` and never reads it, and a field is read".to_string(),
        ),
        (
            "/** @tw-struct */ interface Empty {}",
            "Empty",
            "an interface",
            "it has no properties".to_string(),
        ),
        (
            "/** @tw-struct */ interface Sealed { seal: never; gone?: undefined; }",
            "Sealed",
            "an interface",
            "none of its properties holds a value".to_string(),
        ),
        (
            "/** @tw-struct */ type Either = { a: number } | { b: string };",
            "Either",
            "an interface",
            "it is a union or an intersection of object types, and a struct is one".to_string(),
        ),
        (
            "interface Base { id: string; }
             /** @tw-struct */ type Both = Base & { w: number };",
            "Both",
            "an interface",
            "it is a union or an intersection of object types, and a struct is one".to_string(),
        ),
        (
            "/** @tw-struct */
             type Outcome = { ok: true; value: number } | { ok: false; error: string };",
            "Outcome",
            "an interface",
            "it is a discriminated union, and a struct is one object type".to_string(),
        ),
    ] {
        assert_no_struct(src, name, kind, &why);
    }

    // The parse drops a call signature beside properties, with a warning of
    // its own, so what is left is a dictionary.
    let (text, warnings) =
        warned("/** @tw-struct */ interface Call { name: string; (x: number): void; }");
    assert_eq!(struct_of(&text, "Call"), "struct Call {\n  name: str;\n}");
    assert_eq!(warnings, [""; 0]);
}

#[test]
fn a_struct_that_reaches_itself_is_an_interface() {
    for (src, name, field) in [
        (
            "/** @tw-struct */ interface Node { value: number; next?: Node; }",
            "Node",
            "next",
        ),
        (
            "/** @tw-struct */ interface Tree { children: Tree[]; }",
            "Tree",
            "children",
        ),
        (
            "/** @tw-struct */ interface Pair { both: [number, Pair] | null; }",
            "Pair",
            "both",
        ),
        (
            "/** @tw-struct */ interface Later { then?: Promise<Later>; }",
            "Later",
            "then",
        ),
        (
            "/** @tw-struct */ interface Step { next: (from: Step) => void; }",
            "Step",
            "next",
        ),
        (
            "/** @tw-struct */ interface Make { make: () => Make; }",
            "Make",
            "make",
        ),
        (
            "/** @tw-struct */ interface Leaf { or: Leaf | string; }",
            "Leaf",
            "or",
        ),
        (
            "type Rest = Chain[]; /** @tw-struct */ interface Chain { rest: Rest; }",
            "Chain",
            "rest",
        ),
        (
            "type Choice = Pick | number; /** @tw-struct */ interface Pick { of?: Choice; }",
            "Pick",
            "of",
        ),
        // An alias is read at each use's arguments.
        (
            "type Two<T> = [T, T];
             /** @tw-struct */ interface Twice { a: Two<number>; b: Two<Twice>; }",
            "Twice",
            "b",
        ),
        // What is read inside an alias is read again outside it.
        (
            "type Call<T> = (of: T) => void; type Either = Call<Loop> | number;
             /** @tw-struct */ interface Loop { a: Call<Either>; b: Either; }",
            "Loop",
            "b",
        ),
    ] {
        let why = format!("its `{field}` reaches `{name}` itself, which has no layout");
        assert_no_struct(src, name, "an interface", &why);
    }

    // Through another struct, each is one that does.
    let (text, warnings) = warned(
        "/** @tw-struct */ interface A { b?: B; }
         /** @tw-struct */ interface B { a?: A; }
         /** @tw-struct */ interface Holds { node: Looped; n: number; }
         /** @tw-struct */ interface Looped { again: Looped[]; }
         declare function f(a: A, h: Holds): void;",
    );
    let reaches = |name: &str, field: &str| {
        format!(
            "`{name}`: `@tw-struct` leaves it an interface, as its `{field}` reaches `{name}` \
             itself, which has no layout"
        )
    };
    assert_eq!(
        warnings,
        [
            reaches("A", "b"),
            reaches("B", "a"),
            reaches("Looped", "again")
        ]
    );
    // What holds one that is an interface after all holds a reference.
    assert_eq!(
        struct_of(&text, "Holds"),
        "struct Holds {\n  node: Looped;\n  n: f64;\n}"
    );
    assert_lines(
        &text,
        &["interface A {", "interface B {", "interface Looped {"],
    );

    // An argument of a class or an interface is never laid out.
    let (text, warnings) = warned(
        "interface Cell<T> { get(): T; }
         /** @tw-struct */
         interface Linked { next: Cell<Linked> | null; all: Map<string, Linked>; }
         declare function head(): Linked;",
    );
    assert_eq!(
        struct_of(&text, "Linked"),
        "struct Linked {\n  next: Cell<Linked>!;\n  all: Map<Str, Linked>;\n}"
    );
    assert_eq!(warnings, [""; 0]);
    let (text, warnings) = warned(
        "interface Cell<T> { get(): T; }
         type Held<T> = Cell<T[]>;
         /** @tw-struct */ interface Linked { next: Held<Linked>; }",
    );
    assert_eq!(
        struct_of(&text, "Linked"),
        "struct Linked {\n  next: Cell<Arr<Linked>>;\n}"
    );
    assert_eq!(warnings, [""; 0]);
}

#[test]
fn what_another_declaration_extends_is_a_struct_only_under_a_struct() {
    // A struct's fields are its parents' and its own.
    let (text, warnings) = warned(
        "/** @tw-struct */ interface Point { x: number; y: number; }
         /** @tw-struct */ interface Point3 extends Point { z: number; }
         declare function lift(p: Point): Point3;",
    );
    assert_eq!(
        struct_of(&text, "Point"),
        "struct Point {\n  x: f64;\n  y: f64;\n}"
    );
    assert_eq!(
        struct_of(&text, "Point3"),
        "struct Point3 {\n  x: f64;\n  y: f64;\n  z: f64;\n}"
    );
    assert_eq!(warnings, [""; 0]);

    // An interface of the IR extends no struct.
    let extended = |by: &str| format!("`{by}` extends it, and is no struct");
    assert_no_struct(
        "/** @tw-struct */ interface Point { x: number; }
         interface Point3 extends Point { z: number; }",
        "Point",
        "an interface",
        &extended("Point3"),
    );
    assert_no_struct(
        "/** @tw-struct */ interface Point { x: number; }
         type Named = Point & { name: string };",
        "Point",
        "an interface",
        &extended("Named"),
    );
    assert_no_struct(
        "/** @tw-struct */ interface Point { x: number; }
         declare class Dot implements Point { x: number; }
         interface Dot extends Point {}",
        "Point",
        "an interface",
        &extended("Dot"),
    );

    // One that is no struct after all leaves what it extends none.
    let (text, warnings) = warned(
        "/** @tw-struct */ interface Base { id: string; }
         /** @tw-struct */ interface Mid extends Base { m: number; }
         /** @tw-struct */ interface Api extends Mid { call(): void; }
         /** @tw-struct */ interface Root { r: number; }
         /** @tw-struct */ interface Looped extends Root { again: Looped[]; }",
    );
    let left =
        |name: &str, why: &str| format!("`{name}`: `@tw-struct` leaves it an interface, as {why}");
    assert_eq!(
        warnings,
        [
            left("Base", &extended("Mid")),
            left("Mid", &extended("Api")),
            left(
                "Api",
                "its `call` is a method, and a struct has properties alone"
            ),
            left("Root", &extended("Looped")),
            left(
                "Looped",
                "its `again` reaches `Looped` itself, which has no layout"
            ),
        ]
    );
    assert_no_line(&text, "struct ");
}

#[test]
fn a_struct_is_passed_as_it_is() {
    let src = "/** @tw-struct */
         interface Init { kind: \"fast\"; signal?: AbortSignal; }
         declare class AbortSignal { static any(signals: AbortSignal[]): AbortSignal; }
         declare class AbortController { constructor(); readonly signal: AbortSignal; abort(): void; }
         declare function load(init: Init): Promise<void>;
         declare function pick<T extends Init>(from: T): T;
         declare class Holder<T extends Init = Init> { get(): T; }";
    let (text, warnings) = warned(src);
    assert_lines(
        &text,
        &[
            // The call fills none of its fields, and takes no `signal` of it.
            "load(init: Init): future<unit>;",
            // It has no subtypes to bound a parameter by.
            "pick<T>(from: T): T throws;",
            "class Holder<T = Init> {",
        ],
    );
    assert_no_line(&text, "@js(args");
    assert_eq!(
        warnings,
        [
            "`load`: `init` is a struct, which is passed as it is, so the call isn't \
             cancellable through its `signal`",
            "`pick.T extends Init`: only a class, interface or enum bounds a type parameter, \
             so it is unbounded",
            "`Holder.T extends Init`: only a class, interface or enum bounds a type parameter, \
             so it is unbounded",
        ]
    );
    // The dictionary it is untagged is filled, and cancels.
    let plain = ir(&src.replace("@tw-struct", ""));
    assert!(
        plain.contains("@js(args = (init? { kind = \"fast\", signal ="),
        "{plain}"
    );
}

#[test]
fn a_struct_tag_is_a_declarations() {
    let (text, warnings) = warned(
        "/** @tw-struct */
         interface Point {
           /** @tw-struct */
           x: number;
           /**
            * Its height.
            * @tw-feature tall
            */
           y: number;
         }
         declare class Canvas {
           /** @tw-struct */
           draw(p: Point): void;
         }",
    );
    assert_eq!(
        struct_of(&text, "Point"),
        "struct Point {\n  x: f64;\n  /// Its height.\n  @feature(\"tall\")\n  y: f64;\n}"
    );
    assert_eq!(
        warnings,
        [
            "`Point.x`: `@tw-struct` is a declaration's, and states nothing of a member",
            "`Canvas.draw`: `@tw-struct` is a declaration's, and states nothing of a member",
        ]
    );
    assert_no_line(&text, "@tw-struct");
}

#[test]
fn a_property_that_holds_no_value_is_no_field() {
    let (text, warnings) = warned(
        "/** @tw-struct */
         interface Sealed { a: number; seal: never; gone?: undefined; }
         declare function f(s: Sealed): void;",
    );
    assert_eq!(struct_of(&text, "Sealed"), "struct Sealed {\n  a: f64;\n}");
    assert_eq!(
        warnings,
        [
            "`Sealed.seal: never` holds no value, so it is not lowered",
            "`Sealed.gone: undefined` holds no value, so it is not lowered",
        ]
    );
}

#[test]
fn a_union_a_struct_holds_is_read_with_it() {
    let (_, warnings) = warned(
        "interface A { a: number; }
         interface B { b: number; }
         /** @tw-struct */
         interface Holds { either: A | B; }
         declare function take(h: Holds): void;
         declare function give(): Holds[];
         declare function either(): Holds | A;",
    );
    assert_eq!(
        warnings,
        [
            "`give()`: the result reads `A | B`, whose arms `A` and `B` can't be told apart (an \
             object): each reads as `A`",
            "`either()`: the result reads `Holds | A`, whose arms `Holds` and `A` can't be told \
             apart (an object): each reads as `Holds`",
            "`either()`: the result reads `A | B`, whose arms `A` and `B` can't be told apart (an \
             object): each reads as `A`",
        ]
    );
}

/// A `with` lib's struct is a struct to what names it: no bound, no
/// parent, and an object like any other to a union.
#[test]
fn a_with_libs_struct_is_a_struct() {
    let decls = "/** @tw-struct */ interface Point { x: number; y: number; }
declare class Canvas { draw(p: Point): void; }
";
    let (module, gctx) = crate::parse_source(decls, None).unwrap();
    let opts = Options {
        lib: Some(LibOptions {
            name: "l".to_string(),
            roots: ["Canvas", "Point"].map(String::from).to_vec(),
        }),
        ..Options::default()
    };
    let lib = lower_with(&module, &gctx, &opts);
    ts_gen_abi::validate::validate(&lib.ir).unwrap();
    assert_lines(&printed(&lib), &["struct Point {"]);
    // Outside the roots it is declared as any type a root names is.
    let canvas = Options {
        lib: Some(LibOptions {
            name: "l".to_string(),
            roots: vec!["Canvas".to_string()],
        }),
        ..Options::default()
    };
    let alone = lower_with(&module, &gctx, &canvas);
    assert_lines(&printed(&alone), &["interface Point {}"]);
    assert_eq!(alone.diagnostics, [""; 0]);
    let uses = "declare function at(p: Point): Point[];
declare function pick<T extends Point>(p: T): T;
declare function either(p: Point | string): void;
interface Point3 extends Point { z: number; }
";
    let (module, gctx) = crate::parse_source(uses, None).unwrap();
    let opts = Options {
        with: vec![lib.ir],
        ..Options::default()
    };
    let lowered = lower_with(&module, &gctx, &opts);
    let checks = ts_gen_abi::validate::Options {
        libs: &opts.with,
        ..Default::default()
    };
    ts_gen_abi::validate::validate_with(&lowered.ir, checks).unwrap();
    assert_lines(
        &ts_gen_abi::text::print(&lowered.ir),
        &[
            "at(p: Point): arr<Point> throws;",
            "pick<T>(p: T): T throws;",
            "interface Point3 {",
            "  Point(Point);",
        ],
    );
    assert_eq!(
        lowered.diagnostics,
        [
            "`pick.T extends Point`: only a class, interface or enum bounds a type parameter, so it is unbounded",
            "`extends Point`: a lib declares it a struct, which nothing extends, so it is left out",
            "`Point3`: its parent `Point` isn't an interface of the input, so `new()` builds the empty object and requires nothing",
        ]
    );
}

/// `src` lowers every `@tw-struct` declaration of `structs` to that
/// struct, with `lines`, and warns of `own` beyond what it warns of
/// without its tags.
#[track_caller]
fn assert_structs(src: &str, structs: &[&str], lines: &[&str], own: &[String]) {
    let (text, warnings) = warned(src);
    for s in structs {
        let name = s.split(' ').nth(1).unwrap();
        assert_eq!(struct_of(&text, name), *s, "\n{text}");
    }
    assert_lines(&text, lines);
    let (_, expected) = warned(&src.replace("@tw-struct", ""));
    let found: Vec<&String> = (warnings.iter())
        .filter(|w| !expected.contains(w))
        .collect();
    assert_eq!(found, own.iter().collect::<Vec<_>>(), "\n{text}");
}

/// The warning of a signature whose `k` is bounded by the keys of the
/// struct `of`.
fn keys_a_struct(at: &str, k: &str, of: &str) -> String {
    format!(
        "`{at}`: `{k} extends keyof {of}` keys the struct `{of}`, which is no map, so it is \
         read with `{k}` erased"
    )
}

/// What the source keys or indexes is the struct its shape makes it: the
/// IR states no lookup into one, so a key of it is erased and a lookup is
/// what the parse evaluates it to, or `Any`.
#[test]
fn a_struct_the_source_keys_or_indexes_is_a_struct() {
    let s = "declare class A {}
         /** @tw-struct */ interface S { p: A; q: number; }
         interface M { p: A; q: number; }";
    let it = "struct S {\n  p: A;\n  q: f64;\n}";
    let store = "declare class Store<T extends Record<string, unknown>> {
           get<K extends keyof T>(key: K): T[K];
         }";
    let indexes = |at: &str| {
        format!("`{at}`: `S[K]` indexes the struct `S`, which is no map, so it reads as `Any`")
    };
    for (uses, lines, own) in [
        // The key reads as a string, and the lookup as each field it reads.
        (
            "declare function key<K extends keyof S>(k: K): S[K];".to_string(),
            &["key(k: str): KeyResult throws;", "enum KeyResult {"][..],
            vec![keys_a_struct("key", "K", "S")],
        ),
        (
            "declare function key<K extends keyof S>(k: K): S[K];
             declare function all(): S;"
                .to_string(),
            &["key(k: str): KeyResult throws;", "all(): S throws;"][..],
            vec![keys_a_struct("key", "K", "S")],
        ),
        (
            "interface Uses { on<K extends keyof S>(k: K): void; }
             declare function uses(): Uses;"
                .to_string(),
            &["  on(k: str) throws;"][..],
            vec![keys_a_struct("Uses.on", "K", "S")],
        ),
        // What the parse evaluates whole loses nothing.
        (
            "declare function key(k: keyof S): void;".to_string(),
            &["key(k: KeyK) throws;", "  @js(\"p\") P;", "  @js(\"q\") Q;"][..],
            vec![],
        ),
        (
            "declare function at(): S[\"p\"];".to_string(),
            &["at(): A throws;"][..],
            vec![],
        ),
        (
            "declare function copy(x: { [K in keyof S]: S[K] }): void;".to_string(),
            &["copy(x: S) throws;"][..],
            vec![],
        ),
        // A lookup by another map's key, and one at the head of a chain.
        (
            "declare function at<K extends keyof M>(k: K): S[K];".to_string(),
            &["at<K in keyof M>(k: K): Any throws;"][..],
            vec![indexes("at")],
        ),
        (
            "declare function deep<K extends keyof M>(k: K): S[K][\"z\"];".to_string(),
            &["deep<K in keyof M>(k: K): Any throws;"][..],
            vec![indexes("deep")],
        ),
        // An argument at a parameter that is keyed is the struct.
        (
            format!("{store}\ndeclare const s: Store<S>;"),
            &[
                "  get<K in keyof T>(key: K): T[K] = Any throws;",
                "get s(): Store<S>;",
            ][..],
            vec![],
        ),
        (
            "declare class Store<T> { get<K extends keyof T>(key: K): T[K]; all(): T; }
             declare const s: Store<S>;"
                .to_string(),
            &["get s(): Store<S>;"][..],
            vec![],
        ),
        (
            "declare class Store<T = S> { keys(): (keyof T)[]; }
             declare const s: Store;"
                .to_string(),
            &["class Store<T = S> {", "get s(): Store<S>;"][..],
            vec![],
        ),
        (
            "interface Keyed<X> { at<K extends keyof X>(key: K): X[K]; }
             declare class Held<T> { keyed: Keyed<T>; }
             declare const h: Held<S>;"
                .to_string(),
            &["get h(): Held<S>;"][..],
            vec![],
        ),
    ] {
        assert_structs(&format!("{s}\n{uses}"), &[it], lines, &own);
    }
    assert_structs(
        "declare namespace Geo { /** @tw-struct */ interface Rect { min: number; } }
         declare function key<K extends keyof Geo.Rect>(k: K): Geo.Rect[K];",
        &[],
        &["  struct Rect {", "key(k: str): f64 throws;"],
        &[keys_a_struct("key", "K", "Geo.Rect")],
    );

    // What extends it, and what it extends, are the structs they were.
    assert_structs(
        "/** @tw-struct */ interface Base { id: string; }
         /** @tw-struct */ interface Mid extends Base { m: number; }
         /** @tw-struct */ interface Leaf extends Mid { l: number; }
         declare function key<K extends keyof Mid>(k: K): Mid[K];
         declare function leaf(): Leaf;",
        &[
            "struct Base {\n  id: str;\n}",
            "struct Mid {\n  id: str;\n  m: f64;\n}",
            "struct Leaf {\n  id: str;\n  m: f64;\n  l: f64;\n}",
        ],
        &["key(k: str): KeyResult throws;"],
        &[keys_a_struct("key", "K", "Mid")],
    );

    // An argument a generic reads as a value, and a utility type's.
    assert_structs(
        &format!(
            "{s}
             interface Box<T> {{ value: T; }}
             declare function boxed(): Box<S>;
             declare function part(x: Partial<S>): Pick<S, \"p\">;"
        ),
        &[it],
        &["boxed(): Box<S> throws;"],
        &[],
    );
}

/// A declaration is the struct it is whatever is declared after it: a
/// `@throws` that names it, a key of it and a lookup into it retype
/// nothing declared before them.
#[test]
fn what_names_a_struct_leaves_it_and_its_uses_as_they_were() {
    let first = "/** @tw-struct */ interface Point { x: number; }
         declare function at(): Point;";
    let (alone, warnings) = warned(first);
    let point = "struct Point {\n  x: f64;\n}";
    assert_eq!(struct_of(&alone, "Point"), point);
    assert_lines(&alone, &["at(): Point throws;"]);
    assert_eq!(warnings, [""; 0]);
    for (added, lines, own) in [
        (
            "/** @throws {Point} */ declare function later(): void;",
            &["later() throws ErrorErr;"][..],
            "`@throws {Point}`: it is a struct, which has no `instance` test, so it is left out"
                .to_string(),
        ),
        (
            "declare function read<K extends keyof Point>(key: K): Point[K];",
            &["read(key: str): f64 throws;"][..],
            keys_a_struct("read", "K", "Point"),
        ),
    ] {
        let (text, warnings) = warned(&format!("{first}\n{added}"));
        assert_eq!(struct_of(&text, "Point"), point, "\n{text}");
        assert_lines(&text, &["at(): Point throws;"]);
        assert_lines(&text, lines);
        assert_eq!(warnings, [own]);
        // Each line of the first is a line of the whole.
        let kept: Vec<&str> = alone.lines().filter(|l| !l.is_empty()).collect();
        assert_lines(&text, &kept);
    }
}

/// To reach, a struct that is keyed is the interface it would be: what
/// it extends and what its fields name are what they are untagged.
#[test]
fn a_keyed_struct_reaches_what_its_interface_would() {
    let maps = |text: &str| -> Vec<String> {
        let stated = text.lines().filter(|l| l.contains("type interface "));
        stated.map(|l| l.trim().to_string()).collect()
    };
    for src in [
        "interface Base { a: number; }
         /** @tw-struct */ interface S extends Base { d: number; }
         declare function key<K extends keyof S>(k: K): S[K];",
        "interface Inner { n: number; }
         /** @tw-struct */ interface S { inner: Inner; d: number; }
         declare function key<K extends keyof S>(k: K): S[K];
         declare function inner<K extends keyof Inner>(k: K): Inner[K];",
        "interface M { a: number; }
         /** @tw-struct */ interface S { k: keyof M; d: number; }
         declare function key<K extends keyof S>(k: K): S[K];",
        "interface Other { o: number; }
         /** @tw-struct */ interface S { d: number; }
         declare class Store<T> { get<K extends keyof T>(key: K): T[K]; }
         declare const s: Store<S>;
         declare const o: Store<Other>;",
    ] {
        let text = ir(src);
        let untagged = ir(&src.replace("@tw-struct", ""));
        assert_lines(&text, &["struct S {"]);
        assert_no_line(&text, "interface S ");
        let mut plain = maps(&untagged);
        let own = |l: &String| l.starts_with("type interface S ");
        assert!(plain.iter().any(own), "{untagged}");
        plain.retain(|l| !own(l));
        assert_eq!(maps(&text), plain, "\n{text}");
    }
}

/// To reach a struct is the interface it would be, but never a `type
/// interface` itself: what its fields name are values.
#[test]
fn a_struct_and_what_its_fields_name_are_values() {
    let src = "declare class A {}
         interface I { a: number; }
         interface Parent { i: I; }
         interface Inner { n: number; }
         /** @tw-struct */ interface S extends Parent { p: A; all: Inner[]; }
         /** @tw-struct */ interface Unused { p: A; }
         declare function i<K extends keyof I>(k: K): I[K];
         declare function parent<K extends keyof Parent>(k: K): Parent[K];
         declare function inner<K extends keyof Inner>(k: K): Inner[K];";
    let (text, warnings) = warned(src);
    assert_eq!(
        struct_of(&text, "S"),
        "struct S {\n  i: I;\n  p: A;\n  all: arr<Inner>;\n}"
    );
    // One nothing names is a struct still.
    assert_eq!(struct_of(&text, "Unused"), "struct Unused {\n  p: A;\n}");
    assert_lines(
        &text,
        &["interface I {", "interface Parent {", "interface Inner {"],
    );
    assert_no_line(&text, "type interface");
    assert_eq!(warnings, [""; 0]);
    // As under the interface it is untagged, whose properties are values.
    assert_no_line(&ir(&src.replace("@tw-struct", "")), "type interface");

    // It is reached as that interface is: what its properties key is a
    // map where something reached names the struct.
    let keys = "interface M { a: number; b: string; }
         /** @tw-struct */ interface Keys { k: keyof M; v: M[\"a\"]; }";
    assert_lines(&ir(keys), &["interface M {", "struct Keys {"]);
    let reached = format!("{keys}\ndeclare function f(): Keys;");
    assert_lines(&ir(&reached), &["type interface M {", "struct Keys {"]);
    let untagged = ir(&reached.replace("@tw-struct", ""));
    assert_lines(&untagged, &["type interface M {", "interface Keys {"]);
}

/// `--root`, `--no-type-interfaces` and a lib's roots keep an interface
/// whole, and a struct the source keys is a struct under each.
#[test]
fn a_keyed_struct_is_a_struct_whatever_keeps_an_interface_whole() {
    let src = "declare class A {}
         /** @tw-struct */ interface S { p: A; }
         /** @tw-struct */ interface V { p: A; }
         interface M { a: number; }
         declare function key<K extends keyof S>(k: K): S[K];
         declare function m<K extends keyof M>(k: K): M[K];
         declare function v(): V;";
    let keyed = keys_a_struct("key", "K", "S");
    let lowered = |opts: &Options| {
        let (module, gctx) = crate::parse_source(src, None).unwrap();
        let lowered = lower_with(&module, &gctx, opts);
        (printed(&lowered), lowered.diagnostics)
    };
    let (text, warnings) = lowered(&Options::default());
    assert_lines(&text, &["struct S {", "struct V {", "type interface M {"]);
    assert_eq!(warnings, [keyed.clone()]);

    let none = Options {
        type_interfaces: false,
        ..Default::default()
    };
    let (text, warnings) = lowered(&none);
    assert_lines(&text, &["struct S {", "struct V {", "interface M {"]);
    assert_no_line(&text, "type interface");
    assert_eq!(warnings, [keyed.clone()]);

    // A struct named a root is the struct it was.
    let roots = Options {
        roots: ["S", "V"].map(String::from).to_vec(),
        ..Default::default()
    };
    let (text, warnings) = lowered(&roots);
    assert_lines(&text, &["struct S {", "struct V {", "type interface M {"]);
    assert_eq!(warnings, [keyed]);

    // A lib states no key.
    let lib = Options {
        lib: Some(LibOptions {
            name: "l".to_string(),
            roots: ["S", "V", "M", "key", "m", "v"].map(String::from).to_vec(),
        }),
        ..Options::default()
    };
    let (text, warnings) = lowered(&lib);
    assert_lines(&text, &["struct S {", "struct V {", "interface M {"]);
    assert_eq!(warnings, [""; 0]);
}

/// What is thrown is told from another error by an `instance` test, and
/// caught as the object it is: a struct has neither, so it is no arm of
/// what a `@throws` names, and is the struct it was.
#[test]
fn a_struct_is_no_arm_of_a_throws() {
    let left = |name: &str| {
        format!(
            "`@throws {{{name}}}`: it is a struct, which has no `instance` test, so it is left out"
        )
    };
    let s = "declare class A {}
         /** @tw-struct */ interface S { p: A; }";
    let it = "struct S {\n  p: A;\n}";
    for (uses, lines) in [
        (
            "/** @throws {S} */ declare function f(): A;",
            &["f(): A throws ErrorErr;"][..],
        ),
        (
            "declare class C { /** @throws {S} */ m(): void; }",
            &["  m() throws ErrorErr;"][..],
        ),
        (
            "declare class C { /** @throws {S} */ static m(): void; }",
            &["  static m() throws ErrorErr;"][..],
        ),
        (
            "declare class C { /** @throws {S} */ readonly g: number; }",
            &["  get g(): f64 throws ErrorErr;"][..],
        ),
        (
            "declare class C { /** @throws {S} */ constructor(); }",
            &["  new() throws ErrorErr;"][..],
        ),
        (
            "interface I { /** @throws {S} */ m(): void; }",
            &["  m() throws ErrorErr;"][..],
        ),
        // A promise's rejection.
        (
            "/** @throws {S} */ declare function f(): Promise<A>;",
            &["f(): future<A, ErrorErr>;"][..],
        ),
        // The other arms are the enum's.
        (
            "/** @throws {RangeError | S} */ declare function f(): void;",
            &[
                "f() throws RangeErr;",
                "  @js(instance = RangeError) RangeError(Str);",
            ][..],
        ),
        (
            "declare class Refused extends Error {}
             /** @throws {Refused | S} */ declare function f(): Promise<void>;",
            &[
                "f(): future<unit, RefusedErr>;",
                "  @js(instance = Refused) Refused(Str);",
            ][..],
        ),
        // Through an alias of it.
        (
            "type Al = S; /** @throws {Al} */ declare function f(): void;",
            &["f() throws ErrorErr;"][..],
        ),
        (
            "/** @throws {S} */ declare const v: number;",
            &["get v(): f64 throws ErrorErr;"][..],
        ),
        // A value of it besides is the copy it was.
        (
            "/** @throws {S} */ declare function f(s: S): S[];",
            &["f(s: S): arr<S> throws ErrorErr;"][..],
        ),
    ] {
        let (text, warnings) = warned(&format!("{s}\n{uses}"));
        assert_eq!(struct_of(&text, "S"), it, "\n{text}");
        assert_lines(&text, lines);
        assert_no_line(&text, "instance = S");
        assert_eq!(warnings, [left("S")], "\n{text}");
    }
    let (text, warnings) = warned(
        "declare namespace Geo { /** @tw-struct */ interface Rect { min: number; } }
         /** @throws {Geo.Rect} */ declare function f(): void;",
    );
    assert_lines(&text, &["  struct Rect {", "f() throws ErrorErr;"]);
    assert_eq!(warnings, [left("Geo.Rect")]);
    // By its path from the top, where it is thrown beside it.
    let (text, warnings) = warned(
        "declare namespace Geo {
           /** @tw-struct */ interface Rect { min: number; }
           /** @throws {Rect} */ function f(): void;
         }",
    );
    assert_lines(&text, &["  struct Rect {", "  f() throws ErrorErr;"]);
    assert_eq!(warnings, [left("Geo.Rect")]);
    // Untagged it is the interface an `instance` test names.
    let (text, _) = warned(
        &format!("{s}\n/** @throws {{S}} */ declare function f(): A;").replace("@tw-struct", ""),
    );
    assert_lines(
        &text,
        &["f(): A throws SErr;", "  @js(instance = S) S(Str);"],
    );

    // What it extends, and what its fields name, are the structs they were.
    let (text, warnings) = warned(
        "/** @tw-struct */ interface Base { id: string; }
         /** @tw-struct */ interface Detail { line: number; }
         /** @tw-struct */ interface Failure extends Base { detail: Detail; }
         /** @throws {Failure} */ declare function f(): void;",
    );
    assert_eq!(warnings, [left("Failure")]);
    assert_eq!(struct_of(&text, "Base"), "struct Base {\n  id: str;\n}");
    assert_eq!(
        struct_of(&text, "Failure"),
        "struct Failure {\n  id: str;\n  detail: Detail;\n}"
    );

    // One that is no struct after all is the arm it is untagged.
    let (text, warnings) = warned(
        "/** @tw-struct */ interface Chain { next: Chain[]; }
         /** @throws {Chain} */ declare function f(): void;",
    );
    assert_lines(
        &text,
        &[
            "f() throws ChainErr;",
            "  @js(instance = Chain) Chain(Str);",
        ],
    );
    assert_eq!(
        warnings,
        [
            "`Chain`: `@tw-struct` leaves it an interface, as its `next` reaches `Chain` itself, \
          which has no layout"
        ]
    );

    // A field's `@throws` is its doc's alone: a copy's field is no read.
    let (text, warnings) = warned(&format!(
        "{s}\n/** @tw-struct */ interface Holds {{ /** @throws {{S}} */ s: S; }}"
    ));
    assert_eq!(struct_of(&text, "S"), it);
    assert_lines(&text, &["struct Holds {", "  s: S;"]);
    assert_eq!(warnings, [""; 0]);
}

/// The IR of `uses`, and what lowering it warns of, against a lib whose
/// `Point` is a struct.
fn against_a_libs_struct(uses: &str) -> (String, Vec<String>) {
    let decls = "/** @tw-struct */ interface Point { x: number; y: number; }\n";
    let (module, gctx) = crate::parse_source(decls, None).unwrap();
    let opts = Options {
        lib: Some(LibOptions {
            name: "l".to_string(),
            roots: vec!["Point".to_string()],
        }),
        ..Options::default()
    };
    let lib = lower_with(&module, &gctx, &opts);
    assert_lines(&printed(&lib), &["struct Point {"]);
    let (module, gctx) = crate::parse_source(uses, None).unwrap();
    let opts = Options {
        with: vec![lib.ir],
        ..Options::default()
    };
    let lowered = lower_with(&module, &gctx, &opts);
    let checks = ts_gen_abi::validate::Options {
        libs: &opts.with,
        ..Default::default()
    };
    let text = ts_gen_abi::text::print(&lowered.ir);
    if let Err(errors) = ts_gen_abi::validate::validate_with(&lowered.ir, checks) {
        let errors: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
        panic!("{}\n{text}", errors.join("\n"));
    }
    (text, lowered.diagnostics)
}

/// A lib's struct stays the struct the lib declares, so a `@throws` of
/// the input names none.
#[test]
fn a_with_libs_struct_is_no_arm_of_a_throws() {
    let (text, warnings) = against_a_libs_struct(
        "/** @throws {Point} */ declare function f(): void;
/** @throws {Point | RangeError} */ declare function g(): Promise<void>;
",
    );
    assert_lines(
        &text,
        &[
            "f() throws ErrorErr;",
            "g(): future<unit, RangeErr>;",
            "enum ErrorErr extends err {}",
        ],
    );
    assert_no_line(&text, "  @js(instance = Point) Point(Str);");
    assert_eq!(
        warnings,
        ["`@throws {Point}`: a lib declares it a struct, which has no `instance` test, so it is left out"]
    );
}

/// Nor is it a map: a lookup of the input into it reads as it does with
/// its key erased, and a type argument is the struct it names.
#[test]
fn a_with_libs_struct_is_keyed_and_indexed_by_nothing() {
    let (text, warnings) = against_a_libs_struct(
        "interface M { x: number; y: number; }
declare function key<K extends keyof Point>(k: K): Point[K];
declare function of(k: keyof Point): Point[\"x\"];
declare function at<K extends keyof M>(k: K): Point[K];
declare function deep<K extends keyof M>(k: K): Point[K][\"z\"];
declare class Bound<T extends Point> { get<K extends keyof T>(key: K): T[K]; }
declare class Store<T extends Record<string, unknown>> { get<K extends keyof T>(key: K): T[K]; }
declare const s: Store<Point>;
",
    );
    assert_lines(
        &text,
        &[
            "key(k: str): Any throws;",
            "of(k: Any): Any throws;",
            "at<K in keyof M>(k: K): Any throws;",
            "deep<K in keyof M>(k: K): Any throws;",
            "class Bound<T> {",
            "  get(key: str): Any throws;",
            "  get<K in keyof T>(key: K): T[K] = Any throws;",
            "get s(): Store<Point>;",
        ],
    );
    assert_eq!(
        warnings,
        [
            "`key`: `K extends keyof Point` keys the struct `Point`, which is no map, so it is read with `K` erased",
            "`key`: `indexed access type` has no IR type and reads as `Any`",
            "`of`: `indexed access type` has no IR type and reads as `Any`",
            "`of.k`: `keyof` has no IR type and reads as `Any`",
            "`at`: `Point[K]` indexes the struct `Point`, which is no map, so it reads as `Any`",
            "`deep`: `Point[K]` indexes the struct `Point`, which is no map, so it reads as `Any`",
            "`Bound.T extends Point`: only a class, interface or enum bounds a type parameter, so it is unbounded",
            "`Bound.get`: `indexed access type` has no IR type and reads as `Any`",
        ]
    );
}

/// The IR states no lookup into a struct through what names it either:
/// the bound of a keyed type parameter, and a key or an index through an
/// alias.
#[test]
fn a_lookup_into_a_struct_reads_as_its_key_erased() {
    let (text, warnings) = warned(
        "declare class A {}
         /** @tw-struct */ interface S { p: A; q: number; }
         interface M { p: A; q: number; }
         type Al = S;
         declare class Bound<T extends S> { get<K extends keyof T>(key: K): T[K]; }
         declare function at<K extends keyof M>(k: K): Al[K];
         declare function deep<K extends keyof M>(k: K): Al[K][\"z\"];
         declare function key<K extends keyof Al>(k: K): Al[K];",
    );
    assert_eq!(struct_of(&text, "S"), "struct S {\n  p: A;\n  q: f64;\n}");
    assert_lines(
        &text,
        &[
            "class Bound<T> {",
            "  get(key: str): Any throws;",
            "at<K in keyof M>(k: K): Any throws;",
            "deep<K in keyof M>(k: K): Any throws;",
            "key(k: str): KeyResult throws;",
        ],
    );
    assert_eq!(
        warnings,
        [
            "`Bound.T extends S`: only a class, interface or enum bounds a type parameter, so it is unbounded",
            "`Bound.get`: `indexed access type` has no IR type and reads as `Any`",
            "`at`: `Al[K]` indexes the struct `Al`, which is no map, so it reads as `Any`",
            "`deep`: `Al[K]` indexes the struct `Al`, which is no map, so it reads as `Any`",
            "`key`: `K extends keyof Al` keys the struct `Al`, which is no map, so it is read with `K` erased",
        ]
    );
}
