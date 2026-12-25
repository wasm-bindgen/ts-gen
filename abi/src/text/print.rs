use std::fmt::Write;

use super::{name, quote};
use crate::ir::*;

const INDENT: &str = "  ";

pub(super) fn print(ir: &Ir) -> String {
    let mut out = String::from("ir 1;\n");
    if let Some(lib) = &ir.lib {
        out.push_str(&format!("lib {lib};\n"));
    }
    for w in &ir.with {
        out.push_str(&format!("with {w};\n"));
    }
    if !ir.items.is_empty() {
        out.push('\n');
    }
    items(&mut out, "", &ir.items);
    out
}

fn items(out: &mut String, indent: &str, items: &[Decl]) {
    for (i, d) in items.iter().enumerate() {
        if i > 0 && !(matches!(d, Decl::Member(_)) && matches!(items[i - 1], Decl::Member(_))) {
            out.push('\n');
        }
        decl(out, indent, d);
    }
}

fn meta(out: &mut String, indent: &str, m: &Meta) {
    if let Some(doc) = &m.doc {
        for line in doc.split('\n') {
            if line.is_empty() {
                let _ = writeln!(out, "{indent}///");
            } else {
                let _ = writeln!(out, "{indent}/// {line}");
            }
        }
    }
    if !m.attrs.js.is_empty() {
        let _ = writeln!(out, "{indent}{}", js_attr(&m.attrs.js));
    }
    if m.attrs.fallback {
        let _ = writeln!(out, "{indent}@fallback");
    }
    if m.attrs.once {
        let _ = writeln!(out, "{indent}@once");
    }
    for attr in stated(&m.attrs) {
        let _ = writeln!(out, "{indent}{attr}");
    }
}

/// `@feature(...)` and `@deprecated`, which state no ABI.
fn stated(a: &Attrs) -> Vec<String> {
    let mut out = Vec::new();
    if !a.feature.is_empty() {
        let names: Vec<String> = a.feature.iter().map(|f| quote(f)).collect();
        out.push(format!("@feature({})", names.join(", ")));
    }
    match &a.deprecated {
        Some(Deprecated { note: Some(note) }) => out.push(format!("@deprecated({})", quote(note))),
        Some(Deprecated { note: None }) => out.push("@deprecated".into()),
        None => {}
    }
    out
}

fn js_attr(entries: &[JsEntry]) -> String {
    let entries: Vec<String> = entries.iter().map(js_entry).collect();
    format!("@js({})", entries.join(", "))
}

fn decl(out: &mut String, indent: &str, d: &Decl) {
    meta(out, indent, d.meta());
    let inner = format!("{indent}{INDENT}");
    match d {
        Decl::Namespace(ns) => {
            let export = if ns.export { "export " } else { "" };
            let _ = write!(out, "{indent}{export}namespace {} {{", name(&ns.name));
            block(
                out,
                indent,
                |out| items(out, &inner, &ns.items),
                ns.items.is_empty(),
            );
        }
        Decl::Class(c) => {
            let kw = match c.kind {
                ClassKind::Class => "class",
                ClassKind::Interface if c.type_level => "type interface",
                ClassKind::Interface => "interface",
            };
            let export = if c.export { "export " } else { "" };
            let _ = write!(
                out,
                "{indent}{export}{kw} {}{}",
                name(&c.name),
                tparams(&c.tparams)
            );
            if !c.extends.is_empty() {
                let parents: Vec<String> = c.extends.iter().map(typeref).collect();
                let _ = write!(out, " extends {}", parents.join(", "));
            }
            if !c.implements.is_empty() {
                let parents: Vec<String> = c.implements.iter().map(typeref).collect();
                let _ = write!(out, " implements {}", parents.join(", "));
            }
            out.push_str(" {");
            block(
                out,
                indent,
                |out| {
                    for a in &c.assoc {
                        meta(out, &inner, &a.meta);
                        let rows: Vec<String> = a
                            .rows
                            .iter()
                            .map(|(k, t)| format!("{} => {}", ty(k), ty(t)))
                            .collect();
                        let _ = writeln!(
                            out,
                            "{inner}type {} = match {} {{ {} }};",
                            name(&a.name),
                            a.param,
                            rows.join(", ")
                        );
                    }
                    for m in &c.members {
                        meta(out, &inner, &m.meta);
                        let _ = writeln!(out, "{inner}{}", member(m));
                    }
                },
                c.assoc.is_empty() && c.members.is_empty(),
            );
        }
        Decl::Enum(e) => {
            let _ = write!(out, "{indent}enum {}", name(&e.name));
            if let Some(c) = e.carrier {
                let _ = write!(out, ": {}", c.name());
            }
            if !e.extends.is_empty() {
                let bases: Vec<String> = e.extends.iter().map(path).collect();
                let _ = write!(out, " extends {}", bases.join(", "));
            }
            out.push_str(" {");
            block(
                out,
                indent,
                |out| {
                    for a in &e.arms {
                        arm(out, &inner, a);
                    }
                    for m in &e.members {
                        meta(out, &inner, &m.meta);
                        let _ = writeln!(out, "{inner}{}", member(m));
                    }
                },
                e.arms.is_empty() && e.members.is_empty(),
            );
        }
        Decl::Module(m) => {
            let _ = write!(out, "{indent}module {} {{", quote(&m.spec));
            let empty = m.items.is_empty() && m.exports.is_none();
            block(
                out,
                indent,
                |out| {
                    items(out, &inner, &m.items);
                    if let Some(exports) = &m.exports {
                        if !m.items.is_empty() {
                            out.push('\n');
                        }
                        let names: Vec<String> = exports
                            .iter()
                            .map(|e| match &e.alias {
                                Some(a) => format!("{} as {}", name(&e.name), name(a)),
                                None => name(&e.name),
                            })
                            .collect();
                        let _ = writeln!(out, "{inner}export {{ {} }};", names.join(", "));
                    }
                },
                empty,
            );
        }
        Decl::Member(m) => {
            let _ = writeln!(out, "{indent}{}", member(m));
        }
        Decl::Alias(a) => {
            let _ = writeln!(
                out,
                "{indent}type {}{} = {};",
                name(&a.name),
                tparams(&a.tparams),
                ty(&a.ty)
            );
        }
        Decl::Struct(st) => {
            let _ = write!(out, "{indent}struct {} {{", name(&st.name));
            block(
                out,
                indent,
                |out| {
                    for f in &st.fields {
                        meta(out, &inner, &f.meta);
                        let _ = writeln!(out, "{inner}{}: {};", name(&f.name), ty(&f.ty));
                    }
                },
                st.fields.is_empty(),
            );
        }
    }
}

/// Closes a `{` already written: `{}` when empty.
fn block(out: &mut String, indent: &str, body: impl FnOnce(&mut String), empty: bool) {
    if empty {
        out.push_str("}\n");
        return;
    }
    out.push('\n');
    body(out);
    let _ = writeln!(out, "{indent}}}");
}

fn arm(out: &mut String, indent: &str, a: &Arm) {
    if let Some(doc) = &a.meta.doc {
        for line in doc.split('\n') {
            if line.is_empty() {
                let _ = writeln!(out, "{indent}///");
            } else {
                let _ = writeln!(out, "{indent}/// {line}");
            }
        }
    }
    out.push_str(indent);
    // An arm named by its number literal is written as the number alone.
    let number = match a.meta.attrs.js.as_slice() {
        [JsEntry::Literal(l @ (Literal::Int(_) | Literal::Float(_)))] => {
            Some(literal(l)).filter(|n| *n == a.name)
        }
        _ => None,
    };
    if number.is_none() && !a.meta.attrs.js.is_empty() {
        out.push_str(&js_attr(&a.meta.attrs.js));
        out.push(' ');
    }
    if a.meta.attrs.fallback {
        out.push_str("@fallback ");
    }
    if a.meta.attrs.once {
        out.push_str("@once ");
    }
    for attr in stated(&a.meta.attrs) {
        out.push_str(&attr);
        out.push(' ');
    }
    // A `static` arm would read back as a static member.
    if let Some(n) = &number {
        out.push_str(n);
    } else if a.name == "static" {
        out.push_str(&quote(&a.name));
    } else {
        out.push_str(&name(&a.name));
    }
    if !a.payload.is_empty() {
        let tys: Vec<String> = a.payload.iter().map(ty).collect();
        let _ = write!(out, "({})", tys.join(", "));
    }
    match &a.value {
        Some(ArmValue::Int(n)) => {
            let _ = write!(out, " = {n}");
        }
        // An arm named by a number is named as it is written.
        Some(ArmValue::Alias(n)) if number_name(n) => {
            let _ = write!(out, " = .{n}");
        }
        Some(ArmValue::Alias(n)) => {
            let _ = write!(out, " = .{}", name(n));
        }
        None => {}
    }
    out.push_str(";\n");
}

fn member(m: &Member) -> String {
    let mut s = String::new();
    if m.export {
        s.push_str("export ");
    }
    if m.is_static {
        s.push_str("static ");
    }
    match &m.kind {
        // `new(` would read back as a constructor.
        MemberKind::Method(n) if n == "new" => {
            s.push_str(&quote(n));
            s.push_str(&tparams(&m.tparams));
        }
        MemberKind::Method(n) => {
            s.push_str(&name(n));
            s.push_str(&tparams(&m.tparams));
        }
        MemberKind::Get(n) => {
            let _ = write!(s, "get {}", name(n));
        }
        MemberKind::Set(n) => {
            let _ = write!(s, "set {}", name(n));
        }
        MemberKind::New(None) => s.push_str("new"),
        MemberKind::New(Some(n)) => {
            let _ = write!(s, "new {}", name(n));
        }
        MemberKind::Const(n, value) => {
            // A lookup that ends the type would read the `=` as what it
            // states.
            let t = match ends_open(&m.result) {
                true => format!("({})", ty(&m.result)),
                false => ty(&m.result),
            };
            let _ = write!(s, "const {}: {t} = {};", name(n), literal(value));
            return s;
        }
    }
    let params: Vec<String> = m.params.iter().map(param).collect();
    let _ = write!(s, "({})", params.join(", "));
    if matches!(m.kind, MemberKind::Get(_)) || m.result != Type::Unit {
        // A function result would take the member's `throws`.
        match &m.result {
            t if absorbs_throws(t) && m.throws.is_some() => {
                let _ = write!(s, ": ({})", ty(t));
            }
            t => {
                let _ = write!(s, ": {}", ty(t));
            }
        }
    }
    s.push_str(&throws(&m.throws));
    s.push(';');
    s
}

fn throws(t: &Option<Path>) -> String {
    match t {
        None => String::new(),
        Some(p) if p.is_err() => " throws".into(),
        Some(p) => format!(" throws {}", path(p)),
    }
}

fn param(p: &Param) -> String {
    let mut s = String::new();
    if p.unshared {
        s.push_str("@js(unshared) ");
    }
    if p.once {
        s.push_str("@once ");
    }
    if p.rest {
        s.push_str("...");
    }
    let _ = write!(s, "{}: {}", name(&p.name), ty(&p.ty));
    s
}

fn tparams(ps: &[TypeParam]) -> String {
    if ps.is_empty() {
        return String::new();
    }
    let ps: Vec<String> = ps
        .iter()
        .map(|p| {
            // A lookup that ends a bound would read a default as what it
            // states.
            let bound = |t: &Type| match p.default.is_some() && ends_open(t) {
                true => format!("({})", ty(t)),
                false => ty(t),
            };
            let head = match &p.bound {
                None => p.name.clone(),
                Some(Bound::Subtype(t)) => format!("{}: {}", p.name, bound(t)),
                Some(Bound::In(set)) => {
                    let set: Vec<String> = set.iter().map(ty).collect();
                    format!("{} in ({})", p.name, set.join(", "))
                }
                Some(Bound::KeyOf(m)) => format!("{} in keyof {}", p.name, bound(m)),
            };
            match &p.default {
                Some(d) => format!("{head} = {}", ty(d)),
                None => head,
            }
        })
        .collect();
    format!("<{}>", ps.join(", "))
}

pub(super) fn path(p: &Path) -> String {
    let segs: Vec<String> = p.segments.iter().map(|s| name(s)).collect();
    anchor(p, segs.join("."))
}

fn anchor(p: &Path, s: String) -> String {
    match &p.base {
        Base::Lexical => s,
        Base::Root | Base::Lib(_, None) => format!(".{s}"),
        Base::Module(spec) | Base::Lib(_, Some(spec)) => format!("{}.{s}", quote(spec)),
    }
}

/// A type path, quoting a segment that would read back as a built-in.
fn type_path(p: &Path) -> String {
    let segs: Vec<String> = p
        .segments
        .iter()
        .enumerate()
        .map(|(i, s)| {
            // `"str".X` would read back as a module path, and a lexical
            // `str.X` is a validation error (§4). `err` is the one built-in
            // that is a path.
            if i == 0
                && p.base == Base::Lexical
                && p.segments.len() == 1
                && is_builtin_name(s)
                && s != ERR
            {
                quote(s)
            } else {
                name(s)
            }
        })
        .collect();
    anchor(p, segs.join("."))
}

fn typeref(t: &TypeRef) -> String {
    let mut s = type_path(&t.path);
    if !t.args.is_empty() {
        let _ = write!(s, "<{}>", list(&t.args));
    }
    s
}

fn list(ts: &[Type]) -> String {
    let ts: Vec<String> = ts.iter().map(ty).collect();
    ts.join(", ")
}

/// Whether `t` ends in a lookup by a key left open that states no type:
/// an `=` after it would be read as stating one.
fn ends_open(t: &Type) -> bool {
    match t {
        Type::Index(_, _, None) => crate::keyed::open(t),
        Type::Index(_, _, Some(top)) => ends_open(top),
        Type::Fn(f) => f.throws.is_none() && f.result != Type::Unit && ends_open(&f.result),
        Type::Union(arms) => arms.last().is_some_and(ends_open),
        _ => false,
    }
}

/// Whether a type is safe where the grammar wants a `primary`.
fn is_primary(t: &Type) -> bool {
    !matches!(
        t,
        Type::Nullable(..)
            | Type::Vec(_)
            | Type::Fn(_)
            | Type::View { .. }
            | Type::Index(..)
            | Type::Union(_)
    )
}

/// The `T[]` that `*` or `*mut` applies to. A path headed by `mut` is
/// parenthesized, since `*mut` reads first.
fn whole_vec(t: &Type) -> String {
    let elem = ty(t);
    if is_primary(t) && !elem.starts_with("mut.") {
        format!("{elem}[]")
    } else {
        format!("({elem})[]")
    }
}

/// Whether a `throws` written after `f` would read as `f`'s own: it has
/// none, or a bare one, which takes the next name as its enum.
fn takes_throws(f: &FnType) -> bool {
    f.throws.as_ref().is_none_or(Path::is_err)
}

/// Whether a `throws` written after `t` would read as its own: a
/// function's, or that of a union's last arm.
fn absorbs_throws(t: &Type) -> bool {
    match t {
        Type::Fn(f) => takes_throws(f),
        Type::Union(arms) => arms.last().is_some_and(absorbs_throws),
        Type::Index(_, _, Some(top)) => absorbs_throws(top),
        _ => false,
    }
}

/// The operand of a postfix operator: a union, or a function type whose
/// tail would absorb the operator, needs parentheses.
fn operand(t: &Type) -> String {
    match t {
        Type::Fn(f) if f.result != Type::Unit || f.throws.is_some() => format!("({})", ty(t)),
        Type::Union(_) | Type::Index(_, _, Some(_)) => format!("({})", ty(t)),
        _ => ty(t),
    }
}

/// A union's arms. One that is a union keeps its parentheses, and so does
/// a function whose result would take the `|` after it.
fn union(arms: &[Type]) -> String {
    let arms: Vec<String> = arms
        .iter()
        .enumerate()
        .map(|(i, t)| match t {
            Type::Union(_) | Type::Index(_, _, Some(_)) => format!("({})", ty(t)),
            Type::Fn(f) if i + 1 < arms.len() && f.result != Type::Unit && f.throws.is_none() => {
                format!("({})", ty(t))
            }
            _ => ty(t),
        })
        .collect();
    arms.join(" | ")
}

pub(super) fn ty(t: &Type) -> String {
    match t {
        Type::Unit => "unit".into(),
        Type::Never => "never".into(),
        Type::Scalar(s) => s.name().into(),
        Type::Str => "str".into(),
        Type::Any => "Any".into(),
        Type::ScalarBox(s) => s.box_name().into(),
        Type::StrBox => "Str".into(),
        Type::BigInt => "bigint".into(),
        Type::Buffer => "buffer".into(),
        Type::BigIntBox => "BigInt".into(),
        Type::UnitBox => "Unit".into(),
        Type::Vec(t) => format!("{}[]", operand(t)),
        Type::VecBox(t) => format!("Vec<{}>", ty(t)),
        Type::Array(t) => format!("arr<{}>", ty(t)),
        Type::ArrBox(t) => format!("Arr<{}>", ty(t)),
        Type::Tuple(ts) if ts.len() == 1 => format!("({},)", ty(&ts[0])),
        Type::Tuple(ts) => format!("({})", list(ts)),
        Type::TupleBox(ts) => format!("Tuple<{}>", list(ts)),
        Type::Future(t, e) if e.is_err() => format!("future<{}>", ty(t)),
        Type::Future(t, e) => format!("future<{}, {}>", ty(t), path(e)),
        Type::Fn(f) => {
            let mut ps: Vec<String> = f.params.iter().map(ty).collect();
            if let (true, Some(last)) = (f.rest, ps.last_mut()) {
                last.insert_str(0, "...");
            }
            let mut s = format!("fn({})", ps.join(", "));
            if f.result != Type::Unit || f.throws.is_some() {
                // A result that is itself a function would take this
                // function's `throws`.
                if absorbs_throws(&f.result) && f.throws.is_some() {
                    let _ = write!(s, " -> ({})", ty(&f.result));
                } else {
                    let _ = write!(s, " -> {}", ty(&f.result));
                }
            }
            s.push_str(&throws(&f.throws));
            s
        }
        Type::View {
            mutable: false,
            elem,
        } if **elem == Type::Buffer => "*buffer".into(),
        Type::View { mutable, elem } => {
            let m = if *mutable { "mut " } else { "" };
            format!("*{m}{}", whole_vec(elem))
        }
        Type::Nullable(t, false) => format!("{}?", operand(t)),
        Type::Nullable(t, true) => format!("{}!", operand(t)),
        // A lone quoted name would read back as a literal type.
        Type::Named(r) if r.path.base == Base::Lexical && r.path.segments.len() == 1 => {
            let s = typeref(r);
            match s.starts_with('"') {
                true => format!(".{s}"),
                false => s,
            }
        }
        Type::Named(r) => typeref(r),
        Type::Lit(l) => literal(l),
        Type::Index(m, k, None) => format!("{}[{}]", operand(m), ty(k)),
        Type::Index(m, k, Some(top)) => format!("{}[{}] = {}", operand(m), ty(k), ty(top)),
        Type::Union(arms) => union(arms),
    }
}

/// Whether `s` is a number as [`literal`] writes one.
pub(crate) fn number_name(s: &str) -> bool {
    s.parse::<i64>().is_ok_and(|n| n.to_string() == s)
        || (s.parse().ok().and_then(Float::new)).is_some_and(|n| n.to_string() == s)
}

pub(crate) fn literal(l: &Literal) -> String {
    match l {
        Literal::Str(s) => quote(s),
        Literal::Int(n) => n.to_string(),
        Literal::Float(n) => n.to_string(),
        Literal::Bool(b) => b.to_string(),
        Literal::Null => "null".into(),
    }
}

pub(crate) fn expr(e: &Expr) -> String {
    let list = |es: &[Expr]| es.iter().map(expr).collect::<Vec<_>>().join(", ");
    match e {
        Expr::Lit(l) => literal(l),
        Expr::Undefined => "undefined".into(),
        Expr::Ref { path, call } => {
            let segs: Vec<String> = path.iter().map(|s| name(s)).collect();
            let mut s = segs.join(".");
            if let Some(args) = call {
                let _ = write!(s, "({})", list(args));
            }
            s
        }
        Expr::Array(elems) => format!("[{}]", list(elems)),
        Expr::Fill { over, fields } => {
            let over = over.iter().map(|p| format!("{p}? ")).collect::<String>();
            let fields: Vec<String> = fields
                .iter()
                .map(|(k, e)| format!("{} = {}", name(k), expr(e)))
                .collect();
            match fields.is_empty() {
                true => format!("{over}{{}}"),
                false => format!("{over}{{ {} }}", fields.join(", ")),
            }
        }
        Expr::Spread(p) => format!("...{p}"),
    }
}

fn template(ts: &[Expr]) -> String {
    let ts: Vec<String> = ts.iter().map(expr).collect();
    format!("({})", ts.join(", "))
}

/// One property of an `instance` test, a kind's class written by `class`.
pub(crate) fn prop<C>(k: &str, holds: &Holds<C>, class: &dyn Fn(&C) -> String) -> String {
    match holds {
        Holds::There => k.to_string(),
        Holds::Lit(l) => format!("{k} = {}", literal(l)),
        Holds::Kind(kind) => match kind.word() {
            Some(word) => format!("{k}: {word}"),
            None => match kind {
                PropKind::Class(c) => format!("{k}: {}", class(c)),
                _ => unreachable!("a kind with no word is a class"),
            },
        },
    }
}

/// A kind's class: a lone name that would read back as a built-in's
/// word, a kind's or not, is quoted.
fn kind(p: &Path) -> String {
    match (&p.base, p.segments.as_slice()) {
        (Base::Lexical, [s]) if is_builtin_name(s) => quote(s),
        _ => path(p),
    }
}

fn js_entry(e: &JsEntry) -> String {
    match e {
        JsEntry::Literal(l) => literal(l),
        JsEntry::Instance(preds) => {
            let preds: Vec<String> = preds
                .iter()
                .map(|p| {
                    let mut s = p.of.as_ref().map(path).unwrap_or_default();
                    if !p.props.is_empty() {
                        let props: Vec<String> = p
                            .props
                            .iter()
                            .map(|(k, holds)| prop(k, holds, &kind))
                            .collect();
                        let _ = write!(s, "[{}]", props.join(", "));
                    }
                    s
                })
                .collect();
            format!("instance = {}", preds.join(" | "))
        }
        JsEntry::Name(n) => format!("name = {}", quote(n)),
        JsEntry::Object(e) if *e == Expr::object(Vec::new()) => "object".into(),
        JsEntry::Object(e) => format!("object = {}", expr(e)),
        JsEntry::Index => "index".into(),
        JsEntry::Delete => "delete".into(),
        JsEntry::Call => "call".into(),
        JsEntry::Getter => "getter".into(),
        JsEntry::Setter => "setter".into(),
        JsEntry::Optional => "optional".into(),
        JsEntry::Symbol(s) => format!("symbol = {s}"),
        JsEntry::This(p) => format!("this = {p}"),
        JsEntry::Args(t) => format!("args = {}", template(t)),
        JsEntry::Super(t) => format!("super = {}", template(t)),
        JsEntry::Let(n, e) => format!("let {n} = {}", expr(e)),
        JsEntry::Cancel(e) => format!("cancel = {}", expr(e)),
        JsEntry::New(p) => format!("new = {}", path(p)),
    }
}
