//! Twins (IR.md §8): a twin is a fixture's IR with enums written as the
//! unions that read as them, each under an alias of the enum's name. A
//! consumer generates for it what it generates for the fixture, but for
//! what spells a union where the fixture names an enum: a key, a protocol
//! name, a message. [`renamed`] puts the fixture's names back.
//!
//! The `.tw` files here twin the producer's fixtures of the same name in
//! `tests/lower/`, for the generators that read those.

use ts_gen_abi::ir::{Decl, Ir, Type};
use ts_gen_abi::key::Keys;
use ts_gen_abi::resolve::Context;

/// The enums of `of` that `twin` writes as a union, by name, each with
/// the alias's type: top-level, and in a namespace of the same name.
fn unions<'a>(twin: &'a [Decl], of: &[Decl], ns: &mut Vec<&'a str>, out: &mut Vec<Type>) {
    for d in twin {
        match d {
            Decl::Namespace(n) => {
                let inner = of.iter().find_map(|d| match d {
                    Decl::Namespace(o) if o.name == n.name => Some(&o.items[..]),
                    _ => None,
                });
                ns.push(&n.name);
                unions(&n.items, inner.unwrap_or_default(), ns, out);
                ns.pop();
            }
            Decl::Alias(a)
                if of
                    .iter()
                    .any(|d| matches!(d, Decl::Enum(e) if e.name == a.name)) =>
            {
                out.push(Type::named(ns.iter().copied().chain([a.name.as_str()])));
            }
            _ => {}
        }
    }
}

/// What `twin` spells that `of`, the fixture it twins, names, as `(the
/// twin's, the fixture's)`, longest first: each union, bare and as the
/// operand its parentheses make it.
pub fn names(twin: &Ir, of: &Ir) -> Vec<(String, String)> {
    let keys = Keys::new(twin);
    let mut aliases = Vec::new();
    unions(&twin.items, &of.items, &mut Vec::new(), &mut aliases);
    let mut out = Vec::new();
    for alias in &aliases {
        let u = keys.ty(alias, &Context::default());
        let n = ts_gen_abi::text::print_type(alias);
        for op in ["?", "!", "|"] {
            out.push((format!("({u}){op}"), format!("{n}{op}")));
        }
        out.push((format!("|({u})"), format!("|{n}")));
        out.push((u, n));
    }
    out.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
    out
}

/// `s`, generated for a twin, under the names of the fixture it twins: in
/// a string of the output's too, which escapes a literal arm's quotes.
pub fn renamed(s: &str, names: &[(String, String)]) -> String {
    let quoted = |s: &str| s.replace('"', "\\\"");
    let mut out = s.to_string();
    for (from, to) in names {
        out = out.replace(&quoted(from), &quoted(to)).replace(from, to);
    }
    out
}
