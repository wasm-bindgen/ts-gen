//! The `instance` test of a class, an interface or an enum arm (IR.md §4),
//! read through the declarations it names.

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
/// has none, with each property `===` its literal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alt {
    pub head: Option<Head>,
    pub props: Vec<(String, Literal)>,
}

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
/// every property that one does.
pub fn implies(symbols: &Symbols<'_>, a: &[Alt], b: &[Alt]) -> bool {
    a.iter().all(|x| {
        b.iter().any(|y| {
            let head = match (&x.head, &y.head) {
                (_, None) => true,
                (None, Some(_)) => false,
                (Some(x), Some(y)) => is_a(symbols, x, y, 0),
            };
            head && y.props.iter().all(|p| x.props.contains(p))
        })
    })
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

/// A test as it's written, for telling two apart.
pub fn spell(alts: &[Alt]) -> String {
    let alts: Vec<String> = alts
        .iter()
        .map(|a| {
            let mut s = match &a.head {
                Some(Head::Class(loc, _)) => crate::key::location(loc),
                Some(Head::Global(p) | Head::Interface(p)) => p.segments.join("."),
                None => String::new(),
            };
            if !a.props.is_empty() {
                let props: Vec<String> = a
                    .props
                    .iter()
                    .map(|(k, v)| format!("{k} = {}", crate::text::literal(v)))
                    .collect();
                s.push_str(&format!("[{}]", props.join(", ")));
            }
            s
        })
        .collect();
    alts.join(" | ")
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
                if !a.props.contains(prop) {
                    a.props.push(prop.clone());
                }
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
