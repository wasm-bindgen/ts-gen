use super::{lower, lower_with, Lowered, Options};

fn ir(src: &str) -> String {
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    printed(&lower(&module, &gctx))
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

/// What lowering `src` warns of, providing the interface `provides`.
fn diagnostics(src: &str, provides: &str) -> Vec<String> {
    let (module, mut gctx) = crate::parse_source(src, None).unwrap();
    let opts = super::Options {
        provides: crate::provides::resolve(provides, &module, &mut gctx).unwrap(),
        ..Default::default()
    };
    super::lower_with(&module, &gctx, &opts).diagnostics
}

#[test]
fn a_read_of_arms_the_bridge_cant_tell_apart_warns() {
    let got = diagnostics(
        r#"
interface Cat { name: string; }
interface Dog { bark(): void; }
interface Fish { swim(): void; }
declare class Bird {}
type Pet = Cat | Dog;
type Animal = Bird | Cat | Dog | Fish | string;
type Seen<T> = (value: T) => void;
declare class Zoo {
  // Read: a result, through its `?`, `arr<T>` and `future<T>`, a getter,
  // the arguments of a callback passed to JS and the result of one JS
  // returns.
  pet(): Pet;
  find(name: string): Pet | undefined;
  all(): Promise<Pet[]>;
  readonly star: Pet | null;
  watch(seen: (pet: Pet) => void): void;
  keeper(): (pet: Pet) => Pet;
  // Written: a parameter, a property's setter, beside the getter that
  // reads it, and the result of a callback passed to JS.
  feed(pet: Pet): void;
  choose(pick: () => Pet): void;
  favourite: Pet;
  // Every arm sharing the test is named, and an enum's payloads are read
  // with it.
  animal(): Animal;
  cage(): Pet[] | string;
  // Each use of an alias reads its own arguments, here in a tuple.
  compare(seen: [Seen<Pet>, Seen<Animal>]): void;
  // Told apart: a tuple also by its length, so two of one length aren't.
  guest(): Cat | string;
  pair(): [Cat, Dog] | [Cat, Dog, Fish];
  swap(): [Cat, string] | [string, Cat];
  // An array ahead of a tuple takes the tuple too; behind it, it doesn't.
  list(): string[] | [Cat, Dog];
  rest(): [Cat, Dog] | string[];
}
// An export's parameters are read and its result written. A callback
// it's passed is JS's, so that callback's result is read. The interface
// itself stays an import.
interface Handler {
  admit(pets: Pet[]): Pet;
  release(done: (pet: Pet) => Pet): void;
}
"#,
        "Handler",
    );
    let pet = "reads `Pet`, whose arms `Cat` and `Dog` can't be told apart (an object): each reads as `Cat`";
    let animal = "reads `Animal`, whose arms `Cat`, `Dog` and `Fish` can't be told apart (an object): each reads as `Cat`";
    let want = [
        format!("`Zoo#pet()`: the result {pet}"),
        format!("`Zoo#find(str)`: the result {pet}"),
        format!("`Zoo#all()`: the result {pet}"),
        format!("`Zoo#get:star()`: the result {pet}"),
        format!("`Zoo#watch(fn(Pet))`: parameter `seen` {pet}"),
        format!("`Zoo#keeper()`: the result {pet}"),
        format!("`Zoo#get:favourite()`: the result {pet}"),
        format!("`Zoo#animal()`: the result {animal}"),
        format!("`Zoo#cage()`: the result {pet}"),
        format!("`Zoo#compare((fn(Pet),fn(Animal)))`: parameter `seen` {pet}"),
        format!("`Zoo#compare((fn(Pet),fn(Animal)))`: parameter `seen` {animal}"),
        "`Zoo#swap()`: the result reads `ZooSwapKind`, whose arms `Tuple` and `Tuple2` can't be told apart (an array of 2): each reads as `Tuple`".to_string(),
        "`Zoo#list()`: the result reads `ZooListKind`, whose arms `StrArray` and `Tuple` can't be told apart (an array): each reads as `StrArray`".to_string(),
        format!("`Handler#admit(arr<Pet>)`: the result {pet}"),
        format!("`Handler#release(fn(Pet)->Pet)`: parameter `done` {pet}"),
        format!("`default.admit(arr<Pet>)`: parameter `pets` {pet}"),
        format!("`default.release(fn(Pet)->Pet)`: parameter `done` {pet}"),
    ];
    assert_eq!(got, want);
}
