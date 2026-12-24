//! The surface of a generation target (IR.md §17): what a set of roots
//! holds, whole or as a type, and where reach stops.

use ts_gen_abi::ir::*;
use ts_gen_abi::key;
use ts_gen_abi::keyed;
use ts_gen_abi::resolve::{Context, Location, Symbols};
use ts_gen_abi::surface::{surface, Held, Root};
use ts_gen_abi::text;
use ts_gen_abi::validate;

const STD: &str = "lib std;
class Date { new(); static now(): f64; }
class Error { get message(): str; }
";

/// What `roots` hold of `src`, which resolves against [`STD`] when it's
/// `with std`: a type held whole by its location, as a type `type X`, a
/// value `f()`, a namespace `namespace n` or, as a path, `path n`.
fn held(src: &str, roots: &[Root]) -> Vec<String> {
    let src = format!("ir 1;\n{src}");
    held_in(
        &text::parse(&src).unwrap_or_else(|e| panic!("{e}\n{src}")),
        roots,
    )
}

fn held_in(ir: &Ir, roots: &[Root]) -> Vec<String> {
    let std = [text::parse(&format!("ir 1;\n{STD}")).unwrap()];
    let libs: Vec<&Ir> = std.iter().filter(|_| !ir.with.is_empty()).collect();
    let checks = validate::Options {
        libs: &std[..libs.len()],
        ..Default::default()
    };
    if let Err(errors) = validate::validate_with(ir, checks) {
        panic!("{}\n{}", errors[0], text::print(ir));
    }
    let surface = surface(ir, &libs, roots);
    let ty = |(loc, held)| match held {
        Held::Whole => key::location(loc),
        Held::Type => format!("type {}", key::location(loc)),
    };
    let namespace = |(loc, held)| match held {
        Held::Whole => format!("namespace {}", key::location(loc)),
        Held::Type => format!("path {}", key::location(loc)),
    };
    let types = surface.types().into_iter().map(ty);
    let values = surface.values().into_iter();
    let values = values.map(|loc| format!("{}()", key::location(loc)));
    let namespaces = surface.namespaces().into_iter().map(namespace);
    let missing = surface.missing().iter().map(|r| format!("no {r:?}"));
    types
        .chain(values)
        .chain(namespaces)
        .chain(missing)
        .collect()
}

fn decl(path: &str) -> Root {
    Root::Decl(Path::new(path.split('.')))
}

const WORKER: &str = r#"class Request { new(url: str); get headers(): Headers; }
class Headers { new(); get(name: str): str?; }
class Unused {}
fetch(input: Request): future<Response>;
class Response { static json(data: Any): Response; get status(): u16; }
module "cloudflare:sockets" {
  class Socket { get opened(): future<SocketInfo>; }
  interface SocketInfo { get remoteAddress(): str?; }
  connect(address: str, signal: AbortSignal?): Socket;
  export { Socket, connect };
}
class AbortSignal { static timeout(ms: f64): AbortSignal; get aborted(): bool; }
"#;

#[test]
fn the_default_holds_everything() {
    assert_eq!(
        held(WORKER, &[Root::Ir]),
        [
            "AbortSignal",
            "Headers",
            "Request",
            "Response",
            "Unused",
            "\"cloudflare:sockets\".Socket",
            "\"cloudflare:sockets\".SocketInfo",
            "fetch()",
            "\"cloudflare:sockets\".connect()",
        ]
    );
}

#[test]
fn the_globals_hold_no_module() {
    assert_eq!(
        held(WORKER, &[Root::Global]),
        [
            "AbortSignal",
            "Headers",
            "Request",
            "Response",
            "Unused",
            "fetch()"
        ]
    );
}

/// A module is what its export list names (§5), types and values: a
/// local is held only as a type an export names, and not otherwise.
#[test]
fn a_module_holds_its_exports_and_what_they_reach() {
    assert_eq!(
        held(WORKER, &[Root::Module("cloudflare:sockets".into())]),
        [
            "type AbortSignal",
            "\"cloudflare:sockets\".Socket",
            "type \"cloudflare:sockets\".SocketInfo",
            "\"cloudflare:sockets\".connect()",
        ]
    );
    let src = r#"module "pc" {
  interface _Foo { get a(): f64; }
  interface Secret {}
  interface Local { get s(): Secret; }
  interface Unused { get u(): _Foo; }
  enum Either { Foo(_Foo); Local(Local); }
  enum Mode { @js("a") A; }
  namespace Types { interface Inner {} }
  make(): _Foo;
  export { _Foo as Foo, _Foo as Bar, Either, Mode, Types, make };
}
module "none" { interface Local {} }
"#;
    let ir = text::parse(&format!("ir 1;\n{src}")).unwrap();
    let roots = [Root::Module("pc".into())];
    assert_eq!(
        held_in(&ir, &roots),
        [
            "\"pc\".Either",
            "type \"pc\".Local",
            "\"pc\".Mode",
            "type \"pc\".Secret",
            "\"pc\".Types.Inner",
            "\"pc\"._Foo",
            "\"pc\".make()",
            "namespace \"pc\".Types",
        ]
    );
    // A block without a list exports nothing.
    assert_eq!(held_in(&ir, &[Root::Module("none".into())]), [""; 0]);
}

/// A held declaration of a block is exported under each name the list
/// gives it, and under none where it's a local.
#[test]
fn a_surface_names_what_a_declaration_is_exported_as() {
    let src = r#"ir 1;
interface Global {}
module "m" {
  interface _Foo {}
  interface H { get g(): Global; }
  @js(name = "H") interface H2 {}
  interface Item {}
  @js(name = "Item") get item(): Item;
  @js(name = "Item") set item(value: Item);
  namespace NS { interface Inner {} f(); }
  u(h: H): _Foo;
  export { _Foo as Foo, _Foo as Bar, _Foo as default, H2 as H, Item, NS as Space, u };
}
"#;
    let ir = text::parse(src).unwrap();
    validate::validate(&ir).unwrap_or_else(|e| panic!("{}", e[0]));
    let surface = surface(&ir, &[], &[Root::Module("m".into())]);
    let names = |path: &[&str]| {
        let loc = Location {
            module: Some("m".into()),
            path: path.iter().map(|s| s.to_string()).collect(),
        };
        surface.exported_as(&loc).to_vec()
    };
    assert_eq!(names(&["_Foo"]), ["Foo", "Bar", "default"]);
    assert_eq!(names(&["H2"]), ["H"]);
    assert_eq!(names(&["H"]), [""; 0]);
    assert_eq!(names(&["Item"]), ["Item"]);
    assert_eq!(names(&["item"]), ["Item"]);
    assert_eq!(names(&["NS"]), ["Space"]);
    assert_eq!(names(&["NS", "Inner"]), [""; 0]);
    assert_eq!(names(&["u"]), ["u"]);
    let global = Location {
        module: None,
        path: vec!["Global".into()],
    };
    assert_eq!(surface.ty(&global), Some(Held::Type));
    assert_eq!(surface.exported_as(&global), [""; 0]);
    // The local is held as the type the export names, and the type named
    // apart from it whole.
    let held = held_in(&ir, &[Root::Module("m".into())]);
    assert!(held.contains(&"type \"m\".H".to_string()), "{held:?}");
    assert!(held.contains(&"\"m\".H2".to_string()), "{held:?}");
    // By its export name a path names the exported type alone.
    let exported = Root::Decl(Path::in_module("m", ["H"]));
    assert_eq!(held_in(&ir, &[exported]), ["\"m\".H2"]);
}

#[test]
fn reach_from_a_module_holds_a_global_as_a_type() {
    let src = r#"class Event { new(type: str); get type(): str; static readonly(): Event; }
module "m" {
  on(handler: fn(Event));
  export { on };
}
"#;
    let roots = [Root::Module("m".into())];
    assert_eq!(held(src, &roots), ["type Event", "\"m\".on()"]);
}

#[test]
fn reach_stops_at_a_lib() {
    let src = "with std;
class Clock { get started(): Date; fail(): Problem; }
class Problem extends Error {}
";
    assert_eq!(held(src, &[decl("Clock")]), ["Clock", "type Problem"]);
    assert_eq!(held(src, &[Root::Ir]), ["Clock", "Problem"]);
}

/// The IR's own declaration shadows the lib's, and is held.
#[test]
fn a_declaration_shadowing_a_lib_is_held() {
    let src = "with std;
class Date { get tick(): f64; }
now(): Date;
";
    assert_eq!(held(src, &[decl("now")]), ["type Date", "now()"]);
}

#[test]
fn a_declaration_holds_its_closure() {
    assert_eq!(
        held(WORKER, &[decl("fetch")]),
        ["type Headers", "type Request", "type Response", "fetch()"]
    );
    assert_eq!(
        held(WORKER, &[decl("Request")]),
        ["type Headers", "Request"]
    );
    assert_eq!(held(WORKER, &[decl("Unused")]), ["Unused"]);
}

#[test]
fn a_function_is_never_held_by_reach() {
    let src = "class Parser { parse(text: str): Tree; }
interface Tree {}
parse(text: str): Tree;
get parser(): Parser;
namespace tools { format(tree: Tree): str; class Printer { print(tree: Tree); } }
print(with: tools.Printer);
";
    assert_eq!(
        held(src, &[decl("print")]),
        ["type Tree", "type tools.Printer", "print()", "path tools"]
    );
}

/// A type is without its statics and its constructors, and nothing is
/// reached through them; a root has them.
/// A constant of the top level or of a namespace is a value there, and a
/// static one is its declaration's, held with it whole.
#[test]
fn a_constant_is_held_as_a_value_is() {
    let src = "class Node { static const ELEMENT_NODE: u16 = 1; get parent(): Node; }
const VERSION: f64 = 3;
namespace usage { const MAP_READ: f64 = 1; read(n: Node); }
module \"m\" { const LEVEL: i8 = -3; export { LEVEL }; }
";
    assert_eq!(
        held(src, &[Root::Ir]),
        [
            "Node",
            "VERSION()",
            "usage.MAP_READ()",
            "usage.read()",
            "\"m\".LEVEL()",
            "namespace usage"
        ]
    );
    assert_eq!(held(src, &[decl("VERSION")]), ["VERSION()"]);
    assert_eq!(
        held(src, &[decl("usage.MAP_READ")]),
        ["usage.MAP_READ()", "path usage"]
    );
    assert_eq!(held(src, &[Root::Module("m".into())]), ["\"m\".LEVEL()"]);
    // A type a held value names is without its statics, a constant among them.
    let ir = text::parse(&format!("ir 1;\n{src}")).unwrap();
    let Decl::Class(node) = &ir.items[0] else {
        panic!()
    };
    assert_eq!(held(src, &[decl("usage.read")])[0], "type Node");
    assert!(Held::Whole.keeps(&node.members[0]) && !Held::Type.keeps(&node.members[0]));
}

#[test]
fn a_type_is_without_what_binds_through_its_value() {
    let src = "class Body {
  new(init: BodyInit);
  static from(source: Source): Body;
  static get limit(): Limit;
  text(): future<str>;
  get used(): Used;
}
interface BodyInit {}
interface Source {}
interface Limit {}
interface Used {}
read(body: Body);
";
    assert_eq!(
        held(src, &[decl("read")]),
        ["type Body", "type Used", "read()"]
    );
    assert_eq!(
        held(src, &[decl("Body")]),
        [
            "Body",
            "type BodyInit",
            "type Limit",
            "type Source",
            "type Used"
        ]
    );
    let member = |src: &str| match text::parse(&format!("ir 1;\nclass C {{ {src} }}")) {
        Ok(ir) => match &ir.items[0] {
            Decl::Class(c) => c.members[0].clone(),
            _ => unreachable!(),
        },
        Err(e) => panic!("{e}"),
    };
    let keeps = |src: &str| {
        (
            Held::Type.keeps(&member(src)),
            Held::Whole.keeps(&member(src)),
        )
    };
    assert_eq!(keeps("f();"), (true, true));
    assert_eq!(keeps("get p(): str;"), (true, true));
    assert_eq!(keeps("@js(object) new();"), (true, true));
    assert_eq!(keeps("new();"), (false, true));
    assert_eq!(keeps("@js(new = Make) new();"), (false, true));
    assert_eq!(keeps("static f();"), (false, true));
    assert_eq!(keeps("static get p(): str;"), (false, true));
}

/// A dictionary is built from its fields, so its constructor's types are
/// reached with it.
#[test]
fn an_object_constructor_stays_with_a_type() {
    let src = "interface Init {
  @js(object = { signal = signal }) new(signal: Signal);
  get signal(): Signal;
}
class Signal {}
open(init: Init);
";
    assert_eq!(
        held(src, &[decl("open")]),
        ["type Init", "type Signal", "open()"]
    );
}

/// One example for each place a type names another.
#[test]
fn each_type_position_reaches() {
    let reached = |src: &str| held(&format!("class A {{}}\n{src}"), &[decl("root")]);
    let types = |src: &str| {
        let mut held = reached(src);
        held.retain(|h| h.starts_with("type "));
        held
    };
    assert_eq!(types("root(a: A);"), ["type A"]);
    assert_eq!(types("root(): A;"), ["type A"]);
    assert_eq!(types("interface root { get a(): A; }"), ["type A"]);
    assert_eq!(types("class root extends A {}"), ["type A"]);
    assert_eq!(
        types("interface I {}\nclass root implements I {}"),
        ["type I"]
    );
    assert_eq!(
        types("class Box<T> {}\nroot(): Box<A>;"),
        ["type A", "type Box"]
    );
    assert_eq!(
        types("type Alias = arr<A>;\nroot(a: Alias);"),
        ["type A", "type Alias"]
    );
    assert_eq!(
        types("enum U { A(A); Str(str); }\nroot(a: arr<U>);"),
        ["type A", "type U"]
    );
    assert_eq!(types("root<T = A>(t: T);"), ["type A"]);
    assert_eq!(types("root<T: A>(t: T);"), ["type A"]);
    assert_eq!(types("root(f: fn(A));"), ["type A"]);
    assert_eq!(types("root(f: fn() -> A);"), ["type A"]);
    assert_eq!(
        types("enum E { One(A); Two(str); }\nroot(e: E);"),
        ["type A", "type E"]
    );
    let failed = "enum Failed extends err { @js(instance = A) Mine(Str); }";
    assert_eq!(
        types(&format!("{failed}\nroot() throws Failed;")),
        ["type A", "type Failed"]
    );
    assert_eq!(
        types(&format!("{failed}\nroot(): future<unit, Failed>;")),
        ["type A", "type Failed"]
    );
    assert_eq!(
        types(&format!("{failed}\nroot(f: fn() throws Failed);")),
        ["type A", "type Failed"]
    );
    assert_eq!(
        types("enum Base { One(A); }\nenum E extends Base { Two(str); }\nroot(e: E);"),
        ["type A", "type Base", "type E"]
    );
    assert_eq!(types("root(a: arr<(str, A?)>);"), ["type A"]);
}

/// A type parameter is no declaration, and what it stands for is reached
/// where it is written.
#[test]
fn a_type_parameter_names_nothing() {
    let src = "class A {}
class T {}
interface Box<T> { get value(): T; }
root(b: Box<A>);
";
    assert_eq!(held(src, &[decl("root")]), ["type A", "type Box", "root()"]);
}

#[test]
fn a_growing_recursive_alias_terminates() {
    let src = "class Leaf {}
type Grow<T> = fn(Grow<arr<T>>, Leaf);
type Next<T> = fn(Next<T>, T);
grow(g: Grow<f64>, n: Next<Leaf>);
";
    assert_eq!(
        held(src, &[decl("grow")]),
        ["type Grow", "type Leaf", "type Next", "grow()"]
    );
}

/// A namespace is whole with everything in it, or only the path to what
/// is reached inside it.
#[test]
fn a_namespace_is_whole_or_a_path() {
    let src = "namespace a {
  namespace b { interface Inner {} helper(); }
  interface Other {}
  make(): b.Inner;
}
use(i: a.b.Inner);
";
    assert_eq!(
        held(src, &[decl("use")]),
        ["type a.b.Inner", "use()", "path a", "path a.b"]
    );
    assert_eq!(
        held(src, &[decl("a.b")]),
        ["a.b.Inner", "a.b.helper()", "path a", "namespace a.b"]
    );
    assert_eq!(
        held(src, &[decl("a.make")]),
        ["type a.b.Inner", "a.make()", "path a", "path a.b"]
    );
}

/// A path is of JS names, in the globals and in each block, where an
/// export's name names its declaration too.
#[test]
fn a_declaration_is_named_as_js_names_it() {
    let src = r#"interface Cloudflare {}
@js(name = "Cloudflare") get cloudflare(): Cloudflare;
module "m" {
  class _Server {}
  _listen(): _Server;
  listen(port: u16): _Server;
  @js(name = "listen") listenOn(host: str, port: u16): _Server;
  export { _Server as Server, _listen as default, listen };
}
module "n" {
  interface Server {}
}
"#;
    assert_eq!(
        held(src, &[decl("Cloudflare")]),
        ["Cloudflare", "cloudflare()"]
    );
    assert_eq!(
        held(src, &[decl("Server")]),
        ["\"m\"._Server", "\"n\".Server"]
    );
    let rooted = Root::Decl(Path::in_module("m", ["default"]));
    assert_eq!(
        held(src, &[rooted]),
        ["type \"m\"._Server", "\"m\"._listen()"]
    );
    assert_eq!(
        held(src, &[decl("listen")]),
        ["type \"m\"._Server", "\"m\".listen()", "\"m\".listenOn()"]
    );
    let global = Root::Decl(Path::rooted(["Server"]));
    assert_eq!(
        held(src, &[global]),
        ["no Decl(Path { base: Root, segments: [\"Server\"] })"]
    );
}

/// The bridge, or a generator without one, runs the expression: the
/// class is used as a value, with its constructor and statics.
#[test]
fn an_expression_holds_its_class_whole() {
    let src = "class AbortController { new(); get signal(): AbortSignal; abort(reason: Reason); }
class AbortSignal { static any(signals: arr<AbortSignal>): AbortSignal; }
interface Reason {}
interface Init { get signal(): AbortSignal?; set signal(value: AbortSignal?); }
class Response {}
@js(
  let c = AbortController.new(),
  args = (input, init? { signal = AbortSignal.any([init.signal, c.signal]) }),
  cancel = c.abort,
)
fetch(input: str, init: Init?): future<Response>;
";
    assert_eq!(
        held(src, &[decl("fetch")]),
        [
            "AbortController",
            "AbortSignal",
            "type Init",
            "type Reason",
            "type Response",
            "fetch()"
        ]
    );
}

/// The value a constructor runs is no declaration: its path names the
/// type it constructs.
#[test]
fn a_constructed_value_names_its_type() {
    let src = "interface Stub<T> { @js(new = Wrap) new(value: T); @js(new = Ctors.Other) new other(); get value(): T; }
interface Plain {}
";
    assert_eq!(held(src, &[decl("Wrap")]), ["Stub"]);
    assert_eq!(held(src, &[decl("Ctors")]), ["Stub"]);

    // A module's value, or a global, that constructs a type of another place.
    let src = r#"interface Stub<T> { @js(new = "rpc".RpcStub) new(value: T); }
module "rpc" { type RpcStub<T> = Stub<T>; export { RpcStub }; }
module "other" { interface Port { @js(new = .MessagePort) new(); } type Ports = arr<Port>; export { Port, Ports }; }
"#;
    let rpc = ["Stub", r#""rpc".RpcStub"#];
    assert_eq!(held(src, &[Root::Module("rpc".into())]), rpc);
    assert_eq!(held(src, &[Root::Global]), ["Stub", r#""other".Port"#]);
    let other = [r#""other".Port"#, r#""other".Ports"#];
    assert_eq!(held(src, &[Root::Module("other".into())]), other);
}

/// An erasing reading of `M[K]` is the type it states (§13), and `M`
/// names the types of its properties: its parents' and an argument's
/// among them.
#[test]
fn an_index_reaches_what_it_reads_as() {
    let src = "class Text {}
class Image {}
class Audio {}
class Video {}
class Clip {}
class Unread {}
interface Base { get audio(): Audio; }
interface Outputs<T, U = Video> extends Base {
  get text(): T;
  get image(): Image;
  get video(): U;
  static make(): Unread;
}
enum Output { Text(Text); Image(Image); Clip(Clip); Audio(Audio); }
run<K in keyof Outputs<Text, Clip>>(kind: K): Outputs<Text, Clip>[K] = Output;
";
    assert_eq!(
        held(src, &[decl("run")]),
        [
            "type Audio",
            "type Base",
            "type Clip",
            "type Image",
            "type Output",
            "type Outputs",
            "type Text",
            "type Video",
            "run()"
        ]
    );
    let ir = text::parse(&format!("ir 1;\n{src}")).unwrap();
    let Some(Decl::Member(run)) = ir.items.last() else {
        panic!("a function");
    };
    let sym = Symbols::new(&ir);
    let cx = Context::default().with_tparams(&run.tparams);
    let erased = keyed::erased(&sym, &run.result, &cx);
    assert_eq!(text::print_type(&erased), "Output");
}

/// A `buffer` is also passed as each class it is one of (§7).
#[test]
fn a_buffer_reaches_its_classes() {
    let src = "class ArrayBuffer {}
class ArrayBufferView {}
send(data: buffer);
";
    assert_eq!(
        held(src, &[decl("send")]),
        ["type ArrayBuffer", "type ArrayBufferView", "send()"]
    );
    let with = "with std;\nsend(data: buffer);\n";
    assert_eq!(held(with, &[decl("send")]), ["send()"]);
}

#[test]
fn roots_add_up() {
    let roots = [decl("Unused"), Root::Module("cloudflare:sockets".into())];
    assert_eq!(
        held(WORKER, &roots),
        [
            "type AbortSignal",
            "Unused",
            "\"cloudflare:sockets\".Socket",
            "type \"cloudflare:sockets\".SocketInfo",
            "\"cloudflare:sockets\".connect()",
        ]
    );
    let ir = text::parse(&format!("ir 1;\n{WORKER}")).unwrap();
    let modules = |roots: &[Root]| {
        let surface = surface(&ir, &[], roots);
        Vec::from_iter(surface.modules().into_iter().map(String::from))
    };
    assert_eq!(modules(&roots), ["cloudflare:sockets"]);
    assert_eq!(modules(&[Root::Global]), [""; 0]);
    // A root holds whole what another reached as a type.
    let roots = [
        Root::Module("cloudflare:sockets".into()),
        decl("AbortSignal"),
    ];
    assert_eq!(held(WORKER, &roots)[0], "AbortSignal");
    assert_eq!(
        held(WORKER, &[Root::Module("nope".into())]),
        ["no Module(\"nope\")"]
    );
}

#[test]
fn a_root_is_named() {
    let ir = text::parse(&format!("ir 1;\n{WORKER}")).unwrap();
    assert_eq!(Root::named("tw:js/global", &ir), Root::Global);
    assert_eq!(
        Root::named("cloudflare:sockets", &ir),
        Root::Module("cloudflare:sockets".into())
    );
    assert_eq!(Root::named("Request", &ir), decl("Request"));
    assert_eq!(Root::named("a.b", &ir), decl("a.b"));
    assert_eq!(
        Root::named("\"cloudflare:sockets\".Socket", &ir),
        Root::Decl(Path::in_module("cloudflare:sockets", ["Socket"]))
    );
    assert_eq!(
        Root::named(".Request", &ir),
        Root::Decl(Path::rooted(["Request"]))
    );
}

/// A struct is a type alone (§4): held, it holds what its fields name, as
/// an alias holds what it is, and it is reached wherever it is named.
#[test]
fn a_struct_reaches_its_fields() {
    let src = "class A {}
class B { static make(): B; }
class Unused {}
class Box<T> {}
struct Point { a: A; next: Box<Point>?; }
struct Line { from: Point; tags: arr<(B, u8)>; }
enum Shape { Dot(Point); Num(f64); }
type Pts = arr<Point>;
root(l: Line);
";
    assert_eq!(held(src, &[decl("Point")]), ["type A", "type Box", "Point"]);
    assert_eq!(
        held(src, &[decl("Line")]),
        ["type A", "type B", "type Box", "Line", "type Point"]
    );
    assert_eq!(
        held(src, &[decl("root")]),
        [
            "type A",
            "type B",
            "type Box",
            "type Line",
            "type Point",
            "root()"
        ]
    );
    let reached = |member: &str| {
        let mut held = held(&format!("{src}{member}"), &[decl("at")]);
        held.retain(|h| h.starts_with("type ") && h != "type A" && h != "type Box");
        held
    };
    for member in [
        "at(p: Point);",
        "at(): Point?;",
        "at(ps: arr<Point>);",
        "at(t: (u8, Point));",
        "at(): future<Point>;",
        "at(f: fn(Point));",
        "at(): Box<Point>;",
        "at<T = Point>(t: T);",
        "interface at { get p(): Point; }",
    ] {
        assert_eq!(reached(member), ["type Point"], "{member}");
    }
    assert_eq!(reached("at(s: Shape);"), ["type Point", "type Shape"]);
    assert_eq!(reached("at(ps: Pts);"), ["type Point", "type Pts"]);
    // A module exports it as a type, and holds a local one it reaches.
    let src = r#"class A {}
module "m" {
  struct Size { w: u32; of: A; }
  struct Local { s: Size; }
  struct Unused { n: u8; }
  resize(l: Local): Size;
  export { Size, resize };
}
"#;
    assert_eq!(
        held(src, &[Root::Module("m".into())]),
        ["type A", "type \"m\".Local", "\"m\".Size", "\"m\".resize()"]
    );
}
