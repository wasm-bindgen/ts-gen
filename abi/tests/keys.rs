//! Golden keys and protocol names, from IR.md §3, §5, §6, §13, §17–§20.

use ts_gen_abi::ir::*;
use ts_gen_abi::key::{import_module, Declared, Keys, Owner, Role};
use ts_gen_abi::protocol::{self, Import};
use ts_gen_abi::resolve::{Context, TypeDecl};
use ts_gen_abi::text;

const SRC: &str = r#"ir 1;
class Request {
  get url(): str;
}
class Response extends Body {
  new(body: str);
  get status(): u16;
}
class Headers {
  new();
  get(name: str): str?;
  set(name: str, value: str);
  static from(init: arr<(str, str)>): Headers;
}
class Map<K, V> {
  get(key: K): V?;
  set(key: K, value: V);
}
class Array<T> {
  map<U>(f: fn(T) -> U): arr<U>;
}
class Cache {
  put(request: Request, response: Response): future<unit>;
}
class KVNamespace {
  @js(args = (key, "text"))
  getText(key: str): future<str?>;
}
interface RequestInit {
  @js(object) new();
  set signal(value: AbortSignal);
  @js(args = (null)) set signalWithNull();
}
class Buffer {
  static concat(list: Buffer): Buffer;
}
foo();
namespace foo {
  baz();
  get value(): u53;
}
get version(): str;
fetch(input: Request, init: RequestInit?): future<Response, FetchError>;
module "cloudflare:workers" {
  class DurableObject {
    new(ctx: DurableObjectState, env: Env);
    get ctx(): DurableObjectState;
  }
  class Hidden {
    static make(): Hidden;
    new();
    read(): u8;
  }
  export { DurableObject, DurableObject as default };
}
module "node:buffer" {
  class Buffer {
    static concat(list: Buffer): Buffer;
    static global(list: "tw:none".Missing): Buffer;
  }
  export { Buffer };
}
class Uses {
  f(a: "node:buffer".Buffer, b: Buffer, c: "cloudflare:workers".DurableObject);
}
namespace outer {
  class Inner {}
  namespace deeper {
    g(a: Inner, b: outer.Inner, c: Request);
  }
}
export namespace default {
  fetch(request: Request, env: Env, ctx: ExecutionContext): future<Response>;
}
export version(): str;
export class Counter extends DurableObject {
  new(ctx: DurableObjectState, env: Env);
  increment(by: u32): future<u32>;
  get count(): u32;
  static create(): Counter;
}
"#;

fn ir() -> Ir {
    text::parse(SRC).unwrap()
}

#[test]
fn member_keys() {
    let ir = ir();
    let keys = Keys::new(&ir);
    let got: Vec<(String, String)> = keys
        .members()
        .into_iter()
        .map(|k| {
            let role = match k.role {
                Role::Import(m) => m,
                Role::Export => "export".into(),
            };
            (role, k.key)
        })
        .collect();
    let g = protocol::GLOBAL;
    let cf = "cloudflare:workers";
    let nb = "node:buffer";
    let want: Vec<(&str, &str)> = vec![
        (g, "Request#get:url()"),
        (g, "Response.new(str)"),
        (g, "Response#get:status()"),
        (g, "Headers.new()"),
        (g, "Headers#get(str)"),
        (g, "Headers#set(str,str)"),
        (g, "Headers.from(arr<(str,str)>)"),
        (g, "Map#get(K)"),
        (g, "Map#set(K,V)"),
        (g, "Array#map(fn(T)->U)"),
        (g, "Cache#put(Request,Response)"),
        (g, "KVNamespace#getText(str)"),
        (g, "RequestInit.new()"),
        (g, "RequestInit#set:signal(AbortSignal)"),
        (g, "RequestInit#set:signalWithNull()"),
        (g, "Buffer.concat(Buffer)"),
        (g, "foo()"),
        (g, "foo.baz()"),
        (g, "foo.get:value()"),
        (g, "get:version()"),
        (g, "fetch(Request,RequestInit?)"),
        (cf, "DurableObject.new(DurableObjectState,Env)"),
        (cf, "DurableObject#get:ctx()"),
        (cf, "Hidden#read()"),
        (nb, "Buffer.concat(\"node:buffer\".Buffer)"),
        (nb, "Buffer.global(\"tw:none\".Missing)"),
        (
            g,
            "Uses#f(\"node:buffer\".Buffer,Buffer,\"cloudflare:workers\".DurableObject)",
        ),
        (g, "outer.deeper.g(outer.Inner,outer.Inner,Request)"),
        ("export", "default.fetch(Request,Env,ExecutionContext)"),
        ("export", "version()"),
        ("export", "Counter.new(DurableObjectState,Env)"),
        ("export", "Counter#increment(u32)"),
        ("export", "Counter#get:count()"),
        ("export", "Counter.create()"),
    ];
    let want: Vec<(String, String)> = want
        .into_iter()
        .map(|(a, b)| (a.into(), b.into()))
        .collect();
    assert_eq!(got, want);
}

#[test]
fn object_constructor_keys() {
    let src = r#"ir 1;
interface Keep {
  @js(object = { a = a, b = b })
  new(a: str, b: str?);
  get a(): str;
  get b(): str?;
}
interface Disc {
  @js(object = { kind = "a", id = id })
  new a(id: str);
  @js(object = { kind = "b" })
  new b();
  get kind(): str;
  get id(): str?;
}
"#;
    let ctors = |ir: &Ir| -> Vec<String> {
        let members = Keys::new(ir).members().into_iter();
        let ctors = members.filter(|k| matches!(k.member.kind, MemberKind::New(_)));
        ctors.map(|k| k.key).collect()
    };
    let mut ir = text::parse(src).unwrap();
    let want = ["Keep.new(str,str?)", "Disc.new:a(str)", "Disc.new:b()"];
    assert_eq!(ctors(&ir), want);
    // The fill is JS ABI only (§1): without `@js`, the same imports.
    for d in &mut ir.items {
        let Decl::Class(c) = d else { panic!() };
        for m in &mut c.members {
            m.meta.attrs.js.clear();
        }
    }
    assert_eq!(ctors(&ir), want);
    // An object constructor needs no JS value of its declaration (§5).
    let hidden = text::parse(
        "ir 1;\nmodule \"m\" { interface H { @js(object = { a = a }) new(a: u8); get a(): u8; } }",
    )
    .unwrap();
    assert_eq!(ctors(&hidden), ["H.new(u8)"]);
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

#[test]
fn mono_keys_put_class_arguments_first() {
    let ir = ir();
    let keys = Keys::new(&ir);
    let map = class(&ir, "Map");
    let cx = Context::default().with_tparams(&map.tparams);
    assert_eq!(
        keys.member(
            &["Map"],
            true,
            &map.members[0],
            &[Type::StrBox, Type::Scalar(Scalar::F64)],
            &cx
        )
        .as_deref(),
        Some("Map#get<Str,f64>(K)")
    );
    let array = class(&ir, "Array");
    let m = &array.members[0];
    let cx = Context::default()
        .with_tparams(&array.tparams)
        .with_tparams(&m.tparams);
    assert_eq!(
        keys.member(
            &["Array"],
            true,
            m,
            &[Type::Scalar(Scalar::F64), Type::StrBox],
            &cx
        )
        .as_deref(),
        Some("Array#map<f64,Str>(fn(T)->U)")
    );
}

fn canon(src: &str) -> String {
    let ir = text::parse(&format!("ir 1;\nf(a: {src});\n{}", "class Buffer {}")).unwrap();
    let Decl::Member(m) = &ir.items[0] else {
        panic!()
    };
    Keys::new(&ir).ty(&m.params[0].ty, &Context::default())
}

/// An alias of a function type with a result keeps its parentheses under
/// an empty, as the type written out does.
#[test]
fn aliased_fn_keeps_its_parens() {
    let ir = text::parse("ir 1;\ntype F = fn() -> u8;\na(x: F?, y: F!, z: F?!);").unwrap();
    let Decl::Member(m) = &ir.items[1] else {
        panic!()
    };
    let keys = Keys::new(&ir);
    let got: Vec<String> = m
        .params
        .iter()
        .map(|p| keys.ty(&p.ty, &Context::default()))
        .collect();
    assert_eq!(got, ["(fn()->u8)?", "(fn()->u8)!", "(fn()->u8)?!"]);
}

/// A result that is an alias of a function type keeps the parentheses
/// that the type written out has before `throws`, so the spelling reads
/// back as the type.
#[test]
fn an_aliased_fn_result_keeps_its_parens_before_throws() {
    let ir = text::parse(
        "ir 1;\ntype A1 = fn();\ntype Rec = fn() -> Rec throws;\ntype U = u8 | fn();\n\
         a(x: fn() -> A1 throws, y: fn() -> (fn()) throws, z: fn() -> A1, w: Rec, \
         u: fn() -> U throws, v: fn() -> (u8 | fn()) throws, r: fn() -> Rec throws);",
    )
    .unwrap();
    let Decl::Member(m) = &ir.items[3] else {
        panic!()
    };
    let keys = Keys::new(&ir);
    let got: Vec<String> = m
        .params
        .iter()
        .map(|p| keys.ty(&p.ty, &Context::default()))
        .collect();
    assert_eq!(
        got,
        [
            "fn()->(fn())|throws:err",
            "fn()->(fn())|throws:err",
            "fn()->fn()",
            "fn()->Rec|throws:err",
            "fn()->(u8|fn())|throws:err",
            "fn()->(u8|fn())|throws:err",
            "fn()->fn()->Rec|throws:err|throws:err"
        ]
    );
}

/// A rest parameter is spelled in a member's key as a function type's
/// is, so it is another member than the one that takes the list.
#[test]
fn a_rest_parameter_is_in_the_key() {
    let ir = text::parse(
        "ir 1;\nlog(xs: arr<Any>);\nlog(...xs: arr<Any>);\nclass C {\n  join(sep: str, ...parts: arr<str>): str;\n}\n",
    )
    .unwrap();
    let keys: Vec<String> = Keys::new(&ir)
        .members()
        .into_iter()
        .map(|k| k.key)
        .collect();
    assert_eq!(
        keys,
        [
            "log(arr<Any>)",
            "log(...arr<Any>)",
            "C#join(str,...arr<str>)"
        ]
    );
}

#[test]
fn canonical_spelling() {
    let cases = [
        ("Map<Str, f64>", "Map<Str,f64>"),
        ("arr<(u32, str)>", "arr<(u32,str)>"),
        ("fn(f64, u32) -> Str", "fn(f64,u32)->Str"),
        ("*mut u8[]", "*mut:u8[]"),
        ("*u8[]", "*u8[]"),
        ("buffer", "buffer"),
        ("*buffer", "*buffer"),
        ("buffer?", "buffer?"),
        ("*(u8?)[]", "*(u8?)[]"),
        ("u8[]", "u8[]"),
        ("u8[]?", "u8[]?"),
        ("arr<u8[]>", "arr<u8[]>"),
        ("(u8[])[]", "u8[][]"),
        ("*mut u8[]?", "*mut:u8[]?"),
        ("*buffer?", "*buffer?"),
        (
            "fn(Event) -> unit throws KvError",
            "fn(Event)->unit|throws:KvError",
        ),
        ("fn(Event) throws", "fn(Event)->unit|throws:err"),
        ("fn(Event)", "fn(Event)"),
        ("fn(Event) -> unit", "fn(Event)"),
        ("fn(Event)?", "fn(Event)?"),
        ("fn(str, ...arr<f64>)", "fn(str,...arr<f64>)"),
        ("fn(...arr<Any?>)", "fn(...arr<Any?>)"),
        ("(fn(Event) -> str)?", "(fn(Event)->str)?"),
        ("fn(Event) -> str?", "fn(Event)->str?"),
        ("fn() -> (fn(u8)) throws", "fn()->(fn(u8))|throws:err"),
        ("(f64,)", "(f64,)"),
        ("(u32, (f64, bool))", "(u32,(f64,bool))"),
        ("arr<str?>", "arr<str?>"),
        ("arr<str>?", "arr<str>?"),
        ("future<Response>", "future<Response>"),
        ("future<Response, err>", "future<Response>"),
        (
            "future<Response, FetchError>",
            "future<Response,FetchError>",
        ),
        ("future<Response, never>", "future<Response,never>"),
        ("Tuple<str, u16>", "Tuple<str,u16>"),
        ("Vec<u8>", "Vec<u8>"),
        ("Arr<U32>", "Arr<U32>"),
        ("str?!", "str?!"),
        ("arr<f64!>", "arr<f64!>"),
        ("(fn() -> u8)!", "(fn()->u8)!"),
        ("Any?", "Any?"),
        ("\"node:buffer\".Buffer", "\"node:buffer\".Buffer"),
        ("Buffer", "Buffer"),
        (".\"Str\"", ".Str"),
        ("\"Str\"", "\"Str\""),
        ("Buffer[\"a\"][]", "Buffer[\"a\"][]"),
        ("ns.\"content-type\"", "ns.\"content-type\""),
        ("ns.\"a b\"", "ns.\"a\\u{20}b\""),
        ("\"read write\"", "\"read\\u{20}write\""),
        ("Buffer[\"a b\"]", "Buffer[\"a\\u{20}b\"]"),
        ("*mut ns.\"a b\"[]", "*mut:ns.\"a\\u{20}b\"[]"),
    ];
    for (src, want) in cases {
        assert_eq!(canon(src), want, "for {src}");
        let read = text::parse_type(want).unwrap_or_else(|e| panic!("{want}: {e}"));
        let ir = text::parse("ir 1;\nclass Buffer {}").unwrap();
        assert_eq!(
            Keys::new(&ir).ty(&read, &Context::default()),
            want,
            "canonical spelling reads back for {src}"
        );
    }
    // A declared name that isn't an identifier stays apart from a literal.
    let ir = text::parse("ir 1;\nclass \"foo-bar\" {}").unwrap();
    let named = text::parse_type(".\"foo-bar\"").unwrap();
    assert_eq!(
        Keys::new(&ir).ty(&named, &Context::default()),
        ".\"foo-bar\""
    );
}

fn keyed(decls: &str, t: &str) -> String {
    let ir = text::parse(&format!("ir 1;\n{decls}\nf(a: {t});")).unwrap();
    let Some(Decl::Member(m)) = ir.items.last() else {
        panic!()
    };
    let keys = Keys::new(&ir);
    let key = keys.ty(&m.params[0].ty, &Context::default());
    let read = text::parse_type(&key).unwrap_or_else(|e| panic!("{key}: {e}"));
    assert_eq!(
        keys.ty(&read, &Context::default()),
        key,
        "canonical spelling reads back for {t}"
    );
    key
}

/// A union spells as its arms in order, the same inline as through an
/// alias (§3).
#[test]
fn a_union_spells_its_arms() {
    let decls = r#"
class Blob {}
class Foo {}
type Body = str | Blob;
type Base = "a" | "b";
type M = Foo?;
type N = Foo!;
type Both = Foo?!;
type OneOf<T> = T | arr<f64>;
type H = fn(Blob) -> str;
type Code = 200 | 404;
"#;
    let cases = [
        ("str | Blob", "str|Blob"),
        ("Body", "str|Blob"),
        ("Blob | str", "Blob|str"),
        ("Body?", "(str|Blob)?"),
        ("(str | Blob)?!", "(str|Blob)?!"),
        ("arr<Body>", "arr<str|Blob>"),
        ("Body[]", "(str|Blob)[]"),
        ("(Body, f64)", "(str|Blob,f64)"),
        ("fn(Body) -> Body", "fn(str|Blob)->str|Blob"),
        ("fn(Blob) -> Body throws", "fn(Blob)->str|Blob|throws:err"),
        // A union that is an arm nests, and one of literals alone never does.
        ("(str | Blob) | f64", "(str|Blob)|f64"),
        ("Body | f64", "(str|Blob)|f64"),
        ("f64 | Body", "f64|(str|Blob)"),
        (r#"Base | "c""#, r#""a"|"b"|"c""#),
        (r#""c" | Base | "a""#, r#""c"|"a"|"b""#),
        (r#"("a" | "b") | f64"#, r#""a"|"b"|f64"#),
        // Integer literals alone are their number, an arm like any other.
        ("Code | str", "(200|404)|str"),
        // Arms aren't a set.
        ("OneOf<arr<f64>>", "arr<f64>|arr<f64>"),
        ("OneOf<str>", "str|arr<f64>"),
        // An arm's empties are the union's.
        ("M | str", "(Foo|str)?"),
        ("N | str", "(Foo|str)!"),
        ("M | N", "(Foo|Foo)?"),
        ("Both | N", "(Foo|Foo)?!"),
        ("OneOf<str?>", "(str|arr<f64>)?"),
        ("(M | str)!", "(Foo|str)?!"),
        ("arr<M | str>", "arr<(Foo|str)?>"),
        ("(M | str) | f64", "((Foo|str)|f64)?"),
        // A function arm whose result would take the `|` after it.
        ("(fn(Blob) -> str) | Blob", "(fn(Blob)->str)|Blob"),
        ("H | Blob", "(fn(Blob)->str)|Blob"),
        ("Blob | H", "Blob|fn(Blob)->str"),
        ("fn(Blob) | Blob", "fn(Blob)|Blob"),
        (
            "fn(Blob) -> str throws | Blob",
            "fn(Blob)->str|throws:err|Blob",
        ),
    ];
    for (src, want) in cases {
        assert_eq!(keyed(decls, src), want, "for {src}");
    }
}

/// A union that reaches itself isn't valid, and still spells.
#[test]
fn a_recursive_union_spells_its_back_edge() {
    let spell = |decls: &str| {
        let ir = text::parse(&format!("ir 1;\n{decls}\nf(a: A);")).unwrap();
        let Some(Decl::Member(m)) = ir.items.last() else {
            panic!()
        };
        Keys::new(&ir).ty(&m.params[0].ty, &Context::default())
    };
    assert_eq!(spell("type A = A | str;"), "A|str");
    assert_eq!(spell("type A = B; type B = A? | str;"), "((A|str)|str)?");
    assert_eq!(spell("type A = (A | A) | A;"), "(A|A)|A");
    assert_eq!(
        spell("type A<T> = A<arr<T>> | A<arr<T>>;"),
        "A<arr<Any>>|A<arr<Any>>"
    );
}

#[test]
fn parse_type_rejects_trailing_input() {
    let e = text::parse_type("str str").unwrap_err();
    assert_eq!(
        e.to_string(),
        "1:5: expected the end of the input, found `str`"
    );
    assert!(text::parse_type("").is_err());
}

#[test]
fn import_modules() {
    assert_eq!(import_module(None), "tw:js/global");
    assert_eq!(import_module(Some("node:buffer")), "node:buffer");
}

#[test]
fn protocol_names() {
    let i = |m: &str, n: &str| Import::new(m, n);
    assert_eq!(
        protocol::instanceof("Response"),
        i("tw:instanceof", "Response")
    );
    assert_eq!(protocol::destroy("fn(Event)"), i("tw:destroy", "fn(Event)"));
    assert_eq!(protocol::destroy("Counter"), i("tw:destroy", "Counter"));
    assert_eq!(protocol::call("fn(Event)"), i("tw:call", "fn(Event)"));
    assert_eq!(protocol::box_("Str"), i("tw:box", "Str"));
    assert_eq!(protocol::box_("(u32,bool)"), i("tw:box", "(u32,bool)"));
    assert_eq!(protocol::unbox("(u32,bool)"), i("tw:unbox", "(u32,bool)"));
    assert_eq!(
        protocol::unbox_unchecked("Str"),
        i("tw:unboxUnchecked", "Str")
    );
    assert_eq!(protocol::arr_len(), i("tw:arr", "len"));
    assert_eq!(protocol::arr_get("str"), i("tw:arr", "get<str>"));
    assert_eq!(protocol::tag("KvError"), i("tw:tag", "KvError"));
    assert_eq!(protocol::tag(ERR), i("tw:tag", "err"));
    assert_eq!(protocol::future_state(), i("tw:future", "state"));
    assert_eq!(
        protocol::future_get("Response", ERR),
        i("tw:future", "get<Response>")
    );
    assert_eq!(
        protocol::future_get("(u32,str)", "FetchError"),
        i("tw:future", "get<(u32,str),FetchError>")
    );
    assert_eq!(
        protocol::split_future_subject("(u32,str),FetchError"),
        ("(u32,str)", "FetchError")
    );
    assert_eq!(
        protocol::split_future_subject("fn(u32,str)->Map<Str,f64>"),
        ("fn(u32,str)->Map<Str,f64>", ERR)
    );
    // A quoted module spec or name holds any character.
    assert_eq!(
        protocol::split_future_subject(r#""a,b".Bar"#),
        (r#""a,b".Bar"#, ERR)
    );
    assert_eq!(
        protocol::split_future_subject(r#""a(b".Bar,"c>d,\"e".Failure"#),
        (r#""a(b".Bar"#, r#""c>d,\"e".Failure"#)
    );
    assert_eq!(
        protocol::future_error("FetchError"),
        i("tw:future", "error<FetchError>")
    );
    assert_eq!(protocol::future_cancel(), i("tw:future", "cancel"));
    assert_eq!(
        protocol::future_add_listener(),
        i("tw:future", "add_listener")
    );
    assert_eq!(
        protocol::future_remove_listener(),
        i("tw:future", "remove_listener")
    );
    assert_eq!(protocol::future_states(), i("tw:future", "states"));
    assert_eq!(
        protocol::future_add_listener_list(),
        i("tw:future", "add_listener_list")
    );
    assert_eq!(
        protocol::future_remove_listener_list(),
        i("tw:future", "remove_listener_list")
    );
    assert_eq!(protocol::future_new(), i("tw:future", "new"));
    assert_eq!(
        protocol::future_resolve("u32"),
        i("tw:future", "resolve<u32>")
    );
    assert_eq!(
        protocol::future_reject("err"),
        i("tw:future", "reject<err>")
    );
    assert_eq!(
        protocol::loop_work_available(),
        i("tw:loop", "work_available")
    );
    assert_eq!(protocol::loop_drop(), i("tw:loop", "drop"));

    assert_eq!(protocol::call_export("fn(Event)"), "tw:call:fn(Event)");
    assert_eq!(protocol::drop_export("fn(Event)"), "tw:drop:fn(Event)");
    assert_eq!(protocol::drop_export("Counter"), "tw:drop:Counter");
    let exports = [
        protocol::REALLOC,
        protocol::FREE,
        protocol::MEMORY,
        protocol::STACK_POINTER,
        protocol::TERMINATED,
        protocol::LOOP_TICK,
        protocol::LOOP_NEXT_SLEEP,
        protocol::FUTURE_WAKE,
    ];
    assert_eq!(
        exports,
        [
            "tw:realloc",
            "tw:free",
            "memory",
            "__stack_pointer",
            "tw:terminated",
            "tw:loop/tick",
            "tw:loop/next_sleep",
            "tw:future/wake",
        ]
    );
    // The bridge defines the table; the language imports it.
    assert_eq!(protocol::table_alloc(), i("tw:table", "alloc"));
    assert_eq!(protocol::table_free(), i("tw:table", "free"));
    assert_eq!(protocol::table_dup(), i("tw:table", "dup"));
    assert_eq!(protocol::table_is_null(), i("tw:table", "is_null"));
    assert_eq!(protocol::table_copy(), i("tw:table", "copy"));
    assert_eq!(protocol::is_nullish(), i("tw:is", "nullish"));
    assert_eq!(protocol::is_undefined(), i("tw:is", "undefined"));
    assert_eq!(protocol::constant(protocol::UNIT), i("tw:const", "unit"));
    assert_eq!(protocol::err_take(), i("tw:err", "get:"));
    assert_eq!(protocol::err_rethrow(), i("tw:err", "set:"));
    assert_eq!(protocol::FutureState::Rejected as i32, 2);
    assert_eq!(protocol::TICK_BUDGET, 64);
}

#[test]
fn protocol_subjects_use_canonical_spelling() {
    let ir = text::parse(
        "ir 1;\nmodule \"node:buffer\" {\n  class Buffer {}\n  export { Buffer };\n}\nf(a: \"node:buffer\".Buffer, b: fn(Event) -> unit throws KvError);\n",
    )
    .unwrap();
    let keys = Keys::new(&ir);
    let Decl::Member(m) = &ir.items[1] else {
        panic!()
    };
    let cx = Context::default();
    assert_eq!(
        protocol::instanceof(&keys.ty(&m.params[0].ty, &cx)),
        Import::new("tw:instanceof", "\"node:buffer\".Buffer")
    );
    assert_eq!(
        protocol::call_export(&keys.ty(&m.params[1].ty, &cx)),
        "tw:call:fn(Event)->unit|throws:KvError"
    );
}

#[test]
fn enum_statics_key_as_statics() {
    let src = "ir 1;\n\nenum Color: i32 {\n  Red = 1;\n  Green = 2;\n  static parse(s: str): Color throws;\n  static get all(): arr<Color>;\n}\n";
    let ir = text::parse(src).unwrap();
    assert_eq!(text::print(&ir), src);
    ts_gen_abi::validate::validate(&ir).unwrap();
    let keys: Vec<String> = Keys::new(&ir)
        .members()
        .into_iter()
        .map(|k| k.key)
        .collect();
    assert_eq!(keys, ["Color.parse(str)", "Color.get:all()"]);
}

/// A constant is declared where a member is, and has no key: nothing is
/// imported for it.
#[test]
fn a_constant_has_no_key() {
    let src = r#"ir 1;
class Node {
  static const ELEMENT_NODE: u16 = 1;
  static make(): Node;
}
namespace GPUBufferUsage {
  const MAP_READ: f64 = 1;
  read();
}
const VERSION: f64 = 3;
enum NodeFilter {
  @js("accept") Accept;
  static const FILTER_ACCEPT: f64 = 1;
}
module "m" {
  const LEVEL: i8 = -3;
  const LOCAL: i8 = 1;
  interface Hidden { static const DEPTH: u8 = 2; }
  export { LEVEL };
}
"#;
    let ir = text::parse(src).unwrap();
    let keys = Keys::new(&ir);
    let calls: Vec<String> = keys.members().into_iter().map(|k| k.key).collect();
    assert_eq!(calls, ["Node.make()", "GPUBufferUsage.read()"]);
    assert!(keys.lib_members().is_empty());
    let declared: Vec<String> = (keys.declared().iter())
        .map(|d| match d {
            Declared::Call(k) => k.key.clone(),
            Declared::Const(c) => {
                let owner = match c.owner {
                    Some(Owner::Class(_)) => "class ",
                    Some(Owner::Enum(_)) => "enum ",
                    None => "",
                };
                assert_eq!(c.member.kind.name(), Some(c.name));
                format!(
                    "{owner}{}{}: {} = {} in {:?} {:?}",
                    c.owner.map_or(String::new(), |o| format!("{}.", o.name())),
                    c.name,
                    keys.ty(c.ty, &c.cx),
                    text::print_literal(c.value),
                    c.cx.module,
                    c.cx.namespace,
                )
            }
        })
        .collect();
    // A local of a module has no JS value to be a constant of (§5).
    assert_eq!(
        declared,
        [
            "class Node.ELEMENT_NODE: u16 = 1 in None []",
            "Node.make()",
            "MAP_READ: f64 = 1 in None [\"GPUBufferUsage\"]",
            "GPUBufferUsage.read()",
            "VERSION: f64 = 3 in None []",
            "enum NodeFilter.FILTER_ACCEPT: f64 = 1 in None []",
            "LEVEL: i8 = -3 in Some(\"m\") []",
        ]
    );
    let Decl::Class(node) = &ir.items[0] else {
        panic!()
    };
    let cx = Context::default();
    assert_eq!(
        keys.member(&["Node"], true, &node.members[0], &[], &cx),
        None
    );
}

#[test]
fn a_renamed_module_member_is_reached_by_its_js_name() {
    let src = r#"ir 1;
module "m" {
  interface Item {}
  @js(name = "Item") get item(): Item;
  @js(name = "make", args = ("a")) makeA();
  @js(name = "make", args = ("b")) makeB();
  @js(name = "hidden") get shown(): Item;
  export { Item, make };
}
"#;
    let ir = text::parse(src).unwrap();
    let keys: Vec<String> = Keys::new(&ir)
        .members()
        .into_iter()
        .map(|k| k.key)
        .collect();
    assert_eq!(keys, ["get:item()", "makeA()", "makeB()"]);
}

/// A type export has no JS value: the list with it has the keys of the
/// list without.
#[test]
fn a_type_export_adds_no_key() {
    let block = |exports: &str| {
        let src = format!(
            r#"ir 1;
module "m" {{
  interface _Foo {{ get a(): f64; @js(object) new(); }}
  interface Secret {{ touch(); }}
  enum Mode {{ @js("a") A; }}
  type Either = arr<_Foo>;
  namespace Types {{ interface Inner {{ get b(): f64; }} }}
  class K {{ new(); static make(): K; }}
  make(s: Secret): _Foo;
  export {{ {exports} }};
}}
"#
        );
        let ir = text::parse(&src).unwrap();
        ts_gen_abi::validate::validate(&ir).unwrap_or_else(|e| panic!("{}", e[0]));
        let keys = Keys::new(&ir).members();
        Vec::from_iter(keys.into_iter().map(|k| (k.key, k.role)))
    };
    let values = block("K, make");
    let types = "_Foo as Foo, _Foo as Bar, _Foo as default, Mode, Either, Types";
    assert_eq!(block(&format!("{types}, K, make")), values);
    assert_eq!(block(&format!("K, make, {types}")), values);
    assert_eq!(values.len(), 7);
}

#[test]
fn paths_resolve_lexically_and_from_the_root() {
    let src = r#"ir 1;
interface Inner {}
namespace Shadow {
  interface Inner {}
  near(a: Inner, b: .Inner);
  namespace Deep {
    deep(a: Inner, b: Shadow.Inner, c: .Inner, d: .Shadow.Inner);
  }
}
module "m" {
  interface Inner {}
  namespace N {
    interface Inner {
      inner(a: Inner, b: .Inner, c: "m".Inner, d: "m".N.Inner, e: m.Inner);
    }
  }
}
"#;
    let ir = text::parse(src).unwrap();
    assert_eq!(text::parse(&text::print(&ir)).unwrap(), ir);
    assert!(
        text::print(&ir).contains("deep(a: Inner, b: Shadow.Inner, c: .Inner, d: .Shadow.Inner)")
    );
    let keys: Vec<String> = Keys::new(&ir)
        .members()
        .into_iter()
        .map(|k| k.key)
        .collect();
    assert_eq!(
        keys,
        [
            "Shadow.near(Shadow.Inner,Inner)",
            "Shadow.Deep.deep(Shadow.Inner,Shadow.Inner,Inner,Shadow.Inner)",
            "N.Inner#inner(\"m\".N.Inner,Inner,\"m\".Inner,\"m\".N.Inner,m.Inner)",
        ]
    );
}

#[test]
fn js_paths() {
    let ir = text::parse(
        r#"ir 1;
@js(name = "Any")
namespace Any_ {
  namespace plain {
    @js(name = "Str")
    class Str_ {}
  }
}
module "m" {
  @js(name = "Vec")
  namespace Vec_ {
    class C {}
  }
}
"#,
    )
    .unwrap();
    let symbols = ts_gen_abi::resolve::Symbols::new(&ir);
    let path = |module, segs: &[&str]| {
        let segs: Vec<String> = segs.iter().map(|s| s.to_string()).collect();
        symbols.js_path(module, &segs).join(".")
    };
    assert_eq!(path(None, &["Any_", "plain", "Str_"]), "Any.plain.Str");
    assert_eq!(path(Some("m"), &["Vec_", "C"]), "Vec.C");
    // A module's names are its own, and an undeclared path is as written.
    assert_eq!(path(None, &["Vec_", "C"]), "Vec_.C");
    assert_eq!(path(Some("m"), &["Any_"]), "Any_");
}

#[test]
fn trust_follows_where_an_import_is_declared() {
    use ts_gen_abi::key::{host_scheme, Trust};
    for spec in [
        "cloudflare:workers",
        "node:fs",
        "bun:sqlite",
        "CLOUDFLARE:sockets",
        "x-y.z+w:a",
    ] {
        assert!(host_scheme(spec), "{spec}");
    }
    for spec in [
        "some-package",
        "@scope/pkg",
        "./lib.mjs",
        "../lib.mjs",
        "/abs/lib.mjs",
        "https://esm.sh/x",
        "HTTP://x",
        "data:text/javascript,",
        "blob:x",
        "file:///x.mjs",
        "about:blank",
        "1x:y",
        ":x",
    ] {
        assert!(!host_scheme(spec), "{spec}");
    }
    let import = |f: &str| Trust::of(&Role::Import(f.into()));
    assert_eq!(import(protocol::GLOBAL), Trust::Trusted);
    assert_eq!(import("cloudflare:workers"), Trust::Trusted);
    assert_eq!(import("some-package"), Trust::Untrusted);
    assert_eq!(Trust::of(&Role::Export), Trust::Untrusted);
}

/// The declaration `name` is, written in `cx`.
fn class_at<'a>(keys: &'a Keys<'a>, name: &str, cx: &Context<'_>) -> &'a Class {
    match keys.symbols.resolve_decl(&Path::new([name]), cx) {
        Some((_, TypeDecl::Class(c))) => c,
        other => panic!("`{name}` is {other:?}"),
    }
}

/// A path resolves in the scope of the IR that writes it (§5), so an IR's
/// declaration comes first for the IR's paths and never for a lib's own.
/// `@cloudflare/workers-types` declares `interface Disposable {}` beside
/// the one std's `IteratorObject<T>` extends.
#[test]
fn a_libs_paths_name_the_libs_declarations() {
    let std = text::parse(
        "ir 1;\nlib std;\n\ninterface Iterator<T> {}\n\n\
         interface IteratorObject<T> extends Iterator<T>, Disposable {\n  \
         @js(symbol = iterator)\n  iterator(): IteratorObject<T> throws;\n}\n\n\
         interface Disposable {\n  @js(symbol = dispose)\n  dispose() throws;\n}\n",
    )
    .unwrap();
    let ir = text::parse(
        "ir 1;\nwith std;\n\ninterface StubBase<T> extends Disposable {\n  get stub(): StubBase<T>;\n}\n\n\
         interface Disposable {}\n",
    )
    .unwrap();
    let keys = Keys::with_libs(&ir, &[&std]);
    let own = class_at(&keys, "Disposable", &Context::default());
    assert!(own.members.is_empty());
    let of_std = match &std.items[2] {
        Decl::Class(c) => c,
        _ => unreachable!(),
    };
    // The IR's own path names the IR's.
    let stub = &keys.members()[0];
    assert_eq!(stub.key, "StubBase#get:stub()");
    assert!(std::ptr::eq(class_at(&keys, "Disposable", &stub.cx), own));
    // A lib's member names its own class, and the base its class extends.
    let lib = keys.lib_members();
    let listed: Vec<&str> = lib.iter().map(|k| k.key.as_str()).collect();
    assert_eq!(
        listed,
        ["IteratorObject#iterator()", "Disposable#dispose()"]
    );
    for k in &lib {
        assert!(
            std::ptr::eq(class_at(&keys, "Disposable", &k.cx), of_std),
            "{}",
            k.key
        );
    }
    assert!(std::ptr::eq(lib[1].class().unwrap(), of_std));
    // A rooted path of the lib's is the lib's too.
    let rooted = keys
        .symbols
        .resolve_decl(&Path::rooted(["Disposable"]), &lib[0].cx);
    assert!(matches!(rooted, Some((_, TypeDecl::Class(c))) if std::ptr::eq(c, of_std)));
}

/// A lib's member has the key it has in the lib alone (§5), whatever the
/// IR declares.
#[test]
fn a_libs_keys_are_the_libs() {
    let lib = text::parse(
        "ir 1;\nlib std;\n\nenum Kind { @js(\"a\") A; @js(\"b\") B; }\n\ntype Kinds = arr<Kind>;\n\n\
         class Date {\n  kind(): Kind;\n  of(k: Kind, all: Kinds): Date;\n}\n",
    )
    .unwrap();
    let ir = text::parse(
        "ir 1;\nwith std;\n\nclass Kind {}\n\ntype Kinds = Kind;\n\nclass Date {\n  f(k: Kinds);\n}\n",
    )
    .unwrap();
    let alone: Vec<String> = Keys::new(&lib)
        .members()
        .into_iter()
        .map(|k| k.key)
        .collect();
    let keys = Keys::with_libs(&ir, &[&lib]);
    let with: Vec<String> = keys.lib_members().into_iter().map(|k| k.key).collect();
    assert_eq!(with, alone);
    assert_eq!(with, ["Date#kind()", "Date#of(Kind,arr<Kind>)"]);
    let own: Vec<String> = keys.members().into_iter().map(|k| k.key).collect();
    assert_eq!(own, ["Date#f(Kind)"]);
}

/// An IR's alias and a lib's of its name are two aliases (§5): the IR's
/// `Next` expands through std's `Pair` to std's `Next`, which is no back
/// edge.
#[test]
fn a_libs_alias_isnt_the_irs_of_its_name() {
    let lib = text::parse(
        "ir 1;\nlib std;\n\ntype Next = f64;\n\ntype Pair = (Next, Next);\n\ntype Step = fn(Next);\n",
    )
    .unwrap();
    let ir = text::parse("ir 1;\nwith std;\n\ntype Next = Pair;\n\nf(n: Next, s: Step): Next;\n")
        .unwrap();
    let libs = std::slice::from_ref(&lib);
    let opts = ts_gen_abi::validate::Options {
        libs,
        ..Default::default()
    };
    let errors = ts_gen_abi::validate::validate_with(&ir, opts).err();
    let errors: Vec<String> = errors.iter().flatten().map(ToString::to_string).collect();
    assert_eq!(errors, [""; 0]);
    let keys = Keys::with_libs(&ir, &[&lib]);
    let own: Vec<String> = keys.members().into_iter().map(|k| k.key).collect();
    assert_eq!(own, ["f((f64,f64),fn(f64))"]);
    let at = ts_gen_abi::resolve::Location {
        module: None,
        path: vec!["Next".into()],
    };
    assert!(!keys.symbols.recursive(&at));
}

/// Nothing of a `type interface` binds, so none of its members has a key.
#[test]
fn a_type_interface_has_no_key() {
    let src = "ir 1;\ninterface E { get type(): str; }\ntype interface M { get open(): E; }\non<K in keyof M>(type: K, f: fn(M[K] = E));\n";
    let ir = text::parse(src).unwrap();
    let keys = Keys::new(&ir);
    let got: Vec<String> = keys.members().into_iter().map(|k| k.key).collect();
    assert_eq!(got, ["E#get:type()", "on(K,fn(M[K]))"]);
}

/// A struct is nominal: a key and a protocol name spell it by its path, as
/// an enum's, and never by its fields (§4).
#[test]
fn a_struct_is_spelled_by_its_path() {
    let decls = "struct Point { x: f64; y: f64; label: str?; }
struct Other { x: f64; y: f64; label: str?; }
type P = Point;
type Pts = arr<Point>;
class Promise<T> {}
namespace geo { struct Point { lat: f64; } namespace deep { struct At { p: Point; } } }";
    for (t, key) in [
        ("Point", "Point"),
        ("Other", "Other"),
        ("(f64, f64, str?)", "(f64,f64,str?)"),
        ("Point?", "Point?"),
        ("Point?!", "Point?!"),
        ("arr<Point>", "arr<Point>"),
        ("Arr<Point>", "Arr<Point>"),
        ("(Point, u8)", "(Point,u8)"),
        ("Tuple<Point, Other>", "Tuple<Point,Other>"),
        ("fn(Point) -> Point?", "fn(Point)->Point?"),
        ("future<Point>", "future<Point>"),
        ("Promise<Point>", "Promise<Point>"),
        // An alias is what it expands to, and a path its declaration.
        ("P", "Point"),
        ("Pts?", "arr<Point>?"),
        ("geo.Point", "geo.Point"),
        ("geo.deep.At", "geo.deep.At"),
    ] {
        assert_eq!(keyed(decls, t), key, "{t}");
    }
    let ir = text::parse(
        "ir 1;
struct Point { x: f64; }
class Canvas {
  draw(p: Point): Point;
  all(...ps: arr<Point>);
  get origin(): Point;
  set origin(value: Point);
}
namespace geo {
  struct Point { lat: f64; }
  near(p: Point): .Point;
}
module \"m\" {
  struct Point { z: f64; }
  at(p: Point);
  export { at, Point, Point as default };
}
export place(p: Point): Point;",
    )
    .unwrap();
    ts_gen_abi::validate::validate(&ir).unwrap_or_else(|e| panic!("{}", e[0]));
    let keys = Keys::new(&ir);
    let all: Vec<String> = keys.members().into_iter().map(|k| k.key).collect();
    // A struct and its fields add no key, and a type export none.
    assert_eq!(
        all,
        [
            "Canvas#draw(Point)",
            "Canvas#all(...arr<Point>)",
            "Canvas#get:origin()",
            "Canvas#set:origin(Point)",
            "geo.near(geo.Point)",
            "at(\"m\".Point)",
            "place(Point)",
        ]
    );
    assert_eq!(protocol::box_("Point"), Import::new("tw:box", "Point"));
    assert_eq!(
        protocol::unbox("geo.Point"),
        Import::new("tw:unbox", "geo.Point")
    );
    assert_eq!(
        protocol::arr_get(&keys.ty(&Type::named(["Point"]), &Context::default())),
        Import::new("tw:arr", "get<Point>")
    );
}
