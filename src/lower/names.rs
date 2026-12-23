//! Names the IR needs that TypeScript doesn't give: escapes for reserved
//! names, synthesized type and arm names, and overload renames.

use ts_gen_abi::ir as abi;
use ts_gen_abi::naming;

/// Type-position words a declaration can't take as is (IR.md §2): the
/// built-in names, plus `mut`, which prefixes `*mut T[]` and `mut T[]`.
fn is_reserved_type(name: &str) -> bool {
    abi::BUILTIN_TYPE_NAMES.contains(&name) || name == "mut"
}

/// The IR name of a declaration named `js`: `js` itself, or `js_` when
/// it's reserved, with `@js(name = js)` carrying the JS name.
pub(crate) fn escape_type(js: &str) -> String {
    if is_reserved_type(js) {
        format!("{js}_")
    } else {
        js.to_string()
    }
}

/// The IR name of a member named `js`. `new` would read as a constructor.
pub(crate) fn escape_member(js: &str) -> String {
    if js == "new" {
        "new_".into()
    } else {
        js.to_string()
    }
}

/// `@js(name = js)` when the IR name differs.
pub(crate) fn rename(ir: &str, js: &str) -> Option<abi::JsEntry> {
    (ir != js).then(|| abi::JsEntry::Name(js.into()))
}

/// Type parameters for a lib type the input only references.
pub(crate) fn stub_tparams(arity: usize) -> Vec<abi::TypeParam> {
    (0..arity)
        .map(|i| abi::TypeParam {
            name: if arity == 1 {
                "T".into()
            } else {
                format!("T{}", i + 1)
            },
            bound: None,
            default: None,
        })
        .collect()
}

/// `s` as a part of a name that is made up, an identifier where it is
/// the first: `content-type` → `ContentType`, `ELEMENT_NODE` →
/// `ElementNode`, `URL` → `Url`, `2d` → `N2d`, `7` → `Seven`, `` →
/// `Empty`.
pub(crate) fn pascal(s: &str) -> String {
    naming::identifier(naming::pascal(s))
}

/// `s` as the whole of a name that is made up: [`pascal`], but one word
/// alone is kept as it is written (`BGRA`, `URL`).
pub(crate) fn lone(s: &str) -> String {
    naming::identifier(naming::lone(s))
}

/// `s` with its first word in lowercase, as a name's words read
/// ([`naming::words`]): `GetText` → `getText`, `URLPattern` →
/// `urlPattern`, `URL` → `url`.
pub(crate) fn camel(s: &str) -> String {
    let first = naming::words(s).first().copied().unwrap_or_default();
    match s.strip_prefix(first) {
        Some(rest) => first.to_lowercase() + rest,
        None => s.to_string(),
    }
}

/// A value's name beside a type named `js`, in lower camel case:
/// `NodeFilter` → `nodeFilter`, `URL` → `url`.
pub(crate) fn value(js: &str) -> String {
    escape_member(&camel(&crate::util::naming::to_pascal_case(js)))
}

/// Whether `a` and `b` are one name to a generator, which reads a name's
/// words: what a name that is made up is kept apart from another by.
pub(crate) use naming::same;

/// `name`, or `name2`, `name3`, … , the first that `taken` refuses.
pub(crate) fn unique(name: &str, mut taken: impl FnMut(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    (2..)
        .map(|n| format!("{name}{n}"))
        .find(|n| !taken(n))
        .unwrap()
}

/// A doc comment, unless the JSDoc held only tags.
pub(crate) fn doc(d: &Option<String>) -> Option<String> {
    d.clone().filter(|d| !d.trim().is_empty())
}
