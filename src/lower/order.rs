//! An enum's arms are tested in the order they're declared (IR.md §8), and
//! a union's arms are unordered. So the enum of a union lists its arms as
//! the union is written, except that an arm is moved ahead of an earlier
//! one whose test would take its values: a class ahead of an interface, a
//! literal ahead of `str`, an interface with a test ahead of a class it
//! extends, and a class, an array or a function ahead of a test for
//! properties being there, which names no class.

use std::collections::HashMap;

use ts_gen_abi::enums::{self, Flat};
use ts_gen_abi::instance::{self, Alt};
use ts_gen_abi::ir::{self as abi, JsEntries};
use ts_gen_abi::key::Keys;
use ts_gen_abi::resolve::{Context, Location, Symbols, Target, TypeDecl};

/// What an arm's test passes (IR.md §8, "Arm tests").
enum Test {
    /// A unit arm with no literal, which no value is read as.
    Nothing,
    /// `=== lit`, by the `typeof` of its literal.
    Literal(&'static str),
    /// A class or an `instance`, by what it tests for, and what each
    /// value it is for passes: those of an interface told by the
    /// properties it adds are a class's it extends too.
    Instance(Vec<Alt>, Vec<Alt>),
    /// A typed array.
    View,
    /// An array, a tuple, a function or a thenable.
    Nominal,
    Buffer,
    /// Any object: an interface with no `instance`.
    Object,
    Str,
    /// A number: `typeof` and its scalar's range.
    Number,
    /// Any other `typeof`.
    Primitive,
    Any,
    /// A nested enum, by the arms it tests in order.
    Enum(Vec<Test>),
}

/// Whether `a` passes values that `b`, the narrower test, is for.
fn takes(symbols: &Symbols<'_>, a: &Test, b: &Test) -> bool {
    use instance::open;
    use Test::*;
    match (a, b) {
        (Enum(arms), b) => arms.iter().any(|a| takes(symbols, a, b)),
        (a, Enum(arms)) => arms.iter().any(|b| takes(symbols, a, b)),
        (Nothing, _) | (_, Nothing) | (Any, Any) => false,
        (Any, _) => true,
        (Object, Instance(..) | View | Nominal | Buffer) => true,
        // Properties that are there in any object, an array or a
        // function too.
        (Instance(a, _), View | Nominal | Buffer) => open(a),
        // The class of a view, or of the buffer itself.
        (Buffer, Instance(b, _)) => {
            let view = |head| instance::is_buffer(symbols, head);
            b.iter().any(|b| b.head.as_ref().is_some_and(view))
        }
        (Buffer, View) => true,
        (Str, Literal("string")) | (Number, Literal("number")) => true,
        (Instance(a, of_a), Instance(b, of_b)) => instance::takes(symbols, a, of_a, b, of_b),
        _ => false,
    }
}

/// Whether `b` is listed ahead of the buffer `a` with no value of its
/// own to lose to it: a class that is no view's, or a property `===` a
/// literal. Either order reads both, and this one is the order's where
/// no test that does take values has the buffer tested first.
fn follows(a: &Test, b: &Test) -> bool {
    use Test::*;
    match (a, b) {
        (Enum(arms), b) => arms.iter().any(|a| follows(a, b)),
        (a, Enum(arms)) => arms.iter().any(|b| follows(a, b)),
        (Buffer, Instance(b, _)) => !instance::open(b),
        _ => false,
    }
}

struct Tests<'a> {
    symbols: &'a Symbols<'a>,
}

impl<'a> Tests<'a> {
    fn arm(&self, a: &abi::Arm, cx: &Context<'_>, open: &mut Vec<*const abi::Enum>) -> Test {
        if a.meta.attrs.fallback {
            return Test::Any;
        }
        if let Some(preds) = a.meta.attrs.js.instance() {
            return match instance::alts(self.symbols, preds, cx) {
                // Its values are still its payload's: those of what an
                // interface it holds extends.
                Some(alts) => {
                    let held = instance::held_in(self.symbols, &alts, &a.payload, cx);
                    Test::Instance(alts, held)
                }
                None => Test::Nominal,
            };
        }
        if a.payload.is_empty() {
            return match a.meta.attrs.js.literal() {
                Some(abi::Literal::Str(_)) => Test::Literal("string"),
                Some(abi::Literal::Int(_) | abi::Literal::Float(_)) => Test::Literal("number"),
                Some(_) => Test::Literal("boolean"),
                None => Test::Nothing,
            };
        }
        match a.payload.as_slice() {
            [t] => self.ty(t, cx, open),
            // Several fields are a tuple.
            _ => Test::Nominal,
        }
    }

    fn ty(&self, t: &abi::Type, cx: &Context<'_>, open: &mut Vec<*const abi::Enum>) -> Test {
        use abi::Type as T;
        // An empty beside the value is no other arm's.
        let mut t = self.symbols.head(t, cx);
        while let T::Nullable(inner, _) = t {
            t = self.symbols.head(&inner, cx);
        }
        match t {
            T::Vec(_) | T::VecBox(_) => Test::View,
            T::Array(_)
            | T::ArrBox(_)
            | T::Tuple(_)
            | T::TupleBox(_)
            | T::Fn(_)
            | T::Future(..) => Test::Nominal,
            T::Buffer => Test::Buffer,
            T::Str | T::StrBox => Test::Str,
            T::Any => Test::Any,
            T::Scalar(s) | T::ScalarBox(s)
                if !matches!(s, abi::Scalar::Bool | abi::Scalar::I64 | abi::Scalar::U64) =>
            {
                Test::Number
            }
            T::Named(r) => match self.symbols.resolve(&r.path, cx) {
                Some(Target::TypeParam | Target::Assoc) => Test::Any,
                Some(Target::Decl(loc, TypeDecl::Class(_))) => {
                    if loc.module.is_none() && loc.path == [ts_gen_abi::layout::SYMBOL] {
                        return Test::Primitive;
                    }
                    match instance::of_arm(self.symbols, &r.path, cx) {
                        // An interface's test needn't name what it
                        // extends, a class or an interface with a test:
                        // its values are known for theirs by that.
                        Some(alts) => {
                            let held = instance::held(self.symbols, &r.path, cx);
                            Test::Instance(alts.clone(), held.unwrap_or(alts))
                        }
                        None => Test::Object,
                    }
                }
                Some(Target::Decl(_, TypeDecl::Enum(_))) => {
                    match enums::carrier(self.symbols, &r.path, cx) {
                        Some(_) => Test::Primitive,
                        None => self.nested(&r.path, cx, open),
                    }
                }
                _ => Test::Object,
            },
            _ => Test::Primitive,
        }
    }

    /// The arms of the enum at `path`, as it tests them. One being walked
    /// already takes nothing more.
    fn nested(&self, path: &abi::Path, cx: &Context<'_>, open: &mut Vec<*const abi::Enum>) -> Test {
        let Some(e) = enums::resolve(self.symbols, path, cx) else {
            return Test::Object;
        };
        let decl: *const abi::Enum = e.decl;
        if open.contains(&decl) {
            return Test::Nothing;
        }
        let Ok(flat) = enums::flatten(self.symbols, e) else {
            return Test::Nothing;
        };
        open.push(decl);
        let arms = flat
            .discrimination
            .iter()
            .map(|&i| self.arm(flat.arms[i].arm, &flat.arms[i].context(), open))
            .collect();
        open.pop();
        Test::Enum(arms)
    }
}

/// Lists `y` after each arm that is tested first, as written.
fn visit(
    y: usize,
    first: &dyn Fn(usize, usize) -> bool,
    seen: &mut Vec<bool>,
    order: &mut Vec<usize>,
) {
    if std::mem::replace(&mut seen[y], true) {
        return;
    }
    for x in 0..seen.len() {
        if first(x, y) {
            visit(x, first, seen, order);
        }
    }
    order.push(y);
}

/// The order arms of the tests `of` are listed in, as indices into them.
fn sequence(symbols: &Symbols<'_>, of: &[Test]) -> Vec<usize> {
    let n = of.len();
    let takes = |x: usize, y: usize| takes(symbols, &of[x], &of[y]);
    // `x` is tested first: `y` takes values that are its, and not the
    // other way round too.
    let mut ahead: Vec<Vec<bool>> = (0..n)
        .map(|x| (0..n).map(|y| takes(y, x) && !takes(x, y)).collect())
        .collect();
    // An arm a buffer only follows is listed first where that sets no
    // arm ahead of one it is tested after, through the arms between: an
    // interface told by what it adds follows the buffer, and is ahead of
    // the class it extends.
    let follows = |x: usize, y: usize| takes(x, y) || follows(&of[x], &of[y]);
    let kept: Vec<(usize, usize)> = (0..n)
        .flat_map(|x| (0..n).map(move |y| (x, y)))
        .filter(|&(x, y)| !ahead[x][y] && follows(y, x) && !follows(x, y))
        .collect();
    if !kept.is_empty() {
        let mut reach = ahead.clone();
        for k in 0..n {
            for x in 0..n {
                for y in 0..n {
                    reach[x][y] |= reach[x][k] && reach[k][y];
                }
            }
        }
        for (x, y) in kept {
            if reach[y][x] {
                continue;
            }
            ahead[x][y] = true;
            for a in 0..n {
                for b in 0..n {
                    reach[a][b] |= (a == x || reach[a][x]) && (b == y || reach[y][b]);
                }
            }
        }
    }
    let first = |x: usize, y: usize| ahead[x][y];
    let (mut seen, mut order) = (vec![false; n], Vec::with_capacity(n));
    for y in 0..n {
        visit(y, &first, &mut seen, &mut order);
    }
    order
}

/// The discrimination order of `flat` once [`arms`] has listed its own
/// arms: what a union that is yet to be declared an enum is tested in.
pub(super) fn tested(symbols: &Symbols<'_>, flat: &Flat<'_>) -> Vec<usize> {
    let tests = Tests { symbols };
    let own = |&i: &usize| {
        let a = &flat.arms[i];
        !a.is_fallback() && std::ptr::eq(a.owner.decl, flat.this.decl)
    };
    let at: Vec<usize> = flat.discrimination.iter().copied().filter(own).collect();
    let of: Vec<Test> = at
        .iter()
        .map(|&i| {
            let a = &flat.arms[i];
            let open = &mut vec![flat.this.decl as *const abi::Enum];
            tests.arm(a.arm, &a.context(), open)
        })
        .collect();
    let mut out = flat.discrimination.clone();
    let slots: Vec<usize> = (0..out.len()).filter(|&k| at.contains(&out[k])).collect();
    for (slot, k) in slots.into_iter().zip(sequence(symbols, &of)) {
        out[slot] = at[k];
    }
    out
}

/// Lists each enum's arms in an order that reads every one, and gives a
/// warning for each pair no order does: two nested enums that each hold an
/// arm the other's takes.
pub(super) fn arms(ir: &mut abi::Ir, libs: &[abi::Ir]) -> Vec<String> {
    let mut warnings = Vec::new();
    // The arms each enum's tests order, and the order they take.
    let mut moved: HashMap<Location, (Vec<usize>, Vec<usize>)> = HashMap::new();
    {
        let libs: Vec<&abi::Ir> = libs.iter().collect();
        let keys = Keys::with_libs(ir, &libs);
        let tests = Tests {
            symbols: &keys.symbols,
        };
        let mut all = Vec::new();
        collect(&ir.items, None, &mut Vec::new(), &mut all);
        for (loc, e) in all {
            if e.carrier.is_some() {
                continue;
            }
            // An alias has no test, and the `@fallback` is last.
            let at: Vec<usize> = (0..e.arms.len())
                .filter(|&i| {
                    let a = &e.arms[i];
                    !a.meta.attrs.fallback && !matches!(a.value, Some(abi::ArmValue::Alias(_)))
                })
                .collect();
            let cx = loc.context();
            let of: Vec<Test> = at
                .iter()
                .map(|&i| tests.arm(&e.arms[i], &cx, &mut vec![e as *const abi::Enum]))
                .collect();
            let order = sequence(tests.symbols, &of);
            for (k, &x) in order.iter().enumerate() {
                for &y in &order[k + 1..] {
                    if takes(tests.symbols, &of[x], &of[y]) {
                        warnings.push(format!(
                            "`{}`: arm `{}` is tested before `{}` and takes values that are its, and no order reads both",
                            ts_gen_abi::key::location(&loc),
                            e.arms[at[x]].name,
                            e.arms[at[y]].name,
                        ));
                    }
                }
            }
            if order.iter().enumerate().any(|(k, &x)| k != x) {
                let order = order.into_iter().map(|k| at[k]).collect();
                moved.insert(loc, (at, order));
            }
        }
    }
    enums(&mut ir.items, None, &mut Vec::new(), &mut |loc, e| {
        if let Some((at, order)) = moved.get(loc) {
            let arms: Vec<abi::Arm> = order.iter().map(|&i| e.arms[i].clone()).collect();
            for (&slot, arm) in at.iter().zip(arms) {
                e.arms[slot] = arm;
            }
        }
    });
    warnings
}

pub(super) fn collect<'a>(
    items: &'a [abi::Decl],
    module: Option<&str>,
    ns: &mut Vec<String>,
    out: &mut Vec<(Location, &'a abi::Enum)>,
) {
    for d in items {
        match d {
            abi::Decl::Namespace(n) => {
                ns.push(n.name.clone());
                collect(&n.items, module, ns, out);
                ns.pop();
            }
            abi::Decl::Module(m) => collect(&m.items, Some(&m.spec), &mut Vec::new(), out),
            abi::Decl::Enum(e) => {
                let mut path = ns.clone();
                path.push(e.name.clone());
                out.push((
                    Location {
                        module: module.map(str::to_string),
                        path,
                    },
                    e,
                ));
            }
            abi::Decl::Class(_) | abi::Decl::Member(_) | abi::Decl::Alias(_) => {}
        }
    }
}

pub(super) fn enums(
    items: &mut [abi::Decl],
    module: Option<&str>,
    ns: &mut Vec<String>,
    f: &mut impl FnMut(&Location, &mut abi::Enum),
) {
    for d in items {
        match d {
            abi::Decl::Namespace(n) => {
                ns.push(n.name.clone());
                enums(&mut n.items, module, ns, f);
                ns.pop();
            }
            abi::Decl::Module(m) => {
                let spec = m.spec.clone();
                enums(&mut m.items, Some(&spec), &mut Vec::new(), f)
            }
            abi::Decl::Enum(e) => {
                let mut path = ns.clone();
                path.push(e.name.clone());
                let loc = Location {
                    module: module.map(str::to_string),
                    path,
                };
                f(&loc, e)
            }
            abi::Decl::Class(_) | abi::Decl::Member(_) | abi::Decl::Alias(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ordered(src: &str) -> (abi::Ir, Vec<String>) {
        let mut ir = ts_gen_abi::text::parse(&format!("ir 1;\n{src}")).unwrap();
        let warnings = arms(&mut ir, &[]);
        (ir, warnings)
    }

    fn names(ir: &abi::Ir, name: &str) -> Vec<String> {
        let mut all = Vec::new();
        collect(&ir.items, None, &mut Vec::new(), &mut all);
        let (_, e) = all.iter().find(|(_, e)| e.name == name).unwrap();
        e.arms.iter().map(|a| a.name.clone()).collect()
    }

    #[test]
    fn an_arm_is_listed_ahead_of_one_that_takes_its_values() {
        let (ir, warnings) = ordered(
            "interface ArrayBufferView {}\nclass Blob {}\nclass ReadableStream {}\n\
             enum BodyInit { Str(str); ArrayBufferView(ArrayBufferView); Blob(Blob); Bytes(u8[]); \
             @js(\"none\") None; Any(Any); Stream(ReadableStream); Pair(u32, str); }\n\
             enum Apart { Str(str); Blob(Blob); Num(f64); Stream(ReadableStream); }\n\
             enum Unread { Name(str?!); Num(u32); Text(str); Empty; }\n\
             enum Rest { Any(Any); Blob(Blob); @fallback Other(Any); }\n\
             enum Idle { Any(Any); Empty; }",
        );
        // A literal ahead of `str`, the classes and nominal tests ahead of
        // the interface, and `Any` last. `str` stays where it's written.
        assert_eq!(
            names(&ir, "BodyInit"),
            [
                "None",
                "Str",
                "Blob",
                "Bytes",
                "Stream",
                "Pair",
                "ArrayBufferView",
                "Any"
            ]
        );
        // Tests that share no value keep the order written.
        assert_eq!(names(&ir, "Apart"), ["Str", "Blob", "Num", "Stream"]);
        // So do an empty beside a value, and a unit arm with no literal,
        // which is never read.
        assert_eq!(names(&ir, "Unread"), ["Name", "Num", "Text", "Empty"]);
        assert_eq!(names(&ir, "Rest"), ["Blob", "Any", "Other"]);
        assert_eq!(names(&ir, "Idle"), ["Any", "Empty"]);
        assert_eq!(warnings, [] as [&str; 0]);
    }

    #[test]
    fn a_test_that_narrows_another_is_listed_first() {
        let (ir, _) = ordered(
            "class Shape {}\nclass Round extends Shape {}\nclass Ball extends Round {}\ninterface Plain {}\n\
             @js(instance = Shape[sides = 4]) interface Square extends Shape {}\n\
             @js(instance = Square[color = \"red\"]) interface Red extends Square {}\n\
             @js(instance = [kind = \"ok\"]) interface Ok {}\n\
             @js(instance = Shape[kind = \"ok\"] | Round) interface Either {}\n\
             enum Thing { Plain(Plain); Shape(Shape); Square(Square); Ok(Ok); Red(Red); \
             @js(instance = [a = 1, b = 2, c = 3] | [a = 0]) Tagged(Plain); N(f64); }\n\
             enum Classes { Shape(Shape); Many(arr<f64>); Round(Round); Plain(Plain); Ball(Ball); }\n\
             enum Apart { Round(Round); Square(Square); }\n\
             enum Alts { Ok(Ok); Either(Either); Shape(Shape); Ball(Ball); }",
        );
        assert_eq!(
            names(&ir, "Thing"),
            ["Red", "Square", "Shape", "Ok", "Tagged", "Plain", "N"]
        );
        assert_eq!(
            names(&ir, "Classes"),
            ["Ball", "Round", "Shape", "Many", "Plain"]
        );
        // Neither a subclass nor a test of properties narrows the other.
        assert_eq!(names(&ir, "Apart"), ["Round", "Square"]);
        // Every alternative has to pass the other test: `Either` narrows
        // `Shape` alone, and `Ball` narrows both.
        assert_eq!(names(&ir, "Alts"), ["Ok", "Ball", "Either", "Shape"]);
    }

    #[test]
    fn a_class_is_listed_ahead_of_an_interface_that_extends_it() {
        let (ir, warnings) = ordered(
            "class Shape {}\ninterface Solid extends Shape {}\n\
             enum Either { Solid(Solid); Shape(Shape); }",
        );
        // The interface is tested as any object, so the class's arm is
        // read only ahead of it. What it then takes of the interface's is
        // a read's to warn of (`union::indistinct`).
        assert_eq!(names(&ir, "Either"), ["Shape", "Solid"]);
        assert_eq!(warnings, [] as [&str; 0]);
    }

    #[test]
    fn an_interface_is_listed_ahead_of_the_class_its_values_are_of() {
        let (ir, warnings) = ordered(
            "class Shape {}\nclass Round extends Shape {}\nclass Blob {}\ninterface Plain {}\n\
             @js(instance = [volume]) interface Cube extends Shape {}\n\
             @js(instance = Cube[lid]) interface Box extends Cube {}\n\
             @js(instance = [volume]) interface Sized {}\n\
             enum Sizes { Shape(Shape); Plain(Plain); Cube(Cube); Blob(Blob); Box(Box); }\n\
             enum Apart { Round(Round); Cube(Cube); Sized(Sized); Blob(Blob); }",
        );
        // Its test names no class, and each of its values is the class's:
        // the class's arm would take them. Another class's has none of
        // them, and is tested first.
        assert_eq!(
            names(&ir, "Sizes"),
            ["Blob", "Box", "Cube", "Shape", "Plain"]
        );
        // A subclass takes only some of them, and an interface of the
        // same test that extends no class is no narrower.
        assert_eq!(names(&ir, "Apart"), ["Round", "Blob", "Cube", "Sized"]);
        assert_eq!(warnings, [] as [&str; 0]);
    }

    #[test]
    fn a_test_of_properties_being_there_follows_the_arms_it_could_take_the_values_of() {
        let (ir, warnings) = ordered(
            "class Base {}\nclass Sub extends Base {}\nclass Response {}\ninterface Plain {}\n\
             @js(instance = [body, bodyUsed]) interface Body extends Base {}\n\
             @js(instance = [kind = \"ok\"]) interface Ok {}\n\
             @js(instance = Ok[code]) interface Coded extends Ok {}\n\
             @js(instance = Base[sides = 4]) interface Square extends Base {}\n\
             @js(instance = Base[ok = true] | [status]) interface Either {}\n\
             enum Mixed { Body(Body); Response(Response); }\n\
             enum Written { Response(Response); Body(Body); }\n\
             enum Own { Body(Body); Base(Base); Response(Response); Sub(Sub); }\n\
             enum Kinds { Body(Body); Call(fn()); List(arr<str>); Later(future<str>); \
             Bytes(u8[]); Pair(u32, str); Buf(buffer); Text(str); Plain(Plain); }\n\
             enum Tagged { Ok(Ok); Response(Response); Square(Square); }\n\
             enum Lits { Ok(Ok); Call(fn()); Coded(Coded); List(arr<str>); Bytes(u8[]); \
             Buf(buffer); Plain(Plain); }\n\
             enum Beside { Ok(Ok); Body(Body); Response(Response); }\n\
             enum Named { Either(Either); Response(Response); Body(Body); }",
        );
        // A `Response` has a `body` too, and is no `Body`: a class's arm
        // is tested ahead of properties any object may have.
        assert_eq!(names(&ir, "Mixed"), ["Response", "Body"]);
        assert_eq!(names(&ir, "Written"), ["Response", "Body"]);
        // The class its values are of still follows it, and a subclass of
        // that one is no arm of its values.
        assert_eq!(names(&ir, "Own"), ["Response", "Sub", "Body", "Base"]);
        // So is an array, a function, a thenable, a view and a buffer.
        assert_eq!(
            names(&ir, "Kinds"),
            ["Call", "List", "Later", "Bytes", "Pair", "Buf", "Body", "Text", "Plain"]
        );
        // A property that is `===` a literal isn't one of any object: its
        // test stays where it's written, among classes, arrays, functions
        // and views, and ahead of a buffer, with or without a property
        // that is only there.
        assert_eq!(names(&ir, "Tagged"), ["Ok", "Response", "Square"]);
        assert_eq!(
            names(&ir, "Lits"),
            ["Coded", "Ok", "Call", "List", "Bytes", "Buf", "Plain"]
        );
        assert_eq!(names(&ir, "Beside"), ["Ok", "Response", "Body"]);
        // One that names a class in an alternative stays as written.
        assert_eq!(names(&ir, "Named"), ["Either", "Response", "Body"]);
        assert_eq!(warnings, [] as [&str; 0]);
    }

    #[test]
    fn an_interface_told_by_a_literal_is_listed_ahead_of_what_its_values_are_of() {
        let (ir, warnings) = ordered(
            "class Base {}\nclass Sub extends Base {}\nclass Response {}\n\
             interface Mid extends Base {}\n\
             @js(instance = [kind = \"far\"]) interface Far extends Mid {}\n\
             @js(instance = [code, statusCode]) interface Stream extends Base {}\n\
             @js(instance = Stream[name = \"Internal\"]) interface Internal extends Stream {}\n\
             enum Reached { Base(Base); Far(Far); }\n\
             enum Thrown { Base(Base); Stream(Stream); Internal(Internal); }\n\
             enum Under { Base(Base); Internal(Internal); }\n\
             enum Apart { Sub(Sub); Far(Far); Response(Response); Internal(Internal); }",
        );
        // Each of its values is the class's it extends, through an
        // interface with no test or one told by what it adds, though its
        // own test names neither: after the class's arm it is never read.
        assert_eq!(names(&ir, "Reached"), ["Far", "Base"]);
        assert_eq!(names(&ir, "Thrown"), ["Internal", "Stream", "Base"]);
        assert_eq!(names(&ir, "Under"), ["Internal", "Base"]);
        // A subclass and another class take none of them for sure, and
        // stay where they're written.
        assert_eq!(names(&ir, "Apart"), ["Sub", "Far", "Response", "Internal"]);
        assert_eq!(warnings, [] as [&str; 0]);
    }

    #[test]
    fn a_buffer_is_tested_between_an_interface_told_by_what_it_adds_and_its_class() {
        let (ir, warnings) = ordered(
            "class Parcel {}\nclass Blob {}\nclass Uint8Array {}\nclass Chunk extends Uint8Array {}\n\
             @js(instance = [byteLength]) interface Bytes extends Parcel {}\n\
             enum A { Parcel(Parcel); Buf(buffer); Bytes(Bytes); }\n\
             enum B { Bytes(Bytes); Buf(buffer); Parcel(Parcel); }\n\
             enum C { Buf(buffer); Parcel(Parcel); Bytes(Bytes); }\n\
             enum Beside { Buf(buffer); Blob(Blob); Text(str); Parcel(Parcel); }\n\
             enum Views { Buf(buffer); Blob(Blob); Chunk(Chunk); Bytes(Bytes); Parcel(Parcel); }",
        );
        // A buffer has a `byteLength` too, and is tested ahead of the
        // interface, which is tested ahead of its class: the class is no
        // view's, and has no value the buffer's test takes.
        for name in ["A", "B", "C"] {
            assert_eq!(names(&ir, name), ["Buf", "Bytes", "Parcel"]);
        }
        // With no such interface between them a class is listed ahead
        // of the buffer.
        assert_eq!(names(&ir, "Beside"), ["Blob", "Parcel", "Buf", "Text"]);
        // As is a class with none of the interface's values, and a view's
        // is ahead of it however the others are listed.
        assert_eq!(
            names(&ir, "Views"),
            ["Blob", "Chunk", "Buf", "Bytes", "Parcel"]
        );
        assert_eq!(warnings, [] as [&str; 0]);
    }

    #[test]
    fn an_arm_with_a_test_of_its_own_is_listed_as_what_it_holds_is() {
        let (ir, warnings) = ordered(
            "class Shape {}\nclass Response {}\n\
             @js(instance = [volume]) interface Cube extends Shape {}\n\
             @js(instance = [role = \"user\"]) interface Narrow {}\n\
             @js(instance = [role = \"user\"] | [role = \"assistant\"]) interface Wide {}\n\
             @js(instance = [role = \"user\", type = \"tagged\"]) interface Tagged {}\n\
             enum Told { Wide(Wide); @js(instance = Narrow[content: arr]) Narrow(Narrow); }\n\
             enum Kept { Wide(Wide); Narrow(Narrow); }\n\
             enum Between { @js(instance = Narrow[content: arr]) Narrow(Narrow); Tagged(Tagged); Wide(Wide); }\n\
             enum Classed { Shape(Shape); @js(instance = Cube[lid: bool]) Cube(Cube); Response(Response); }\n\
             enum Plain { Shape(Shape); Cube(Cube); Response(Response); }",
        );
        // A test that asks a property to be of a kind narrows the wider
        // arm's as the payload's own does.
        assert_eq!(names(&ir, "Told"), ["Narrow", "Wide"]);
        assert_eq!(names(&ir, "Kept"), ["Narrow", "Wide"]);
        // It no longer takes what narrows the payload's, and the two
        // stay as they are listed.
        assert_eq!(names(&ir, "Between"), ["Narrow", "Tagged", "Wide"]);
        // Its values are still those of the class its interface extends,
        // and a class's arm is still tested ahead of properties any
        // object may have, of whatever kind.
        assert_eq!(names(&ir, "Classed"), ["Response", "Cube", "Shape"]);
        assert_eq!(names(&ir, "Plain"), ["Response", "Cube", "Shape"]);
        assert_eq!(warnings, [] as [&str; 0]);
    }

    #[test]
    fn a_unit_arm_is_ordered_by_its_instance() {
        let (ir, warnings) = ordered(
            "class Failure {}\nclass Timeout extends Failure {}\n\
             enum Thrown { @js(instance = Failure) Generic; @js(instance = Timeout) Timeout; }",
        );
        assert_eq!(names(&ir, "Thrown"), ["Timeout", "Generic"]);
        assert_eq!(warnings, [] as [&str; 0]);
    }

    #[test]
    fn a_cycle_of_nested_enums_is_warned_of() {
        let (ir, warnings) = ordered(
            "class A {}\nclass A2 extends A {}\nclass B {}\nclass B2 extends B {}\n\
             class C {}\nclass C2 extends C {}\n\
             enum X { A(A); B2(B2); }\nenum Y { B(B); C2(C2); }\nenum Z { C(C); A2(A2); }\n\
             enum Cycle { X(X); Y(Y); Z(Z); }",
        );
        // Each takes a subclass the next holds, so one is tested ahead of
        // the enum it should follow.
        assert_eq!(names(&ir, "Cycle"), ["Y", "Z", "X"]);
        assert_eq!(
            warnings,
            ["`Cycle`: arm `Y` is tested before `X` and takes values that are its, and no order reads both"]
        );
    }

    #[test]
    fn nested_enums_are_ordered_by_the_arms_they_test() {
        let (ir, warnings) = ordered(
            "class Zoned {}\nclass Day {}\ninterface ZonedFields {}\ninterface DayFields {}\n\
             enum Named { Zoned(Zoned); Str(str); }\n\
             enum Fields { ZonedFields(ZonedFields); }\n\
             enum DayLike { Day(Day); DayFields(DayFields); }\n\
             enum ZonedLike { Zoned(Zoned); ZonedFields(ZonedFields); }\n\
             enum OneWay { Fields(Fields); Named(Named); }\n\
             enum Both { ZonedLike(ZonedLike); DayLike(DayLike); }",
        );
        // The enum holding a class is listed ahead of the one whose
        // interface would take it.
        assert_eq!(names(&ir, "OneWay"), ["Named", "Fields"]);
        // Each holds an interface that takes the other's class, so they
        // stay as written.
        assert_eq!(names(&ir, "Both"), ["ZonedLike", "DayLike"]);
        assert_eq!(
            warnings,
            ["`Both`: arm `ZonedLike` is tested before `DayLike` and takes values that are its, and no order reads both"]
        );
    }
}
