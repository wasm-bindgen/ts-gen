use super::lower;

fn ir(src: &str) -> String {
    let (module, gctx) = crate::parse_source(src, None).unwrap();
    let lowered = lower(&module, &gctx);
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
