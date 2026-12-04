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
            "export two(): future<ResponseOrStr>;",
            "export nullable(): future<Response!>;",
            "export optional(): future<Response?>;",
            "export aliased(): future<Response>;",
            "export voidish(): future<unit>;",
            "  two(): future<ResponseOrStr>;",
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
    // and not what the `--provides` file names so: the alias stays as
    // declared.
    assert_lines(
        &text,
        &[
            "export named(): NS.Aw throws;",
            "export inner(): NS.Aw throws;",
            "export mixed(): NS.MixedThing throws;",
            "export each(): future<NS.Thing>;",
            "export imported(): \"mod\".ItemAw throws;",
            "export defaulted(): NS.Default throws;",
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
            "  static mixed(): NS.MixedThing throws;",
            "  static imported(): \"mod\".ItemAw throws;",
            "  each(): future<Thing>;",
        ],
    );
}

#[test]
fn an_alias_over_a_type_level_construct_stays_as_declared() {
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
    // A default is as written too, whether or not the argument is given.
    assert_lines(
        &text,
        &[
            "export typed(): Typed throws;",
            "export picked(): Picked throws;",
            "export keys(): Keys throws;",
            "export top(): Top throws;",
            "export flags(): Flags throws;",
            "export keyList(): KeyList throws;",
            "export val(): ValStr throws;",
            "export tpl(): TplStr throws;",
            "export keyDefault(): KeyDefaultResponse throws;",
            "export topDefault(): TopDefaultResponse throws;",
            "export tplDefault(): TplDefaultResponse throws;",
            "export flagsDefault(): FlagsDefaultResponse throws;",
            "export objectDefault(): ObjectDefaultResponse throws;",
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
fn an_inline_union_parameter_expands() {
    let text = union_ir(
        r#"
type Pair = Blob | string;
declare function inline(x: Blob | number): void;
declare function nullable(x?: Blob | number | null): void;
declare function named(x: Pair): void;
declare function spelled(x: Blob | string): void;
"#,
    );
    assert!(text.contains("\ninline(x: union XKind) throws;"), "{text}");
    assert!(
        text.contains("\nnullable(x: union XKind) throws;"),
        "{text}"
    );
    // Written out, an alias's union is its enum, still expanded.
    assert!(text.contains("\nnamed(x: Pair) throws;"), "{text}");
    assert!(text.contains("\nspelled(x: union Pair) throws;"), "{text}");
}

#[test]
fn a_union_alias_of_primitives_and_classes_is_taken_whole() {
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
    assert!(text.contains("Buffer(buffer);"), "{text}");
}

#[test]
fn a_union_alias_with_any_other_arm_expands() {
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
    assert!(
        text.contains("\ngeneric(x: union Generic) throws;"),
        "{text}"
    );
    assert!(text.contains("\nlisty(x: union Listy) throws;"), "{text}");
    assert!(
        text.contains("\ncallback(x: union Callback) throws;"),
        "{text}"
    );
    assert!(text.contains("\nnested(x: union Nested) throws;"), "{text}");
    assert!(text.contains("\ntagged(x: union Tagged) throws;"), "{text}");
    assert!(text.contains("\nbig(x: union Big) throws;"), "{text}");
}

#[test]
fn a_union_alias_beside_other_arms_is_taken_as_alone() {
    let text = union_ir(
        r#"
declare function expanded(x: Generic | Blob): void;
declare function whole(x: Whole | Other): void;
"#,
    );
    assert!(
        text.contains("\nexpanded(x: union Generic) throws;"),
        "{text}"
    );
    assert!(text.contains("\nexpanded(x: Blob) throws;"), "{text}");
    assert!(text.contains("\nwhole(x: Whole) throws;"), "{text}");
    assert!(text.contains("\nwhole(x: Other) throws;"), "{text}");
}

#[test]
fn a_union_of_arms_the_bridge_cant_tell_apart_expands() {
    let text = union_ir(
        r#"
type Streams = Stream<string> | Stream<number>;
declare function lists(x: Lists): void;
declare function streams(x: Streams): void;
interface Table { [key: string]: string | number; }
"#,
    );
    assert!(text.contains("\nlists(x: union Lists) throws;"), "{text}");
    assert!(
        text.contains("\nstreams(x: union Streams) throws;"),
        "{text}"
    );
    assert!(
        text.contains("setAt(key: str, value: union TableAtKind);"),
        "{text}"
    );
}

#[test]
fn a_setter_is_union_as_a_parameter_is() {
    let text = union_ir(
        r#"
interface Bag { whole: Whole; generic?: Generic | null; lists: Lists; inline: Blob | number; }
"#,
    );
    assert!(text.contains("set whole(value: Whole);"), "{text}");
    assert!(
        text.contains("set generic(value: union Generic!);"),
        "{text}"
    );
    assert!(text.contains("set lists(value: union Lists);"), "{text}");
    assert!(
        text.contains("set inline(value: union BagInlineKind);"),
        "{text}"
    );
}

#[test]
fn an_enum_of_literals_is_never_union() {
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
    assert!(text.contains("@fallback Other(Str);"), "{text}");
}

#[test]
fn an_exports_parameter_is_never_union() {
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

/// A `with` lib's union alias is whole or expanded as one build has it.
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
                "generic(x: union Generic) throws;",
                "beside(x: Whole) throws;",
                "beside(x: Sink) throws;",
                "expanded(x: union Generic) throws;",
                "expanded(x: Blob) throws;",
                "  set whole(value: Whole);",
                "  set generic(value: union Generic);",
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
declare var Filter: { readonly SKIP: 1 };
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
  // Neither is declared, so neither shadows the class.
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
    assert!(text.contains("paint(): Color throws;"), "{text}");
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

#[test]
fn an_alias_is_nothing_to_export() {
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
    assert!(text.contains("export { kept };"), "{text}");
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

/// Each keyed member of `src` as an erasing reading has it (IR.md §13):
/// its key, then the types of its parameters and its result.
fn erased(src: &str) -> Vec<String> {
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let ir = lower(&module, &gctx).ir;
    let keys = ts_gen_abi::key::Keys::with_libs(&ir, &[]);
    let members = keys.members();
    let members = members.iter().filter_map(|k| {
        let m = ts_gen_abi::keyed::erased_member(&keys.symbols, k.member, &k.cx)?;
        let types = m.params.iter().map(|p| &p.ty).chain([&m.result]);
        let types: Vec<String> = types.map(|t| keys.ty(t, &k.cx)).collect();
        Some(format!("{}: {}", k.key, types.join(", ")))
    });
    members.collect()
}

#[test]
fn a_lookup_keeps_the_enum_it_reads_as_erased() {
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
            "  createElement<K in keyof HTMLElementTagNameMap>(tagName: K): HTMLElementTagNameMap[K] throws;",
            "  addEventListener<K in keyof WebSocketEventMap>(type: K, listener: fn(WebSocketEventMap[K]) -> Any) throws;",
        ],
    );
    // No member writes either enum, and each is what its lookup reads as.
    assert_eq!(
        enums(&text),
        ["CreateElementKind", "WebSocketListenerKind"],
        "{text}"
    );
    assert_eq!(
        erased(src),
        [
            "Document#createElement(K): str, CreateElementKind",
            "WebSocket#addEventListener(K,fn(WebSocketEventMap[K])->Any): str, fn(WebSocketListenerKind)->Any, unit",
        ]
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
            "addEventListener<Type in keyof WorkerGlobalScopeEventMap>(type: Type, handler: EventListener<WorkerGlobalScopeEventMap[Type]>) throws;",
            "addEventListener<Type in keyof WorkerGlobalScopeEventMap>(type: Type, handler: EventListenerObject<WorkerGlobalScopeEventMap[Type]>) throws;",
            // The source's alias is declared where it's named.
            "type EventListener<EventType = Event> = fn(EventType);",
        ],
    );
    // The lookup's values are an enum, which each overload reads as. The
    // union of the two overloads, at that enum, is one no reading names.
    assert_eq!(enums(&text), ["HandlerKind"], "{text}");
    assert_eq!(
        erased(src),
        [
            "addEventListener(Type,fn(WorkerGlobalScopeEventMap[Type])): str, fn(HandlerKind), unit",
            "addEventListener(Type,EventListenerObject<WorkerGlobalScopeEventMap[Type]>): str, EventListenerObject<HandlerKind>, unit",
        ]
    );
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
    // An enum that only such an enum names goes with it.
    let nested = "declare class A {} declare class B {} declare class D {}
declare class C { s(p: string): Promise<A>; s(p: string): Promise<(A | B)[] | D>; }";
    let text = ir(nested);
    assert_eq!(enums(&text), [""; 0], "{text}");
    // The same union where the IR writes it.
    let text = ir(&format!(
        "{src}\ndeclare function either(): AutoRagAiSearchResponse | Response;"
    ));
    let [union] = enums(&text)[..] else {
        panic!("{text}");
    };
    assert_lines(&text, &[&format!("either(): {union} throws;")]);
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
            // A union alias is declared as its enum once it's used.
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
            "g(a: NonNullableAOrBCOrNull) throws;",
            "f(a: future<fn(...arr<PromiseRestPartialDA>) -> A>) throws;",
            "enum NonNullableAOrBCOrNull {",
            "interface PromiseRestPartialDA {",
            "  g(a: NonNullableXOrYZOrNull) throws;",
            "    get(): future<PromiseValueStringMsNumber>;",
            "  enum NonNullableXOrYZOrNull {",
            "  interface PromiseValueStringMsNumber {",
            "  g(a: NonNullablePOrQROrNull) throws;",
            "  enum NonNullablePOrQROrNull {",
        ],
    );
}
