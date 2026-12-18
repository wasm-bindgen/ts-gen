//! The `instance` test of a class, an interface or an enum arm (IR.md §4),
//! read through the declarations it names.

use std::collections::HashSet;

use crate::ir::*;
use crate::resolve::{Context, Location, Symbols, TypeDecl};

/// What a value is an `instanceof`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Head {
    /// An IR class, with the lib that declares it.
    Class(Location, Option<usize>),
    /// A path that names no IR class: a JS global.
    Global(Path),
    /// An interface with no `instance`: tested as the JS global of its
    /// name, which is no class to construct.
    Interface(Path),
}

/// One alternative of a test: an instance of `head`, any object when it
/// has none, with each property `===` its literal, of its kind, or `in`
/// the value where it asks neither.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alt {
    pub head: Option<Head>,
    pub props: Vec<(String, Holds<Head>)>,
}

/// One property of an alternative.
pub type Prop = (String, Holds<Head>);

/// `preds`, written in `cx`, as the alternatives a value is tested
/// against: a class or interface with an `instance` of its own stands for
/// that test. `None` when a declaration's test reaches itself.
pub fn alts(symbols: &Symbols<'_>, preds: &[InstancePred], cx: &Context<'_>) -> Option<Vec<Alt>> {
    expand(symbols, preds, cx, &mut Vec::new())
}

/// The test the class or interface `path` names in `cx` gives itself
/// with `instance`: `None` when it has none, and is tested by its kind.
pub fn of_type(symbols: &Symbols<'_>, path: &Path, cx: &Context<'_>) -> Option<Vec<Alt>> {
    let (_, TypeDecl::Class(c)) = symbols.resolve_decl(path, cx)? else {
        return None;
    };
    c.meta.attrs.js.instance()?;
    let pred = InstancePred {
        of: Some(path.clone()),
        props: Vec::new(),
    };
    alts(symbols, &[pred], cx)
}

/// The test of an arm that holds the class or interface `path` names in
/// `cx` (IR.md §8): its `instance`, or else `instanceof` a class. `None`
/// for an interface with neither, which is tested as any object.
pub fn of_arm(symbols: &Symbols<'_>, path: &Path, cx: &Context<'_>) -> Option<Vec<Alt>> {
    if let Some(alts) = of_type(symbols, path, cx) {
        return Some(alts);
    }
    match class(symbols, path, cx) {
        head @ Head::Class(..) => Some(vec![Alt {
            head: Some(head),
            props: Vec::new(),
        }]),
        _ => None,
    }
}

/// What every value of the class or interface `path` names in `cx`
/// passes: its arm's test ([`of_arm`]), and for an interface that of each
/// class and interface it extends as well, which its own test needn't
/// state. `None` where that is any object.
pub fn held(symbols: &Symbols<'_>, path: &Path, cx: &Context<'_>) -> Option<Vec<Alt>> {
    held_at(symbols, path, cx, &mut HashSet::new())
}

/// [`held`], with the interfaces whose tests it has: one reached again,
/// by another of the interfaces that extend it, adds nothing.
fn held_at(
    symbols: &Symbols<'_>,
    path: &Path,
    cx: &Context<'_>,
    seen: &mut HashSet<(Option<usize>, Location)>,
) -> Option<Vec<Alt>> {
    let (Some((loc, TypeDecl::Class(c))), Some(inside)) =
        (symbols.resolve_decl(path, cx), symbols.inside(path, cx))
    else {
        return of_arm(symbols, path, cx);
    };
    if c.kind == ClassKind::Interface && !seen.insert((symbols.lib_of(path, cx), loc)) {
        return None;
    }
    let own = of_arm(symbols, path, cx);
    if c.kind != ClassKind::Interface {
        return own;
    }
    let mut held = own;
    for p in &c.extends {
        if let Some(parent) = held_at(symbols, &p.path, &inside, seen) {
            held = Some(match held {
                Some(held) => both(symbols, &held, &parent),
                None => parent,
            });
        }
    }
    held
}

/// The test of passing `a` and `b`: each pair of their alternatives that
/// one value can pass, as the narrower class of the two with the
/// properties of both, where no property is asked to be two things. `a`
/// where there is none.
fn both(symbols: &Symbols<'_>, a: &[Alt], b: &[Alt]) -> Vec<Alt> {
    let mut out: Vec<Alt> = Vec::new();
    for x in a {
        for y in b {
            let head = match (&x.head, &y.head) {
                (None, h) | (h, None) => h.clone(),
                (Some(xh), Some(yh)) if is_a(symbols, xh, yh, 0) => Some(xh.clone()),
                (Some(xh), Some(yh)) if is_a(symbols, yh, xh, 0) => Some(yh.clone()),
                _ => continue,
            };
            let mut props = x.props.clone();
            for prop in &y.props {
                add(symbols, &mut props, prop);
            }
            let alt = Alt { head, props };
            if !out.contains(&alt) && !empty(symbols, &alt.props) {
                out.push(alt);
            }
        }
    }
    match out.is_empty() {
        true => a.to_vec(),
        false => out,
    }
}

/// What every value of an arm passes whose own test is `own` and whose
/// payload is `payload`, written in `cx` (IR.md §8): its test, and that
/// of the class or interface it holds ([`held`]), which its test needn't
/// name.
pub fn held_in(symbols: &Symbols<'_>, own: &[Alt], payload: &[Type], cx: &Context<'_>) -> Vec<Alt> {
    let of = match payload {
        [t] => match symbols.head(t, cx) {
            Type::Named(r) => held(symbols, &r.path, cx),
            _ => None,
        },
        _ => None,
    };
    match of {
        Some(of) => both(symbols, own, &of),
        None => own.to_vec(),
    }
}

/// The class an error arm's `new` names in `cx` (IR.md §15): an IR
/// class, or else a JS global. An `instance` it may have isn't read.
pub fn class(symbols: &Symbols<'_>, path: &Path, cx: &Context<'_>) -> Head {
    match symbols.resolve_decl(path, cx) {
        Some((loc, TypeDecl::Class(c))) if c.kind == ClassKind::Class => {
            Head::Class(loc, symbols.lib_of(path, cx))
        }
        _ => Head::Global(path.clone()),
    }
}

/// The class an arm with the test `preds` and no `new` constructs: the
/// first alternative's, `None` when it names none, or an interface with
/// no test of its own (IR.md §15).
pub fn constructs(symbols: &Symbols<'_>, preds: &[InstancePred], cx: &Context<'_>) -> Option<Head> {
    alts(symbols, preds, cx)?
        .into_iter()
        .next()?
        .head
        .filter(|h| !matches!(h, Head::Interface(_)))
}

/// Whether every value that passes `a` passes `b`: each alternative of
/// `a` tests for the class of one of `b`'s, or a subclass of it, and for
/// every property that one does. A property that is `===` a literal is
/// `in` the value too, and of the literal's kind; one of a kind is `in`
/// the value. An alternative no value passes, which asks a property to
/// be two things, is no value of `a`.
pub fn implies(symbols: &Symbols<'_>, a: &[Alt], b: &[Alt]) -> bool {
    a.iter().all(|x| {
        empty(symbols, &x.props)
            || b.iter().any(|y| {
                let head = match (&x.head, &y.head) {
                    (_, None) => true,
                    (None, Some(_)) => false,
                    (Some(x), Some(y)) => is_a(symbols, x, y, 0),
                };
                let tested = |(k, is): &Prop| {
                    let asks = |(xk, xis): &Prop| xk == k && holds(symbols, xis, is);
                    x.props.iter().any(asks)
                };
                head && y.props.iter().all(tested)
            })
    })
}

/// Whether no value passes `props`: one of them is asked to be two
/// things.
fn empty(symbols: &Symbols<'_>, props: &[Prop]) -> bool {
    props.iter().enumerate().any(|(i, (k, is))| {
        let other = |(xk, xis): &Prop| xk == k && excludes(symbols, is, xis);
        props[i + 1..].iter().any(other)
    })
}

/// Whether a property that passes `x` passes `y`.
fn holds(symbols: &Symbols<'_>, x: &Holds<Head>, y: &Holds<Head>) -> bool {
    match (x, y) {
        (_, Holds::There) => true,
        (Holds::Lit(l), Holds::Kind(k)) => PropKind::of_literal(l).as_ref() == Some(k),
        (Holds::Kind(PropKind::Class(x)), Holds::Kind(PropKind::Class(y))) => {
            is_a(symbols, x, y, 0)
        }
        _ => x == y,
    }
}

/// Whether no property passes both `x` and `y`: two literals, a literal
/// and a kind it isn't of, or two kinds no value is both of. An array
/// may be a class's instance, and one class's another's.
pub fn excludes(symbols: &Symbols<'_>, x: &Holds<Head>, y: &Holds<Head>) -> bool {
    use PropKind::{Array, Class};
    match (x, y) {
        (Holds::There, _) | (_, Holds::There) => false,
        (Holds::Lit(x), Holds::Lit(y)) => x != y,
        (Holds::Kind(Array | Class(_)), Holds::Kind(Array | Class(_))) => false,
        (Holds::Kind(x), Holds::Kind(y)) => x != y,
        (Holds::Lit(_), Holds::Kind(_)) => !holds(symbols, x, y),
        (Holds::Kind(_), Holds::Lit(_)) => !holds(symbols, y, x),
    }
}

/// Whether `alts` tests for nothing but properties being there, in any
/// object, whatever kind each holds: one of a class it doesn't name may
/// have them, as a `Response` has a `body` too. A property `===` a
/// literal is no such test.
pub fn open(alts: &[Alt]) -> bool {
    let there = |a: &Alt| {
        let lit = |(_, is): &Prop| matches!(is, Holds::Lit(_));
        a.head.is_none() && !a.props.iter().any(lit)
    };
    alts.iter().all(there)
}

/// Whether a value of the class `head` is a `buffer`'s too (IR.md §8):
/// the class is `ArrayBuffer` or a view of one, a typed array or a
/// `DataView`, or it extends one of them.
pub fn is_buffer(symbols: &Symbols<'_>, head: &Head) -> bool {
    buffer_at(symbols, head, 0)
}

fn buffer_at(symbols: &Symbols<'_>, head: &Head, depth: usize) -> bool {
    let named = |name: &str| {
        let view = |s: Scalar| s.typed_array() == Some(name);
        matches!(name, "ArrayBuffer" | "DataView" | "Uint8ClampedArray")
            || Scalar::ALL.into_iter().any(view)
    };
    let (loc, lib) = match head {
        Head::Class(loc, lib) => (loc, lib),
        Head::Global(path) => return matches!(path.segments.as_slice(), [name] if named(name)),
        Head::Interface(_) => return false,
    };
    if loc.module.is_none() && matches!(loc.path.as_slice(), [name] if named(name)) {
        return true;
    }
    let cx = Context {
        lib: *lib,
        ..Context::default()
    };
    let path = loc.absolute();
    let (Some((_, TypeDecl::Class(c))), Some(inside)) =
        (symbols.resolve_decl(&path, &cx), symbols.inside(&path, &cx))
    else {
        return false;
    };
    depth < 32
        && c.extends
            .iter()
            .any(|p| buffer_at(symbols, &class(symbols, &p.path, &inside), depth + 1))
}

/// Whether the test `a` passes values the arm of `b` is for, `b` being
/// the narrower, so that `b` is tested first: `of_a` and `of_b` are what
/// every value of each arm passes ([`held`]). It passes them all
/// ([`implies`]), or, [`open`] where `b` names a class, may pass some.
/// Not where each value `a` is for passes `b`: then `b` is the wider, or
/// the two are one test and no order tells them apart.
pub fn takes(symbols: &Symbols<'_>, a: &[Alt], of_a: &[Alt], b: &[Alt], of_b: &[Alt]) -> bool {
    let classed = b.iter().any(|y| y.head.is_some());
    !implies(symbols, of_a, b) && (implies(symbols, of_b, a) || open(a) && classed)
}

fn is_a(symbols: &Symbols<'_>, sub: &Head, sup: &Head, depth: usize) -> bool {
    if sub == sup {
        return true;
    }
    let (Head::Class(loc, lib), Head::Class(..)) = (sub, sup) else {
        return false;
    };
    let cx = Context {
        lib: *lib,
        ..Context::default()
    };
    let path = loc.absolute();
    let (Some((_, TypeDecl::Class(c))), Some(inside)) =
        (symbols.resolve_decl(&path, &cx), symbols.inside(&path, &cx))
    else {
        return false;
    };
    depth < 32
        && c.extends.iter().any(|p| {
            let parent = class(symbols, &p.path, &inside);
            matches!(parent, Head::Class(..)) && is_a(symbols, &parent, sup, depth + 1)
        })
}

fn head_name(h: &Head) -> String {
    match h {
        Head::Class(loc, _) => crate::key::location(loc),
        Head::Global(p) | Head::Interface(p) => p.segments.join("."),
    }
}

/// A test as it's written, for telling two apart.
pub fn spell(alts: &[Alt]) -> String {
    let alts: Vec<String> = alts
        .iter()
        .map(|a| {
            let mut s = a.head.as_ref().map(head_name).unwrap_or_default();
            if !a.props.is_empty() {
                let props: Vec<String> = a
                    .props
                    .iter()
                    .map(|(k, holds)| crate::text::prop(k, holds, &head_name))
                    .collect();
                s.push_str(&format!("[{}]", props.join(", ")));
            }
            s
        })
        .collect();
    alts.join(" | ")
}

/// What holds of a value that passes `alt`, as a warning says it: the
/// literals its properties hold and the kinds they are of (``its `role`
/// is "user"``, ``its `content` is an array``), or else the test as it's
/// written.
pub fn describe(alt: &Alt) -> String {
    let literals: Option<Vec<String>> = alt
        .props
        .iter()
        .map(|(name, holds)| {
            let is = match holds {
                Holds::There => return None,
                Holds::Lit(l) => crate::text::literal(l),
                Holds::Kind(PropKind::Str) => "a string".into(),
                Holds::Kind(PropKind::Number) => "a number".into(),
                Holds::Kind(PropKind::Bool) => "a boolean".into(),
                Holds::Kind(PropKind::BigInt) => "a bigint".into(),
                Holds::Kind(PropKind::Array) => "an array".into(),
                Holds::Kind(PropKind::Class(c)) => format!("a `{}`", head_name(c)),
            };
            Some(format!("`{name}` is {is}"))
        })
        .collect();
    match literals {
        Some(literals) if alt.head.is_none() && !literals.is_empty() => {
            format!("its {}", literals.join(" and "))
        }
        _ => format!("it passes `{}`", spell(std::slice::from_ref(alt))),
    }
}

/// Adds `prop` to the properties one alternative tests: once, and no
/// test of the property that another of them states, as one `===` a
/// literal is there and of the literal's kind.
fn add(symbols: &Symbols<'_>, props: &mut Vec<Prop>, prop: &Prop) {
    let (k, is) = prop;
    if props
        .iter()
        .any(|(pk, pis)| pk == k && holds(symbols, pis, is))
    {
        return;
    }
    props.retain(|(pk, pis)| pk != k || !holds(symbols, is, pis));
    props.push(prop.clone());
}

/// A property as a test reads it: the class of a kind as what its path
/// names in `cx`, an IR class or else a JS global.
fn read(symbols: &Symbols<'_>, (k, holds): &(String, Holds), cx: &Context<'_>) -> Prop {
    let holds = match holds {
        Holds::There => Holds::There,
        Holds::Lit(l) => Holds::Lit(l.clone()),
        Holds::Kind(PropKind::Class(path)) => {
            Holds::Kind(PropKind::Class(class(symbols, path, cx)))
        }
        Holds::Kind(PropKind::Str) => Holds::Kind(PropKind::Str),
        Holds::Kind(PropKind::Number) => Holds::Kind(PropKind::Number),
        Holds::Kind(PropKind::Bool) => Holds::Kind(PropKind::Bool),
        Holds::Kind(PropKind::BigInt) => Holds::Kind(PropKind::BigInt),
        Holds::Kind(PropKind::Array) => Holds::Kind(PropKind::Array),
    };
    (k.clone(), holds)
}

type Seen = Vec<(Option<usize>, Location)>;

fn expand(
    symbols: &Symbols<'_>,
    preds: &[InstancePred],
    cx: &Context<'_>,
    stack: &mut Seen,
) -> Option<Vec<Alt>> {
    let mut out: Vec<Alt> = Vec::new();
    for p in preds {
        let heads = match &p.of {
            None => vec![Alt {
                head: None,
                props: Vec::new(),
            }],
            Some(path) => head(symbols, path, cx, stack)?,
        };
        for mut a in heads {
            for prop in &p.props {
                add(symbols, &mut a.props, &read(symbols, prop, cx));
            }
            if !out.contains(&a) {
                out.push(a);
            }
        }
    }
    Some(out)
}

fn head(
    symbols: &Symbols<'_>,
    path: &Path,
    cx: &Context<'_>,
    stack: &mut Seen,
) -> Option<Vec<Alt>> {
    let one = |head| {
        vec![Alt {
            head: Some(head),
            props: Vec::new(),
        }]
    };
    let Some((loc, TypeDecl::Class(c))) = symbols.resolve_decl(path, cx) else {
        return Some(one(Head::Global(path.clone())));
    };
    let lib = symbols.lib_of(path, cx);
    let class = c.kind == ClassKind::Class;
    let key = (lib, loc.clone());
    match c.meta.attrs.js.instance() {
        // In its own test, a class names its JS value.
        Some(_) if class && stack.last() == Some(&key) => Some(one(Head::Class(loc, lib))),
        Some(_) if stack.contains(&key) => None,
        Some(inner) => {
            let inside = symbols.inside(path, cx)?;
            stack.push(key);
            let alts = expand(symbols, inner, &inside, stack);
            stack.pop();
            alts
        }
        None if class => Some(one(Head::Class(loc, lib))),
        None => Some(one(Head::Interface(path.clone()))),
    }
}
