//! Static validation of an [`Ir`].
//!
//! The parser only enforces the grammar. Everything IR.md calls a
//! validation error is checked here, so the bridge and the language
//! generators can rely on a validated IR:
//!
//! * declarations: built-in names are escaped, type names are unique in
//!   their scope and no value there has one, module export lists name the
//!   block's declarations;
//! * types: every path resolves, with the right number of type arguments;
//!   `unit` not in an array; each empty written once, `?` first; `T[]`
//!   element types; `*T[]` only in import parameters;
//! * structs: at least one field, each declared once, of a type a tuple's
//!   element is and with no `@js`, and a layout that doesn't come back to
//!   the struct;
//! * enums: through [`enums::flatten`] (indices, names, `@fallback`,
//!   aliases, carriers), plus literals on every implicit unit arm, unique
//!   literals, and `throws` enums that end in a `@fallback` with only
//!   `(Str)` arms;
//! * members: the member forms, `@js` entries where they apply,
//!   colliding keys, and a setter of every property with a getter that
//!   takes what the getter reads;
//! * constants: a number that its number type holds, a static of a class,
//!   an interface or an enum, with no attribute of a call, in nothing
//!   exported, and the one property of its name;
//! * `@js(args)`, `@js(super)` and `@js(object)`: one expression, with
//!   each parameter supplied at most once and, outside `super`, read;
//!   known names, a trailing spread of a sequence, `p? {..}` on a
//!   nullable `p`, `*T[]` only in `@js(args)`, and paths type-checked
//!   against IR members;
//! * `@js(object)`: a fill of a new object, each field a property of the
//!   interface or a key of its `@js(index)` getter, set to a value it
//!   holds;
//! * `export class`: at most one imported parent (IR.md §17).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use crate::enums::{self, EnumRef, Shape};
use crate::ir::*;
use crate::key::{Keys, Role};
use crate::resolve::{libs_for, Context, Location, Symbols, Target, TypeDecl};
use crate::text::Error;

#[derive(Clone, Copy, Debug, Default)]
pub struct Options<'a> {
    /// Treat names the IR doesn't declare as opaque host types, for IR
    /// fragments such as the spec's examples. The producer always emits a
    /// complete IR.
    pub allow_unresolved: bool,
    /// The lib IRs available to `with` (§5).
    pub libs: &'a [Ir],
}

pub fn validate(ir: &Ir) -> Result<(), Vec<Error>> {
    validate_with(ir, Options::default())
}

/// Every error, in source order.
pub fn validate_with(ir: &Ir, opts: Options<'_>) -> Result<(), Vec<Error>> {
    let mut errors = Vec::new();
    let libs = match libs_for(ir, opts.libs) {
        Ok(libs) => libs,
        Err(missing) => {
            if !opts.allow_unresolved {
                errors.extend(missing.iter().map(|m| {
                    Error::new(
                        Span::default(),
                        format!("`with {m};` needs the lib IR `{m}`, which wasn't supplied"),
                    )
                }));
            }
            Vec::new()
        }
    };
    let v = Validator {
        ir,
        libs: libs.clone(),
        symbols: Symbols::with_libs(ir, &libs),
        keys: Keys::with_libs(ir, &libs),
        opts,
        errors: RefCell::new(Vec::new()),
        throws_ok: RefCell::new(HashMap::new()),
        in_alias: Cell::new(false),
    };
    v.items(&ir.items, &Context::default(), false);
    v.keys();
    v.reach();
    errors.extend(v.errors.into_inner());
    errors.sort_by_key(|e| (e.span.line, e.span.col));
    errors.dedup();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Why `written`, the literal type `lit` or an alias of it, is no type of
/// a value that crosses.
fn lone_literal(written: &str, lit: &Type) -> String {
    let base = match lit {
        Type::Lit(l) => crate::text::print_type(&crate::keyed::base(l)),
        _ => String::new(),
    };
    format!(
        "`{written}` is a literal type, whose one value doesn't cross: a parameter that takes only it is a constant of `@js(args = (...))`, and a result that is only it is a `{base}`"
    )
}

/// `*T[]`, `*mut T[]` or `*buffer`, nullable or not.
fn is_view(t: &Type) -> bool {
    match t {
        Type::Nullable(t, _) => matches!(**t, Type::View { .. }),
        t => matches!(t, Type::View { .. }),
    }
}

/// Element types of `T[]` and `*T[]`: the typed arrays.
pub fn is_vec_element(s: Scalar) -> bool {
    s.typed_array().is_some()
}

/// The well-known symbols `@js(symbol = ...)` may name.
pub const WELL_KNOWN_SYMBOLS: &[&str] = &[
    "asyncDispose",
    "asyncIterator",
    "dispose",
    "hasInstance",
    "isConcatSpreadable",
    "iterator",
    "match",
    "matchAll",
    "replace",
    "search",
    "species",
    "split",
    "toPrimitive",
    "toStringTag",
    "unscopables",
];

/// Where a type appears, for the position-dependent rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pos {
    /// A parameter of a member the language imports.
    ImportParam,
    /// A parameter of a member the language exports.
    ExportParam,
    Result,
    FutureValue,
    /// A value inside another type: an element, a callback's parameter,
    /// what an empty is over, a payload.
    Value,
    /// Anywhere else: a type argument, a union's arm, a bound, a row, an
    /// alias's own type.
    Inner,
}

impl Pos {}

/// What an `@js` expression evaluates to, as far as it's known.
#[derive(Clone)]
enum Value<'a> {
    Unknown,
    /// An instance of a type.
    Instance(Type, Context<'a>),
    /// A class itself, for statics and constructors, with the lib that
    /// declares it.
    Static(&'a Class, Location, Option<usize>),
}

/// The scope of an `@js` template or expression.
struct Scope<'m, 'a> {
    member: &'a Member,
    cx: &'m Context<'a>,
    lets: &'m HashMap<&'a str, Value<'a>>,
    /// `$result` is in scope (`cancel`).
    result: bool,
    /// Each parameter read, by the times it's supplied.
    uses: HashMap<&'a str, usize>,
}

/// The walk of a struct's layout for the struct itself
/// ([`Validator::lays_out`]).
struct Laid<'a> {
    to: &'a Struct,
    /// The aliases being unfolded, as a layout has them.
    aliases: Vec<Path>,
    /// The structs and enums being laid out.
    on: Vec<*const ()>,
    /// Those laid out with no alias being unfolded.
    seen: HashSet<*const ()>,
}

struct Validator<'a> {
    ir: &'a Ir,
    libs: Vec<&'a Ir>,
    symbols: Symbols<'a>,
    keys: Keys<'a>,
    opts: Options<'a>,
    errors: RefCell<Vec<Error>>,
    /// Whether each enum used in `throws` qualifies, by declaration.
    throws_ok: RefCell<HashMap<*const Enum, bool>>,
    in_alias: Cell<bool>,
}

impl<'a> Validator<'a> {
    fn err(&self, span: Span, message: impl Into<String>) {
        self.errors.borrow_mut().push(Error::new(span, message));
    }

    /// `@feature` and `@deprecated` as a declaration or a member states
    /// them: each feature once, by a name, and a note that says something.
    fn annotated(&self, meta: &Meta) {
        let features = &meta.attrs.feature;
        for (i, f) in features.iter().enumerate() {
            if f.is_empty() {
                self.err(meta.span, "`@feature(\"\")` names no feature");
            } else if features[..i].contains(f) {
                self.err(meta.span, format!("`@feature(\"{f}\")` is stated twice"));
            }
        }
        if let Some(Deprecated { note: Some(note) }) = &meta.attrs.deprecated {
            if note.is_empty() {
                self.err(
                    meta.span,
                    "`@deprecated(\"\")` says nothing: a deprecation with no note is `@deprecated`",
                );
            }
        }
    }

    /// `@deprecated` alone as an enum arm states it: a feature is a
    /// declaration's or a member's.
    fn annotated_arm(&self, meta: &Meta) {
        if !meta.attrs.feature.is_empty() {
            self.err(meta.span, "`@feature` goes on a declaration or a member");
        }
        self.annotated(meta);
    }

    fn builtin_name(&self, span: Span, name: &str) {
        if is_builtin_name(name) {
            self.err(
                span,
                format!("`{name}` is a built-in type name; declare it escaped, with `@js(name = \"{name}\")`"),
            );
        }
    }

    fn items(&self, items: &'a [Decl], cx: &Context<'a>, exported: bool) {
        let mut types: HashMap<&str, Span> = HashMap::new();
        for d in items {
            if let Decl::Class(Class { name, meta, .. })
            | Decl::Enum(Enum { name, meta, .. })
            | Decl::Alias(Alias { name, meta, .. })
            | Decl::Struct(Struct { name, meta, .. }) = d
            {
                if types.insert(name, meta.span).is_some() {
                    self.err(meta.span, format!("`{name}` is declared twice"));
                }
            }
        }
        for d in items {
            let Decl::Member(m) = d else { continue };
            let (MemberKind::Method(name)
            | MemberKind::Get(name)
            | MemberKind::Set(name)
            | MemberKind::Const(name, _)) = &m.kind
            else {
                continue;
            };
            if types.contains_key(name.as_str()) {
                let renamed = match m.kind {
                    MemberKind::Const(..) => {
                        "a constant takes no `@js(name = ...)`, so it's a getter under another name"
                            .into()
                    }
                    _ => format!("the value takes another name, with `@js(name = \"{name}\")`"),
                };
                self.err(
                    m.meta.span,
                    format!("`{name}` is both a type and a value here; {renamed}"),
                );
            }
        }
        for d in items {
            self.decl_attrs(d);
            match d {
                Decl::Namespace(n) => {
                    self.builtin_name(n.meta.span, &n.name);
                    if n.export && cx.module.is_some() {
                        self.err(
                            n.meta.span,
                            "a `module` block describes imports; it can't export",
                        );
                    }
                    let mut inner = cx.clone();
                    inner.namespace.push(&n.name);
                    self.items(&n.items, &inner, exported || n.export);
                }
                Decl::Module(m) => self.module(m, cx),
                Decl::Class(c) => self.class(c, cx, exported),
                Decl::Enum(e) => self.enum_(e, cx, exported),
                Decl::Alias(a) => self.alias(a, cx),
                Decl::Struct(s) => self.struct_(s, cx),
                Decl::Member(m) => {
                    if m.export && cx.module.is_some() {
                        self.err(
                            m.meta.span,
                            "a `module` block describes imports; it can't export",
                        );
                    }
                    let role = if exported || m.export {
                        Pos::ExportParam
                    } else {
                        Pos::ImportParam
                    };
                    if m.export
                        && cx.namespace.is_empty()
                        && !matches!(m.kind, MemberKind::Method(_) | MemberKind::Const(..))
                    {
                        self.err(
                            m.meta.span,
                            format!("`{}` can't be a module export: an ES module binding can't be an accessor, so export it from a namespace", member_label(m)),
                        );
                    }
                    self.member(m, None, role, cx, false);
                    if exported {
                        self.exported_constant(m, None, cx);
                    }
                }
            }
        }
        let members = items.iter().filter_map(|d| match d {
            Decl::Member(m) => Some(m),
            _ => None,
        });
        self.properties(members, cx);
    }

    /// Declaration-level attributes: `@fallback` and `@once` belong to arms
    /// and parameters.
    fn decl_attrs(&self, d: &Decl) {
        let meta = d.meta();
        if meta.attrs.fallback {
            self.err(meta.span, "`@fallback` goes on an enum arm");
        }
        if meta.attrs.once {
            self.err(meta.span, "`@once` goes inline on a callback parameter");
        }
        if matches!(d, Decl::Member(_)) {
            return;
        }
        self.annotated(meta);
        for j in &meta.attrs.js {
            match (j, d) {
                // It has no JS value for an entry to say anything of (§4).
                (_, Decl::Struct(_)) => self.err(
                    meta.span,
                    "a struct takes no `@js(...)`: it is any object of its fields, and has no JS value",
                ),
                (JsEntry::Name(n), _) => self.rename(meta.span, n),
                (JsEntry::Instance(_), Decl::Class(_)) => {}
                (_, Decl::Class(_)) => self.err(
                    meta.span,
                    "only `@js(name = ...)` and `@js(instance = ...)` apply to a class or interface",
                ),
                _ => self.err(meta.span, "only `@js(name = ...)` applies to a declaration"),
            }
        }
    }

    /// An `instance` test: each alternative tests something, and no
    /// declaration's test is written in terms of itself.
    fn instance(&self, span: Span, what: &str, preds: &[InstancePred], cx: &Context<'a>) {
        if preds.iter().any(|p| p.of.is_none() && p.props.is_empty()) {
            self.err(
                span,
                format!("the `instance` of {what} has an alternative that tests nothing"),
            );
        }
        if crate::instance::alts(&self.symbols, preds, cx).is_none() {
            self.err(
                span,
                format!("the `instance` of {what} is written in terms of itself"),
            );
        }
        // A struct is any object of its fields, with no JS value to be an
        // instance of (§4): read as a global, it would match nothing.
        for of in preds.iter().filter_map(|p| p.of.as_ref()) {
            if self.struct_at(of, cx) {
                self.err(
                    span,
                    format!(
                        "the `instance` of {what} names the struct `{}`, which has no JS value to test: a struct is any object of its fields",
                        path(of)
                    ),
                );
            }
        }
        // A property has one kind at most (§4).
        for p in preds {
            let mut kinds: Vec<(&String, &PropKind)> = Vec::new();
            for (k, holds) in &p.props {
                if let Holds::Kind(kind) = holds {
                    kinds.push((k, kind));
                }
            }
            for (i, (k, kind)) in kinds.iter().enumerate() {
                let other = kinds[..i]
                    .iter()
                    .find(|(xk, xkind)| xk == k && xkind != kind);
                if let Some((_, other)) = other {
                    let spell = |kind: &PropKind| match kind {
                        PropKind::Class(class) => path(class),
                        kind => kind.word().unwrap_or_default().to_string(),
                    };
                    self.err(
                        span,
                        format!(
                            "the `instance` of {what} asks `{k}` to be of two kinds, `{}` and `{}`: a property has one kind at most",
                            spell(other),
                            spell(kind)
                        ),
                    );
                }
            }
        }
        // A kind's class is what `instanceof` takes: an IR class tested
        // by its JS value, or else a JS global.
        for (k, holds) in preds.iter().flat_map(|p| &p.props) {
            let Holds::Kind(PropKind::Class(class)) = holds else {
                continue;
            };
            let named = match self.symbols.resolve(class, cx) {
                None => continue,
                Some(Target::Decl(_, TypeDecl::Class(c))) => match c.kind {
                    ClassKind::Class if c.meta.attrs.js.instance().is_none() => continue,
                    ClassKind::Class => "a class with an `instance` of its own",
                    ClassKind::Interface => "an interface",
                },
                Some(_) => "no class",
            };
            self.err(
                span,
                format!(
                    "the `instance` of {what} asks `{k}` to be a `{}`, which is {named}: a kind is `str`, `f64`, `bool`, `bigint`, `arr` or a class with no `instance`",
                    path(class)
                ),
            );
        }
    }

    fn rename(&self, span: Span, name: &str) {
        if name.is_empty() || name.contains('.') {
            self.err(
                span,
                format!("`@js(name = \"{name}\")` must be one non-empty segment"),
            );
        }
    }

    fn module(&self, m: &'a Module, cx: &Context<'a>) {
        if cx.module.is_some() || !cx.namespace.is_empty() {
            self.err(m.meta.span, "a `module` block must be at the top level");
        }
        // The value a `@js(new = ...)` constructor runs is exported too.
        let mut news = Vec::new();
        new_values(&self.ir.items, None, &mut news);
        let news: Vec<&str> = news
            .into_iter()
            .filter(|(spec, _)| *spec == Some(m.spec.as_str()))
            .map(|(_, head)| head)
            .collect();
        let mut names = HashSet::new();
        for e in m.exports.iter().flatten() {
            if !m.items.iter().any(|d| e.names(d)) && !news.contains(&e.name.as_str()) {
                self.err(
                    m.meta.span,
                    format!(
                        "`{}` exports `{}`, which it doesn't declare",
                        m.spec, e.name
                    ),
                );
            }
            if !names.insert(e.public()) {
                self.err(
                    m.meta.span,
                    format!("`{}` exports `{}` twice", m.spec, e.public()),
                );
            }
        }
        let exported: HashSet<&str> = m
            .exports
            .iter()
            .flatten()
            .map(|e| e.name.as_str())
            .collect();
        for head in news {
            if !exported.contains(head) {
                self.err(
                    m.meta.span,
                    format!(
                        "a `@js(new = ...)` constructor runs `{head}`, which `{}` doesn't export",
                        m.spec
                    ),
                );
            }
        }
        for d in &m.items {
            if m.exported_as(d).next().is_none() {
                self.unexported(d, &m.spec, &mut Vec::new());
            }
        }
        let inner = Context {
            module: Some(&m.spec),
            ..Context::default()
        };
        self.items(&m.items, &inner, false);
    }

    /// A module declaration its export list doesn't name is a local, with
    /// no JS value (§5): only its instance members are usable, so a class
    /// (whose `instanceof` needs the value) and anything static are errors.
    fn unexported(&self, d: &'a Decl, spec: &str, at: &mut Vec<&'a str>) {
        let label = |at: &[&str], n: &str| {
            let mut segs = at.to_vec();
            segs.push(n);
            segs.join(".")
        };
        let needs_value = |m: &Member| {
            m.is_static
                || match m.kind {
                    MemberKind::New(_) => {
                        m.meta.attrs.js.object().is_none() && m.meta.attrs.js.new_value().is_none()
                    }
                    _ => false,
                }
        };
        match d {
            Decl::Class(c) => {
                let name = label(at, &c.name);
                if c.kind == ClassKind::Class {
                    self.err(
                        c.meta.span,
                        format!("the class `{name}` in module \"{spec}\" has no JS value: export it, or declare it as an interface"),
                    );
                }
                for m in c.members.iter().filter(|m| needs_value(m)) {
                    self.err(
                        m.meta.span,
                        format!("`{name}.{}` in module \"{spec}\" has no JS value, since `{name}` isn't exported", member_label(m)),
                    );
                }
            }
            Decl::Member(m) => self.err(
                m.meta.span,
                format!(
                    "`{}` in module \"{spec}\" has no JS value, since it isn't exported",
                    label(at, &member_label(m))
                ),
            ),
            Decl::Namespace(n) => {
                at.push(&n.name);
                for d in &n.items {
                    self.unexported(d, spec, at);
                }
                at.pop();
            }
            Decl::Enum(_) | Decl::Module(_) | Decl::Alias(_) | Decl::Struct(_) => {}
        }
    }

    /// A struct's fields are properties declared once, of types a tuple's
    /// elements are, and its layout doesn't come back to it (§4).
    fn struct_(&self, s: &'a Struct, cx: &Context<'a>) {
        let name = &s.name;
        if is_builtin_name(name) {
            self.err(
                s.meta.span,
                format!("`{name}` is a built-in type name; a struct has no JS name to escape it with, so it's declared under another"),
            );
        }
        if s.fields.is_empty() {
            self.err(s.meta.span, format!("`{name}` has no fields"));
        }
        let mut seen = HashSet::new();
        for f in &s.fields {
            let span = f.meta.span;
            if !seen.insert(f.name.as_str()) {
                self.err(span, format!("`{name}.{}` is declared twice", f.name));
            }
            if f.meta.attrs.fallback {
                self.err(span, "`@fallback` goes on an enum arm");
            }
            if f.meta.attrs.once {
                self.err(span, "`@once` goes inline on a callback parameter");
            }
            if !f.meta.attrs.js.is_empty() {
                self.err(
                    span,
                    format!(
                        "the field `{name}.{}` takes no `@js(...)`: its name is its JS property",
                        f.name
                    ),
                );
            }
            self.annotated(&f.meta);
            self.ty(&f.ty, Pos::Value, cx, span);
            let mut laid = Laid {
                to: s,
                aliases: Vec::new(),
                on: Vec::new(),
                seen: HashSet::new(),
            };
            if self.lays_out(&f.ty, cx, &mut laid) {
                self.err(
                    span,
                    format!(
                        "`{name}` reaches itself through its field `{}`, so it has no layout: a struct is a copy of its fields, and only a type argument of a class or an interface names it inside itself (`Box<{name}>`)",
                        f.name
                    ),
                );
            }
        }
    }

    /// Whether `t`, written in `cx`, names a struct, an alias being what
    /// it stands for.
    fn is_struct(&self, t: &Type, cx: &Context<'_>) -> bool {
        let Type::Named(r) = self.symbols.head(t, cx) else {
            return false;
        };
        let named = self.symbols.resolve(&r.path, cx);
        matches!(named, Some(Target::Decl(_, TypeDecl::Struct(_))))
    }

    /// [`Validator::is_struct`], of what `path` names.
    fn struct_at(&self, path: &Path, cx: &Context<'_>) -> bool {
        let named = TypeRef {
            path: path.clone(),
            args: Vec::new(),
        };
        self.is_struct(&Type::Named(named), cx)
    }

    /// Whether the layout of `t`, written in `cx`, lays out the struct
    /// `laid.to` (§4), descending as [`crate::layout::Layouts`] does: into
    /// an element, a box's value, a future's value and rejection, a
    /// function type's positions, an alias's type, an enum's payloads and
    /// a struct's fields. A type argument of a class or an interface is
    /// erased, and laid out nowhere.
    fn lays_out(&self, t: &Type, cx: &Context<'_>, laid: &mut Laid<'a>) -> bool {
        let sym = &self.symbols;
        match t {
            Type::Nullable(t, _) | Type::Array(t) | Type::ArrBox(t) => self.lays_out(t, cx, laid),
            Type::Tuple(ts) | Type::TupleBox(ts) => ts.iter().any(|t| self.lays_out(t, cx, laid)),
            Type::Future(v, e) => self.lays_out(v, cx, laid) || self.lays_out_enum(e, cx, laid),
            Type::Fn(f) => {
                let thrown = f.throws.as_ref();
                f.params.iter().any(|t| self.lays_out(t, cx, laid))
                    || self.lays_out(&f.result, cx, laid)
                    || thrown.is_some_and(|e| self.lays_out_enum(e, cx, laid))
            }
            Type::Index(..) => self.lays_out(&crate::keyed::erased(sym, t, cx), cx, laid),
            Type::Named(r) => match sym.resolve(&r.path, cx) {
                Some(Target::Decl(_, TypeDecl::Alias(_))) => {
                    let Some((alias, u)) = sym.unfold(r, cx) else {
                        return false;
                    };
                    // A back-edge is laid out where the alias is.
                    if laid.aliases.contains(&alias) {
                        return false;
                    }
                    laid.aliases.push(alias);
                    let found = self.lays_out(&u, cx, laid);
                    laid.aliases.pop();
                    found
                }
                Some(Target::Decl(_, TypeDecl::Enum(_))) => self.lays_out_enum(&r.path, cx, laid),
                Some(Target::Decl(_, TypeDecl::Struct(s))) => {
                    if std::ptr::eq(s, laid.to) {
                        return true;
                    }
                    let Some(inside) = sym.inside(&r.path, cx) else {
                        return false;
                    };
                    let fields: Vec<(&Type, Context<'_>)> =
                        s.fields.iter().map(|f| (&f.ty, inside.clone())).collect();
                    self.lays_out_decl(std::ptr::from_ref(s).cast(), fields, laid)
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// [`Validator::lays_out`], of the payloads of the enum `path` names
    /// in `cx`, its bases' among them.
    fn lays_out_enum(&self, path: &Path, cx: &Context<'_>, laid: &mut Laid<'a>) -> bool {
        let Some(e) = enums::resolve(&self.symbols, path, cx).filter(|e| e.loc.is_some()) else {
            return false;
        };
        let decl = std::ptr::from_ref(e.decl).cast();
        // An enum with errors of its own has no layout to reach through.
        let Ok(flat) = enums::flatten(&self.symbols, e) else {
            return false;
        };
        let payloads = flat.arms.iter().flat_map(|a| {
            let cx = a.context();
            a.arm.payload.iter().map(move |t| (t, cx.clone()))
        });
        self.lays_out_decl(decl, payloads.collect(), laid)
    }

    /// [`Validator::lays_out`], of the types a struct or an enum is laid
    /// out as: once where no alias is being unfolded, since only an alias
    /// reads differently from one place to another.
    fn lays_out_decl(
        &self,
        decl: *const (),
        types: Vec<(&Type, Context<'_>)>,
        laid: &mut Laid<'a>,
    ) -> bool {
        if laid.on.contains(&decl) || laid.seen.contains(&decl) {
            return false;
        }
        if laid.aliases.is_empty() {
            laid.seen.insert(decl);
        }
        laid.on.push(decl);
        let found = types.iter().any(|(t, cx)| self.lays_out(t, cx, laid));
        laid.on.pop();
        found
    }

    /// An alias names a type valid anywhere (§3), and reaches itself only
    /// through a type constructor.
    fn alias(&self, a: &'a Alias, cx: &Context<'a>) {
        let span = a.meta.span;
        self.builtin_name(span, &a.name);
        let acx = cx.with_tparams(&a.tparams);
        self.tparams(span, &a.tparams, &acx);
        self.in_alias.set(true);
        self.ty(&a.ty, Pos::Inner, &acx, span);
        self.in_alias.set(false);
        let Some(Target::Decl(loc, _)) = self.symbols.resolve(&Path::new([a.name.as_str()]), cx)
        else {
            return;
        };
        let this = TypeRef {
            path: loc.absolute(),
            args: a.tparams.iter().map(|_| Type::Any).collect(),
        };
        let this = Type::Named(this);
        if self.unguarded(&this, cx, &mut Vec::new(), &loc.absolute()) {
            self.err(
                span,
                format!(
                    "`{}` reaches itself without a type constructor between (`fn`, `arr<T>`, `T[]`, a tuple, `future` or a generic argument)",
                    a.name
                ),
            );
        } else if self.symbols.recursive(loc)
            && !matches!(self.symbols.head(&this, cx), Type::Fn(_))
        {
            // A back-edge lays out only as a function value (§3).
            self.err(
                span,
                format!(
                    "`{}` reaches itself but isn't a function type, so it has no layout",
                    a.name
                ),
            );
        }
    }

    /// Whether `t` names one of `cx`'s type parameters.
    fn open(&self, t: &Type, cx: &Context<'_>) -> bool {
        let mut o = false;
        t.walk(&mut |t| {
            if let Type::Named(r) = t {
                o |= r.path.base == Base::Lexical
                    && matches!(self.symbols.resolve(&r.path, cx), Some(Target::TypeParam));
            }
        });
        o
    }

    /// Whether unfolding `t` reaches a back-edge whose arguments name one of
    /// `cx`'s type parameters, which has no layout.
    fn open_back_edge(&self, t: &Type, cx: &Context<'_>, on: &mut Vec<Path>) -> bool {
        let open = |t: &Type| self.open(t, cx);
        let mut found = false;
        t.walk(&mut |t| {
            let Type::Named(r) = t else { return };
            if found {
                return;
            }
            let Some((alias, u)) = self.symbols.unfold(r, cx) else {
                return;
            };
            if on.contains(&alias) {
                found = r.args.iter().any(open);
            } else {
                on.push(alias);
                found = self.open_back_edge(&u, cx, on);
                on.pop();
            }
        });
        found
    }

    /// Whether `t` reaches the alias `to` through aliases and `?` alone.
    fn unguarded(&self, t: &Type, cx: &Context<'_>, on: &mut Vec<Path>, to: &Path) -> bool {
        match t {
            Type::Nullable(t, _) => self.unguarded(t, cx, on, to),
            Type::Named(r) => {
                let Some((alias, u)) = self.symbols.unfold(r, cx) else {
                    return false;
                };
                if on.contains(&alias) {
                    return alias == *to;
                }
                on.push(alias);
                let found = self.unguarded(&u, cx, on, to);
                on.pop();
                found
            }
            _ => false,
        }
    }

    fn tparams(&self, span: Span, ps: &'a [TypeParam], cx: &Context<'a>) {
        let mut seen = HashSet::new();
        for p in ps {
            self.builtin_name(span, &p.name);
            if !seen.insert(&p.name) {
                self.err(
                    span,
                    format!("type parameter `{}` is declared twice", p.name),
                );
            }
            match &p.bound {
                Some(Bound::Subtype(Type::Any)) | None => {}
                Some(Bound::Subtype(t @ Type::Named(r))) => {
                    self.ty(t, Pos::Inner, cx, span);
                    let what = match self.symbols.resolve(&r.path, cx) {
                        Some(Target::Decl(_, TypeDecl::Enum(_))) => Some("an enum"),
                        Some(Target::Decl(_, TypeDecl::Struct(_))) => Some("a struct"),
                        _ => None,
                    };
                    if let Some(what) = what {
                        self.err(span, format!("`{}` bounds `{}` by {what}; use `in (..)`", p.name, path(&r.path)));
                    }
                }
                Some(Bound::Subtype(t @ Type::Union(_))) => self.ty(t, Pos::Inner, cx, span),
                Some(Bound::Subtype(_)) => self.err(
                    span,
                    format!("`{}: ...` bounds by a class, an interface or `Any`; use `in (..)` for concrete types", p.name),
                ),
                Some(Bound::In(ts)) => {
                    let mut listed = HashSet::new();
                    for t in ts {
                        self.ty(t, Pos::Inner, cx, span);
                        // A union is one type however it's spelled (§8).
                        if !listed.insert(self.keys.ty(t, cx)) {
                            self.err(
                                span,
                                format!(
                                    "`{} in (..)` lists `{}` twice",
                                    p.name,
                                    crate::text::print_type(t)
                                ),
                            );
                        }
                    }
                }
                Some(Bound::KeyOf(m)) => {
                    self.ty(m, Pos::Inner, cx, span);
                    if crate::keyed::map(&self.symbols, m, cx).is_none() {
                        self.err(
                            span,
                            format!(
                                "`{} in keyof {}`: `{1}` isn't a class or an interface, or a type parameter bounded by one",
                                p.name,
                                crate::text::print_type(m)
                            ),
                        );
                    }
                    if p.default.is_some() {
                        self.err(span, format!("`{}` is a key, which has no default", p.name));
                    }
                }
            }
            let Some(d) = &p.default else { continue };
            self.ty(d, Pos::Inner, cx, span);
            if let Some(Bound::In(ts)) = &p.bound {
                if !ts.contains(d) {
                    self.err(
                        span,
                        format!(
                            "`{}`'s default `{}` isn't in its bound",
                            p.name,
                            crate::text::print_type(d)
                        ),
                    );
                }
            }
            let later: Vec<&str> = ps
                .iter()
                .skip_while(|q| q.name != p.name)
                .map(|q| q.name.as_str())
                .collect();
            let mut forward = None;
            d.walk(&mut |t| {
                // Only a one-segment lexical path names a type parameter.
                let Type::Named(r) = t else { return };
                if let (Base::Lexical, [n]) = (&r.path.base, r.path.segments.as_slice()) {
                    if later.contains(&n.as_str()) {
                        forward.get_or_insert(n.clone());
                    }
                }
            });
            if let Some(n) = forward {
                self.err(
                    span,
                    format!(
                        "`{}`'s default names `{n}`, which isn't declared before it",
                        p.name
                    ),
                );
            }
        }
    }

    fn class(&self, c: &'a Class, cx: &Context<'a>, exported: bool) {
        let span = c.meta.span;
        self.builtin_name(span, &c.name);
        let ccx = cx.with_class(c);
        self.tparams(span, &c.tparams, &ccx);
        self.assoc(c, &ccx);
        for e in &c.extends {
            let t = Type::Named(e.clone());
            self.ty(&t, Pos::Inner, &ccx, span);
            // An alias is what it names.
            let parent = match self.symbols.head(&t, &ccx) {
                Type::Named(r) => self.symbols.resolve(&r.path, &ccx),
                _ => None,
            };
            let what = match parent {
                Some(Target::Decl(_, TypeDecl::Enum(_)) | Target::Err) => "enum",
                Some(Target::Decl(_, TypeDecl::Struct(_))) => "struct",
                _ => continue,
            };
            self.err(
                span,
                format!("`{}` extends the {what} `{}`", c.name, path(&e.path)),
            );
        }
        if c.type_level {
            self.type_level(c);
        }
        if c.kind == ClassKind::Class {
            self.heritage(c, &ccx);
        } else if !c.implements.is_empty() {
            self.err(
                span,
                format!(
                    "`interface {}` implements: a class does, and an interface extends",
                    c.name
                ),
            );
        }
        if let Some(preds) = c.meta.attrs.js.instance() {
            let what = format!("`{}`", c.name);
            if c.export {
                self.err(
                    span,
                    format!("{what} is exported: the language makes its instances, and it has no `instance`"),
                );
            }
            self.instance(span, &what, preds, &ccx);
        }
        if c.export {
            self.export_class(c, cx);
        }
        let role = if c.export || exported {
            Pos::ExportParam
        } else {
            Pos::ImportParam
        };
        for m in &c.members {
            self.member(m, Some(c), role, &ccx, false);
            if c.export || exported {
                self.exported_constant(m, Some(c), cx);
            }
        }
        self.properties(&c.members, &ccx);
    }

    /// A `type interface` (§4) is its properties and its parents: no
    /// value is one, so nothing of it binds.
    fn type_level(&self, c: &'a Class) {
        let span = c.meta.span;
        let name = &c.name;
        if c.kind == ClassKind::Class || c.export {
            self.err(
                span,
                format!("`{name}` is a class: only an interface is type-level"),
            );
        }
        if c.meta.attrs.js.instance().is_some() {
            self.err(
                span,
                format!("`type interface {name}` has an `instance`: no value is tested for it"),
            );
        }
        if !c.assoc.is_empty() {
            self.err(
                span,
                format!("`type interface {name}` has an associated type: it has no member to vary"),
            );
        }
        for m in c.members.iter().filter(|m| !crate::reach::is_property(m)) {
            self.err(
                m.meta.span,
                format!(
                    "`type interface {name}` has `{}`: it has its properties' getters alone",
                    member_label(m)
                ),
            );
        }
    }

    /// A `type interface` is named where no value crosses (§4): as the map
    /// of a `keyof` and of an index, and as the parent of another. A lib's
    /// is held to that by the IR that names it.
    fn reach(&self) {
        let mut stated: Vec<(Option<usize>, Location, Span)> = Vec::new();
        fn collect(
            items: &[Decl],
            lib: Option<usize>,
            module: Option<&str>,
            ns: &mut Vec<String>,
            out: &mut Vec<(Option<usize>, Location, Span)>,
        ) {
            for d in items {
                match d {
                    Decl::Namespace(n) => {
                        ns.push(n.name.clone());
                        collect(&n.items, lib, module, ns, out);
                        ns.pop();
                    }
                    Decl::Module(m) => collect(&m.items, lib, Some(&m.spec), &mut Vec::new(), out),
                    Decl::Class(c) if c.type_level => {
                        let loc = Location {
                            module: module.map(Into::into),
                            path: ns.iter().cloned().chain([c.name.clone()]).collect(),
                        };
                        out.push((lib, loc, c.meta.span));
                    }
                    _ => {}
                }
            }
        }
        collect(&self.ir.items, None, None, &mut Vec::new(), &mut stated);
        for (i, lib) in self.libs.iter().enumerate() {
            collect(&lib.items, Some(i), None, &mut Vec::new(), &mut stated);
        }
        if stated.is_empty() {
            return;
        }
        let reach = crate::reach::reach(self.ir, &self.libs);
        for (lib, loc, span) in stated {
            if reach.bits_in(lib, &loc) & crate::reach::VALUE == 0 {
                continue;
            }
            let name = loc.path.join(".");
            let by = reach
                .via(lib, &loc, crate::reach::VALUE)
                .unwrap_or("a declaration");
            let message = match lib.and_then(|l| self.symbols.lib_name(l)) {
                None => format!(
                    "`{name}` is a `type interface`, which no value is, and {by} names it \
                     where a value crosses"
                ),
                Some(lib) => format!(
                    "the lib `{lib}` declares `{name}` a `type interface`, which no value is, \
                     and {by} names it where a value crosses: the lib keeps it whole as one \
                     of its roots (`ts-gen --root {name}`)"
                ),
            };
            // A lib's is declared in the lib's text, at no place of this one.
            let span = match lib {
                Some(_) => Span::default(),
                None => span,
            };
            self.err(span, message);
        }
    }

    /// A class's parents (§4): the one class it extends, and the
    /// interfaces it implements, whose members it has.
    fn heritage(&self, c: &'a Class, cx: &Context<'a>) {
        use crate::keyed::Unfit;
        let span = c.meta.span;
        for i in &c.implements {
            self.ty(&Type::Named(i.clone()), Pos::Inner, cx, span);
        }
        if c.extends.len() > 1 {
            self.err(
                span,
                format!(
                    "`class {}` extends {} classes: it extends one, and implements interfaces",
                    c.name,
                    c.extends.len()
                ),
            );
        }
        for (implemented, i, unfit) in crate::keyed::unfit(&self.symbols, c, cx) {
            let parents = if implemented {
                &c.implements
            } else {
                &c.extends
            };
            let parent = path(&parents[i].path);
            let name = &c.name;
            let message = match unfit {
                Unfit::Second => continue,
                Unfit::Interface => {
                    format!("`class {name}` extends the interface `{parent}`, which it implements")
                }
                Unfit::NoInterface => {
                    format!("`class {name}` implements `{parent}`, which is no interface")
                }
                Unfit::Lacks(slot) => format!(
                    "`class {name}` implements `{parent}` and has no `{slot}`: it declares each member of an interface it implements"
                ),
            };
            self.err(span, message);
        }
    }

    /// What is exported holds no constant (§6): its every member is an
    /// export (§17), and a constant is nothing the language provides.
    /// `m` is a member of an exported class, or of anything in an
    /// exported namespace.
    fn exported_constant(&self, m: &Member, owner: Option<&Class>, cx: &Context<'_>) {
        let MemberKind::Const(name, _) = &m.kind else {
            return;
        };
        // Its own `export` is an error already.
        if m.export {
            return;
        }
        let within = match owner {
            Some(c) if c.export => format!("class `{}`", c.name),
            _ => format!("namespace `{}`", cx.namespace.join(".")),
        };
        self.err(
            m.meta.span,
            format!("`export` marks what the language provides, and the constant `{name}` in the exported {within} is a value"),
        );
    }

    /// A getter and a setter of one JS name are one field (§6): at most
    /// one setter, which takes what the getter reads, less `undefined`
    /// (§9). A setter of a constant takes no value, and is no field's.
    fn properties<'m>(
        &self,
        members: impl IntoIterator<Item = &'m Member> + Clone,
        cx: &Context<'_>,
    ) {
        self.constants(members.clone());
        let js = |m: &Member| js_name(m).map(str::to_owned);
        let mut seen = HashSet::new();
        for s in members.clone() {
            let MemberKind::Set(_) = &s.kind else {
                continue;
            };
            let name = js(s);
            if !seen.insert((name.clone(), s.is_static)) {
                continue;
            }
            let field = |m: &&'m Member| js(m) == name && m.is_static == s.is_static;
            let of = |set: bool| {
                (members.clone().into_iter().filter(field))
                    .filter(move |m| matches!(m.kind, MemberKind::Set(_)) == set)
                    .filter(|m| matches!(m.kind, MemberKind::Set(_) | MemberKind::Get(_)))
                    .filter(move |m| !set || !m.params.is_empty())
            };
            if of(true).count() > 1 {
                let name = name.clone().unwrap_or_default();
                self.err(
                    s.meta.span,
                    format!("the property `{name}` has two setters: a property is one field, and a setter never overloads"),
                );
                continue;
            }
            let (Some(g), Some(s)) = (of(false).next(), of(true).next()) else {
                continue;
            };
            let [p] = s.params.as_slice() else {
                continue;
            };
            if !self.writes(&p.ty, &g.result, cx) {
                self.err(
                    g.meta.span,
                    format!(
                        "`{}` reads `{}`, which `{}` doesn't take: a property's setter takes what its getter reads, less `undefined`",
                        member_label(g),
                        crate::text::print_type(&g.result),
                        member_label(s),
                    ),
                );
            }
        }
    }

    /// A constant member is the one property of its JS name (§6), among
    /// the statics or among the rest: no other constant, getter or setter
    /// has it.
    fn constants<'m>(&self, members: impl IntoIterator<Item = &'m Member> + Clone) {
        for (i, c) in members.clone().into_iter().enumerate() {
            let MemberKind::Const(name, _) = &c.kind else {
                continue;
            };
            let named = |m: &Member| {
                m.is_static == c.is_static
                    && m.meta.attrs.js.symbol().is_none()
                    && js_name(m) == Some(name)
            };
            for (j, other) in members.clone().into_iter().enumerate() {
                match other.kind {
                    _ if !named(other) => {}
                    MemberKind::Const(..) if j < i => self.err(
                        c.meta.span,
                        format!("the constant `{name}` is declared twice"),
                    ),
                    MemberKind::Get(_) | MemberKind::Set(_) => self.err(
                        other.meta.span,
                        format!(
                            "the property `{name}` is a constant, and has `{}` too: a constant is the one property of its name",
                            member_label(other)
                        ),
                    ),
                    _ => {}
                }
            }
        }
    }

    /// Whether a setter of `set` writes what a getter of `get` reads: the
    /// one type, with `null` where the getter reads `null`, and only where
    /// it may (a `?` reads it in the default mode). An export's `?` takes
    /// what `!` does.
    fn writes(&self, set: &Type, get: &Type, cx: &Context<'_>) -> bool {
        writes(&self.keys, set, get, cx)
    }

    /// Each associated type matches on a concretely bounded parameter of
    /// `c`, with one well-typed row per element of the bound, in order.
    fn assoc(&self, c: &'a Class, cx: &Context<'a>) {
        let mut names = HashSet::new();
        for a in &c.assoc {
            let span = a.meta.span;
            if !a.meta.attrs.feature.is_empty() || a.meta.attrs.deprecated.is_some() {
                self.err(
                    span,
                    "`@feature` and `@deprecated` go on the class of an associated type",
                );
            }
            let what = format!("`{}.{}`", c.name, a.name);
            if !names.insert(a.name.as_str()) || c.tparams.iter().any(|p| p.name == a.name) {
                self.err(span, format!("{what} is declared twice"));
            }
            let Some(p) = c.tparams.iter().find(|p| p.name == a.param) else {
                self.err(
                    span,
                    format!(
                        "{what} matches `{}`, which isn't a type parameter of `{}`",
                        a.param, c.name
                    ),
                );
                continue;
            };
            let Some(Bound::In(bound)) = &p.bound else {
                self.err(
                    span,
                    format!("{what} matches `{}`, which has no `in (..)` bound", a.param),
                );
                continue;
            };
            let keys: Vec<&Type> = a.rows.iter().map(|(k, _)| k).collect();
            if keys != bound.iter().collect::<Vec<_>>() {
                let bound: Vec<String> = bound.iter().map(crate::text::print_type).collect();
                self.err(
                    span,
                    format!(
                        "{what} needs one row per element of `{}`'s bound, in order: {}",
                        a.param,
                        bound.join(", ")
                    ),
                );
            }
            for (_, t) in &a.rows {
                self.ty(t, Pos::Inner, cx, span);
                if self.mentions_assoc(t, cx) {
                    self.err(span, format!("{what}: a row can't name an associated type"));
                }
            }
        }
    }

    fn mentions_assoc(&self, t: &Type, cx: &Context<'a>) -> bool {
        let mut found = false;
        t.walk(&mut |t| {
            if let Type::Named(r) = t {
                found |= cx.assoc(&r.path).is_some();
            }
        });
        found
    }

    fn export_class(&self, c: &'a Class, cx: &Context<'a>) {
        let span = c.meta.span;
        if cx.module.is_some() {
            self.err(span, "a `module` block describes imports; it can't export");
        }
        let Some(parent) = c.extends.first() else {
            return;
        };
        let base = match self.symbols.resolve(&parent.path, cx) {
            Some(Target::Decl(_, TypeDecl::Class(b))) => b,
            _ => return,
        };
        if base.kind != ClassKind::Class || base.export {
            self.err(
                span,
                format!(
                    "`export class {}` may extend only an imported class, not `{}`",
                    c.name,
                    path(&parent.path)
                ),
            );
        }
    }

    fn enum_(&self, e: &'a Enum, cx: &Context<'a>, exported: bool) {
        let span = e.meta.span;
        for m in &e.members {
            if !m.is_static {
                self.err(
                    m.meta.span,
                    format!("an enum's members are statics; `{}` isn't", e.name),
                );
            }
            self.member(m, None, Pos::ImportParam, cx, true);
            if exported {
                self.exported_constant(m, None, cx);
            }
        }
        self.constants(&e.members);
        self.builtin_name(span, &e.name);
        let mut p = cx
            .namespace
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        p.push(e.name.clone());
        let this = EnumRef {
            loc: Some(Location {
                module: cx.module.map(Into::into),
                path: p,
            }),
            lib: cx.lib,
            decl: e,
        };
        let flat = match enums::flatten(&self.symbols, this) {
            Ok(f) => Some(f),
            Err(errs) => {
                // Bases that don't resolve are fine in a fragment.
                let errs: Vec<Error> = errs
                    .into_iter()
                    .filter(|x| {
                        !(self.opts.allow_unresolved && x.message.ends_with("isn't declared"))
                    })
                    .collect();
                let none = errs.is_empty();
                self.errors.borrow_mut().extend(errs);
                if none && e.extends.is_empty() {
                    None
                } else {
                    return;
                }
            }
        };
        let carrier = match &flat {
            Some(f) => match f.shape {
                Shape::Carrier(c) => Some(c),
                _ => None,
            },
            None => e.carrier,
        };
        if flat.as_ref().is_some_and(|f| f.arms.is_empty()) {
            self.err(span, format!("`{}` has no arms", e.name));
        }
        for a in &e.arms {
            self.arm(a, carrier, cx);
        }
        if let Some(f) = &flat {
            let mut literals: HashMap<&Literal, &str> = HashMap::new();
            for fa in &f.arms {
                for j in &fa.arm.meta.attrs.js {
                    if let JsEntry::Literal(l) = j {
                        if let Some(other) = literals.insert(l, &fa.arm.name) {
                            self.err(
                                fa.arm.meta.span,
                                format!(
                                    "arms `{other}` and `{}` both have the literal {}",
                                    fa.arm.name,
                                    crate::text::literal(l)
                                ),
                            );
                        }
                    }
                }
            }
        }
    }

    fn arm(&self, a: &'a Arm, carrier: Option<Scalar>, cx: &Context<'a>) {
        let span = a.meta.span;
        self.annotated_arm(&a.meta);
        if matches!(a.value, Some(ArmValue::Alias(_))) {
            return;
        }
        if a.meta.attrs.once {
            self.err(span, "`@once` goes inline on a callback parameter");
        }
        let unit = a.payload.is_empty();
        let fallback = a.meta.attrs.fallback;
        let mut literals = 0;
        for j in &a.meta.attrs.js {
            match j {
                JsEntry::Literal(_) if carrier.is_some() => self.err(
                    span,
                    format!(
                        "arm `{}` of a carrier enum crosses as its number, and has no literal",
                        a.name
                    ),
                ),
                JsEntry::Literal(_) if !unit || fallback => self.err(
                    span,
                    format!(
                        "only a unit arm that isn't `@fallback` has a literal, not `{}`",
                        a.name
                    ),
                ),
                JsEntry::Literal(Literal::Null) => self.err(
                    span,
                    format!(
                        "arm `{}`'s literal is a string, a number or a boolean: `null` is an empty",
                        a.name
                    ),
                ),
                JsEntry::Literal(Literal::Int(n)) if !is_safe_integer(*n as f64) => self.err(
                    span,
                    format!(
                        "arm `{}`'s literal {n} is no safe integer, so it's no JS number of its own",
                        a.name
                    ),
                ),
                JsEntry::Literal(_) => literals += 1,
                JsEntry::Instance(_) if unit => self.err(
                    span,
                    format!(
                        "an `instance` tests a payload, which arm `{}` lacks",
                        a.name
                    ),
                ),
                JsEntry::Instance(preds) => {
                    self.instance(span, &format!("arm `{}`", a.name), preds, cx)
                }
                JsEntry::New(_) | JsEntry::Args(_) if a.payload != [Type::StrBox] => self.err(
                    span,
                    format!(
                        "`new` and `args` make the JS error of a `(Str)` arm, which `{}` isn't",
                        a.name
                    ),
                ),
                JsEntry::New(p) if self.struct_at(p, cx) => self.err(
                    span,
                    format!(
                        "the `new` of arm `{}` names the struct `{}`, which has no constructor",
                        a.name,
                        path(p)
                    ),
                ),
                JsEntry::New(p) => {
                    if let Some((_, TypeDecl::Class(c))) = self.symbols.resolve_decl(p, cx) {
                        if c.kind == ClassKind::Interface {
                            self.err(
                                span,
                                format!(
                                    "the `new` of arm `{}` names the interface `{}`, which has no constructor",
                                    a.name, c.name
                                ),
                            );
                        }
                    }
                }
                JsEntry::Args(t) => {
                    let ok = |e: &Expr| match e {
                        Expr::Lit(_) | Expr::Undefined => true,
                        e => e.as_name() == Some(PAYLOAD),
                    };
                    if !t.iter().all(ok) {
                        self.err(
                            span,
                            format!(
                                "the `args` of arm `{}` are `{PAYLOAD}` and constants",
                                a.name
                            ),
                        );
                    }
                }
                _ => self.err(
                    span,
                    format!(
                        "arm `{}` takes only a literal, an `instance`, and a `(Str)` arm's `new` and `args`",
                        a.name
                    ),
                ),
            }
        }
        if literals > 1 {
            self.err(span, format!("arm `{}` has more than one literal", a.name));
        }
        if let Some(c) = carrier {
            if !unit {
                self.err(
                    span,
                    format!(
                        "arm `{}` of a `{}` carrier enum can't have a payload",
                        a.name,
                        c.name()
                    ),
                );
            }
            if fallback {
                self.err(
                    span,
                    format!(
                        "a `{}` carrier enum is an open set, and has no `@fallback`",
                        c.name()
                    ),
                );
            }
        } else if unit && !fallback && literals == 0 {
            self.err(
                span,
                format!("unit arm `{}` needs its JS literal, `@js(\"...\")`", a.name),
            );
        }
        if fallback && a.payload.len() > 1 {
            self.err(
                span,
                format!(
                    "`@fallback` arm `{}` keeps the value in at most one payload",
                    a.name
                ),
            );
        }
        for t in &a.payload {
            self.ty(t, Pos::Value, cx, span);
        }
    }

    /// `enum_static`: an enum's static, which has no class owner.
    fn member(
        &self,
        m: &'a Member,
        owner: Option<&'a Class>,
        role: Pos,
        cx: &Context<'a>,
        enum_static: bool,
    ) {
        let span = m.meta.span;
        let mcx = cx.with_tparams(&m.tparams);
        self.tparams(span, &m.tparams, &mcx);
        let label = member_label(m);
        if owner.is_some() && m.export {
            self.err(
                span,
                format!("`export` marks top-level members; `{label}` is a class member"),
            );
        }
        if owner.is_none() && m.is_static && !enum_static {
            self.err(
                span,
                format!("`static` applies to class members, not `{label}`"),
            );
        }
        if let MemberKind::Const(name, value) = &m.kind {
            return self.constant(m, name, value, owner);
        }
        match &m.kind {
            MemberKind::New(_) if owner.is_none() => {
                self.err(span, "a constructor must be inside a class or interface")
            }
            MemberKind::Get(_) if m.result == Type::Unit => {
                self.err(span, format!("getter `{label}` needs a result"))
            }
            MemberKind::Set(_) if m.result != Type::Unit => {
                self.err(span, format!("setter `{label}` can't have a result"))
            }
            MemberKind::Set(_) if m.params.is_empty() => {
                let args = m.meta.attrs.js.args().map(<[_]>::len);
                if args != Some(1) {
                    self.err(
                        span,
                        format!("setter `{label}` has no parameter, so `@js(args = (...))` must give its one value"),
                    );
                }
            }
            MemberKind::Set(_) => {
                let one = match m.meta.attrs.js.args() {
                    Some([e]) => !matches!(e, Expr::Spread(_)),
                    Some(_) => false,
                    None => true,
                };
                if !one {
                    self.err(
                        span,
                        format!("setter `{label}` takes the one value `@js(args = (...))` gives, and not a spread"),
                    );
                }
            }
            _ => {}
        }
        if m.meta.attrs.fallback {
            self.err(span, "`@fallback` goes on an enum arm");
        }
        if m.meta.attrs.once {
            self.err(span, "`@once` goes inline on a callback parameter");
        }
        self.annotated(&m.meta);

        let mut names = HashSet::new();
        for p in &m.params {
            if !names.insert(p.name.as_str()) {
                self.err(p.span, format!("parameter `{}` is declared twice", p.name));
            }
            self.ty(&p.ty, role, &mcx, p.span);
            if p.rest {
                self.rest(m, p, &label);
            }
            if p.unshared && !is_view(&p.ty) {
                self.err(
                    p.span,
                    format!("`@js(unshared)` applies to a view, not `{}`", p.name),
                );
            }
            if p.once {
                let (t, ..) = self.symbols.empties(&p.ty, cx);
                let callback = matches!(self.symbols.head(&t, cx), Type::Fn(_));
                if !callback {
                    self.err(
                        p.span,
                        format!("`@once` applies to a callback parameter, not `{}`", p.name),
                    );
                } else if role == Pos::ExportParam {
                    self.err(
                        p.span,
                        format!("`@once` applies to a callback the language provides; `{}` comes from JS", p.name),
                    );
                }
            }
        }
        self.ty(&m.result, Pos::Result, &mcx, span);
        if let Some(t) = &m.throws {
            self.throws(t, &mcx, span);
        }
        self.member_js(m, owner, &mcx, role == Pos::ExportParam);
    }

    /// A constant (§6) is a value, and no call: a number that its type,
    /// a number scalar, holds, and a static where it has an owner.
    fn constant(&self, m: &Member, name: &str, value: &Literal, owner: Option<&Class>) {
        let span = m.meta.span;
        if let Some(c) = owner.filter(|_| !m.is_static) {
            self.err(
                span,
                format!(
                    "a constant of a class or interface is `static`; `{name}` of `{}` isn't",
                    c.name
                ),
            );
        }
        if m.export {
            self.err(
                span,
                format!("`export` marks what the language provides, and the constant `{name}` is a value"),
            );
        }
        if !m.meta.attrs.js.is_empty() {
            self.err(
                span,
                format!("the constant `{name}` takes no `@js(...)`: it is a value, and no call"),
            );
        }
        if m.meta.attrs.fallback {
            self.err(span, "`@fallback` goes on an enum arm");
        }
        if m.meta.attrs.once {
            self.err(span, "`@once` goes inline on a callback parameter");
        }
        self.annotated(&m.meta);
        if !m.tparams.is_empty() || !m.params.is_empty() || m.throws.is_some() {
            self.err(
                span,
                format!("the constant `{name}` has no parameters, type parameters or `throws`"),
            );
        }
        let number = matches!(value, Literal::Int(_) | Literal::Float(_));
        if !number {
            self.err(
                span,
                format!(
                    "the constant `{name}` has the value `{}`: a constant is a number",
                    crate::text::literal(value)
                ),
            );
        }
        match &m.result {
            Type::Scalar(s) if *s != Scalar::Bool => {
                if number && !s.holds(value) {
                    self.err(
                        span,
                        format!(
                            "the constant `{name}` is a `{}`, which doesn't hold `{}`: a constant's value is exactly a value of its type",
                            s.name(),
                            crate::text::literal(value)
                        ),
                    );
                }
            }
            t => self.err(
                span,
                format!(
                    "the constant `{name}` has the type `{}`: a constant is a number scalar, `i8` to `u64`, `i53`, `u53`, `f16`, `f32` or `f64`",
                    crate::text::print_type(t)
                ),
            ),
        }
    }

    /// A rest parameter (§7) is the last one, a sequence whose elements JS
    /// takes as the call's remaining arguments.
    fn rest(&self, m: &Member, p: &Param, label: &str) {
        let name = &p.name;
        if !m.params.last().is_some_and(|last| std::ptr::eq(last, p)) {
            self.err(
                p.span,
                format!("the rest parameter `...{name}` must be the last parameter"),
            );
        }
        if !matches!(p.ty, Type::Array(_) | Type::ArrBox(_) | Type::Vec(_)) {
            self.err(
                p.span,
                format!(
                    "`...{name}`: a rest parameter is a sequence, an `arr<T>`, `Arr<T>` or `T[]`"
                ),
            );
        }
        if matches!(m.kind, MemberKind::Set(_)) {
            self.err(
                p.span,
                format!("setter `{label}` takes one value, and not a rest parameter"),
            );
        }
        let js = &m.meta.attrs.js;
        let what = match () {
            () if js.object().is_some() => "builds an object",
            () if js.contains(&JsEntry::Setter) => "writes a property",
            () if m.indexing().is_some() => "indexes its receiver",
            () => return,
        };
        self.err(
            p.span,
            format!("`{label}` {what}, and has no JS call to take a rest parameter"),
        );
    }

    /// `incoming`: an export, whose templates are patterns (§7).
    fn member_js(&self, m: &'a Member, owner: Option<&'a Class>, cx: &Context<'a>, incoming: bool) {
        let span = m.meta.span;
        let label = member_label(m);
        let mut kinds: HashMap<&str, usize> = HashMap::new();
        let mut lets: HashMap<&'a str, Value<'a>> = HashMap::new();
        let params: HashSet<&str> = m.params.iter().map(|p| p.name.as_str()).collect();
        let mut args: Option<&'a [Expr]> = None;
        let mut object: Option<&'a Expr> = None;
        // The parameters a `let` or a `cancel` reads.
        let mut read: HashSet<&'a str> = HashSet::new();
        for j in &m.meta.attrs.js {
            let kind = match j {
                JsEntry::Literal(_) => {
                    self.err(span, format!("`{label}`: a literal goes on an enum arm"));
                    continue;
                }
                JsEntry::Instance(_) => {
                    self.err(
                        span,
                        format!(
                            "`{label}`: `instance` goes on a class, an interface or an enum arm"
                        ),
                    );
                    continue;
                }
                JsEntry::Name(n) => {
                    self.rename(span, n);
                    "name"
                }
                JsEntry::New(p) => {
                    if !matches!(m.kind, MemberKind::New(_))
                        || incoming
                        || owner.is_some_and(|c| c.export)
                        || m.meta.attrs.js.object().is_some()
                    {
                        self.err(
                            span,
                            format!(
                                "`@js(new = {})` applies to an imported constructor, not `{label}`",
                                path(p)
                            ),
                        );
                    }
                    if let Base::Module(spec) = &p.base {
                        let known = self
                            .ir
                            .items
                            .iter()
                            .any(|d| matches!(d, Decl::Module(b) if b.spec == *spec));
                        if !known {
                            self.err(span, format!("`@js(new = {})` names the module {spec:?}, which has no `module` block", path(p)));
                        }
                    }
                    "new"
                }
                JsEntry::Object(f) => {
                    // Read outgoing only: an export's would be a pattern.
                    if !matches!(m.kind, MemberKind::New(_))
                        || incoming
                        || owner.is_some_and(|c| c.export)
                    {
                        self.err(
                            span,
                            format!(
                                "`@js(object)` applies to an imported constructor, not `{label}`"
                            ),
                        );
                    }
                    object = Some(f);
                    "object"
                }
                JsEntry::Index => {
                    let write = m.params.len() == 2 && m.result == Type::Unit;
                    if !matches!(m.kind, MemberKind::Method(_)) || !(m.params.len() == 1 || write) {
                        self.err(
                            span,
                            format!("`@js(index)` applies to a method taking an index, or an index and a value to set with no result; not `{label}`"),
                        );
                    }
                    "index"
                }
                JsEntry::Delete => {
                    if !matches!(m.kind, MemberKind::Method(_))
                        || m.params.len() != 1
                        || m.result != Type::Unit
                    {
                        self.err(
                            span,
                            format!("`@js(delete)` applies to a method taking an index, with no result; not `{label}`"),
                        );
                    }
                    "delete"
                }
                JsEntry::Call => {
                    if !matches!(m.kind, MemberKind::Method(_)) || m.is_static || owner.is_none() {
                        self.err(
                            span,
                            format!("`@js(call)` applies to an instance method of a class or interface, not `{label}`"),
                        );
                    }
                    "call"
                }
                JsEntry::Getter => {
                    if !matches!(m.kind, MemberKind::Method(_)) || !m.params.is_empty() {
                        self.err(
                            span,
                            format!(
                                "`@js(getter)` applies to a method of no parameter, not `{label}`"
                            ),
                        );
                    }
                    "getter"
                }
                JsEntry::Setter => {
                    if !matches!(m.kind, MemberKind::Method(_))
                        || m.params.len() != 1
                        || m.result != Type::Unit
                    {
                        self.err(
                            span,
                            format!("`@js(setter)` applies to a method of one parameter and no result, not `{label}`"),
                        );
                    }
                    "setter"
                }
                JsEntry::Optional => {
                    let method = matches!(m.kind, MemberKind::Method(_)) && !m.is_static;
                    if !method || owner.is_none_or(|c| c.export) || incoming {
                        self.err(
                            span,
                            format!("`@js(optional)` applies to an imported instance method, not `{label}`"),
                        );
                    }
                    "optional"
                }
                JsEntry::Symbol(s) => {
                    if matches!(m.kind, MemberKind::New(_)) {
                        self.err(
                            span,
                            format!("`@js(symbol = {s})` applies to a method, getter or setter, not `{label}`"),
                        );
                    }
                    if m.meta
                        .attrs
                        .js
                        .iter()
                        .any(|e| matches!(e, JsEntry::Name(_)))
                    {
                        self.err(
                            span,
                            format!("`{label}`: `@js(symbol = {s})` names the JS member; it excludes `name`"),
                        );
                    }
                    if !WELL_KNOWN_SYMBOLS.contains(&s.as_str()) {
                        self.err(span, format!("`{s}` isn't a well-known symbol"));
                    }
                    "symbol"
                }
                JsEntry::This(p) => {
                    self.err(
                        span,
                        format!("`@js(this = {p})` on `{label}` isn't supported yet (IR.md §22)"),
                    );
                    "this"
                }
                JsEntry::Args(t) => {
                    args = Some(t);
                    "args"
                }
                JsEntry::Super(t) => {
                    let ok =
                        matches!(m.kind, MemberKind::New(_)) && owner.is_some_and(|c| c.export);
                    if !ok {
                        self.err(span, format!("`@js(super = ...)` applies to an exported class's constructor, not `{label}`"));
                    }
                    let mut scope = Scope::new(m, cx, &lets, false);
                    self.template(t, "super", &mut scope, span, false);
                    // The constructor takes what `super` doesn't.
                    self.uses(&scope, "super", None, span);
                    "super"
                }
                JsEntry::Let(name, e) => {
                    if incoming {
                        self.err(span, format!("`let {name}` on `{label}` binds nothing: an export's arguments come from JS"));
                    }
                    if params.contains(name.as_str()) || lets.contains_key(name.as_str()) {
                        self.err(span, format!("`let {name}` is already a name in `{label}`"));
                    }
                    let mut scope = Scope::new(m, cx, &lets, false);
                    let v = self.expr(e, &mut scope, span);
                    self.no_pointer_uses(&scope, span);
                    read.extend(scope.uses.keys());
                    lets.insert(name, v);
                    continue;
                }
                JsEntry::Cancel(e) => {
                    if !matches!(m.result, Type::Future(..)) {
                        self.err(span, format!("`@js(cancel = ...)` needs a `future` result, which `{label}` lacks"));
                    }
                    let mut scope = Scope::new(m, cx, &lets, true);
                    self.expr(e, &mut scope, span);
                    self.no_pointer_uses(&scope, span);
                    read.extend(scope.uses.keys());
                    "cancel"
                }
            };
            *kinds.entry(kind).or_default() += 1;
        }
        for (k, n) in &kinds {
            if *n > 1 {
                self.err(span, format!("`{label}` has more than one `@js({k} ...)`"));
            }
        }
        if kinds.contains_key("index") && kinds.contains_key("delete") {
            self.err(
                span,
                format!("`{label}`: `@js(index)` and `@js(delete)` exclude each other"),
            );
        }
        let element = ["index", "delete"]
            .into_iter()
            .find(|k| kinds.contains_key(k));
        if let Some(k) = element {
            for other in ["name", "symbol", "args", "cancel", "optional"] {
                if kinds.contains_key(other) {
                    self.err(
                        span,
                        format!("`{label}`: `@js({k})` has a key in place of a JS name and makes no call, so it excludes `{other}`"),
                    );
                }
            }
            if incoming || owner.is_some_and(|c| c.export) {
                self.err(
                    span,
                    format!("`@js({k})` applies to an import, not `{label}`"),
                );
            }
            // A module's own scope is no object: the globals and a
            // namespace are.
            if owner.is_none() && cx.module.is_some() && cx.namespace.is_empty() {
                self.err(
                    span,
                    format!("`{label}`: `@js({k})` at the top of a module has no object to access an element of"),
                );
            }
        }
        if kinds.contains_key("call") {
            for other in ["name", "symbol", "index", "delete", "getter", "setter"] {
                if kinds.contains_key(other) {
                    self.err(
                        span,
                        format!("`{label}`: `@js(call)` calls its receiver directly, so it excludes `{other}`"),
                    );
                }
            }
            if incoming || owner.is_some_and(|c| c.export) {
                self.err(
                    span,
                    format!("`@js(call)` applies to an import, not `{label}`"),
                );
            }
        }
        let access = ["getter", "setter"]
            .into_iter()
            .filter(|k| kinds.contains_key(k));
        match access.collect::<Vec<_>>()[..] {
            [_, _] => self.err(
                span,
                format!("`{label}`: `@js(getter)` and `@js(setter)` exclude each other"),
            ),
            [k] => {
                for other in ["args", "index", "delete", "this"] {
                    if kinds.contains_key(other) {
                        self.err(
                            span,
                            format!("`{label}`: `@js({k})` reads or writes the property, so it excludes `{other}`"),
                        );
                    }
                }
            }
            _ => {}
        }
        let mut scope = Scope::new(m, cx, &lets, false);
        if let Some(t) = args {
            self.template(t, "args", &mut scope, span, incoming);
            self.uses(&scope, "args", Some(&read), span);
        }
        let Some(e) = object else {
            return;
        };
        if args.is_some() {
            self.err(
                span,
                format!("`{label}`: `@js(object)` builds the object, so it excludes `args`"),
            );
        }
        let this = owner.map(|c| {
            Type::Named(TypeRef {
                path: Path::new([c.name.as_str()]),
                args: c.tparams.iter().map(|p| Type::named([&p.name])).collect(),
            })
        });
        let mut scope = Scope::new(m, cx, &lets, false);
        match e {
            Expr::Fill { over: None, fields } => {
                self.fill(None, fields, this.as_ref(), &mut scope, span, false)
            }
            e => self.err(
                span,
                format!(
                    "`@js(object = {})` on `{label}` isn't a fill, `{{ field = <expr>, ... }}`",
                    crate::text::print_expr(e)
                ),
            ),
        }
        self.uses(&scope, "object", Some(&read), span);
    }

    fn no_pointer_uses(&self, scope: &Scope<'_, 'a>, span: Span) {
        for p in &scope.member.params {
            if is_view(&p.ty) && scope.uses.contains_key(p.name.as_str()) {
                self.err(
                    span,
                    format!("the view `{}` is used only in `@js(args)`", p.name),
                );
            }
        }
    }

    fn template(
        &self,
        t: &'a [Expr],
        which: &str,
        scope: &mut Scope<'_, 'a>,
        span: Span,
        incoming: bool,
    ) {
        let label = member_label(scope.member);
        for (i, e) in t.iter().enumerate() {
            match e {
                Expr::Spread(n) => {
                    if i + 1 != t.len() {
                        self.err(
                            span,
                            format!("`...{n}` must be the last element of `@js({which})`"),
                        );
                    }
                    let rest = |p: &Param| p.name == *n && p.rest;
                    match scope.read(n, true) {
                        Some(_) if scope.member.params.iter().any(rest) => {}
                        Some(_) => self.err(
                            span,
                            format!("`...{n}` spreads a rest parameter, which `{n}` isn't declared as (`...{n}: T`)"),
                        ),
                        None => self.err(
                            span,
                            format!("`@js({which})`: `{label}` has no parameter `{n}`"),
                        ),
                    }
                }
                // An argument's fill is a pattern on the object it binds.
                Expr::Fill {
                    over: Some(p),
                    fields,
                } => self.fill(Some(p), fields, None, scope, span, incoming),
                e => {
                    let binds = e.as_name().and_then(|n| param_type(scope.member, n));
                    if incoming && binds.is_none() {
                        self.pattern(e, scope, span);
                    }
                    self.expr(e, scope, span);
                }
            }
        }
    }

    /// A template supplies each parameter at most once, so it inverts.
    /// Given those a `let` reads, it reads every other one.
    fn uses(&self, scope: &Scope<'_, 'a>, which: &str, read: Option<&HashSet<&str>>, span: Span) {
        for p in &scope.member.params {
            let name = p.name.as_str();
            let n = scope.uses.get(name);
            if n.is_some_and(|n| *n > 1) {
                self.err(
                    span,
                    format!(
                        "`{name}` appears more than once in `@js({which})`, so it can't be inverted"
                    ),
                );
            }
            if n.is_none() && read.is_some_and(|r| !r.contains(name)) {
                self.err(
                    span,
                    format!(
                        "`@js({which})` never uses the parameter `{name}` of `{}`",
                        member_label(scope.member)
                    ),
                );
            }
        }
    }

    /// A fill (§7): a copy of the nullable parameter or the `let` it's
    /// over, with each field set once. Building `of`, a class or an
    /// interface, each is a property of it by its JS name, or else a key
    /// of its `@js(index)` getter, set to a value it holds.
    fn fill(
        &self,
        over: Option<&'a str>,
        fs: &'a [(String, Expr)],
        of: Option<&Type>,
        scope: &mut Scope<'_, 'a>,
        span: Span,
        incoming: bool,
    ) {
        let what = match (over, of) {
            (Some(p), _) => format!("{p}? {{..}}"),
            (None, Some(_)) => "@js(object)".into(),
            (None, None) => "{..}".into(),
        };
        let what = what.as_str();
        match over.map(|p| (p, scope.read(p, true))) {
            None | Some((_, Some(Type::Nullable(..)))) => {}
            Some((_, Some(_))) => self.err(span, format!("`{what}` fills a nullable parameter")),
            // An object the bridge makes for the call.
            Some((p, None)) if !incoming && scope.lets.contains_key(p) => {}
            Some((p, None)) => self.err(
                span,
                format!(
                    "`{what}`: `{}` has no parameter `{p}`",
                    member_label(scope.member)
                ),
            ),
        }
        let cx = scope.cx;
        let props = of.and_then(|t| crate::keyed::js_fields(&self.symbols, t, cx));
        let mut set = HashSet::new();
        for (f, x) in fs {
            if !set.insert(f.as_str()) {
                self.err(span, format!("`{what}` sets `{f}` twice"));
            }
            let bind = x.as_name().and_then(|n| param_type(scope.member, n));
            if incoming && bind.is_none() {
                self.pattern(x, scope, span);
            }
            self.expr(x, scope, span);
            let held = match &props {
                None => continue,
                Some((ps, open)) => match (ps.iter().find(|p| p.0 == *f), open) {
                    (Some(p), _) => &p.1,
                    (None, Some(t)) => t,
                    (None, None) => {
                        let of = of.map(|t| self.keys.ty(t, cx)).unwrap_or_default();
                        self.err(
                            span,
                            format!("`{what}` sets `{f}`, which isn't a property of `{of}`"),
                        );
                        continue;
                    }
                },
            };
            let value = crate::text::print_expr(x);
            let value = match (x, bind) {
                (Expr::Lit(l), _) if !self.holds(held, &Type::Lit(l.clone()), cx) => value,
                (_, Some(t)) if !self.holds(held, t, cx) => {
                    format!("{value}: {}", self.keys.ty(t, cx))
                }
                _ => continue,
            };
            self.err(
                span,
                format!(
                    "`{what}`: the property `{f}` is `{}`, which doesn't hold `{value}`",
                    self.keys.ty(held, cx)
                ),
            );
        }
    }

    /// What the lookup `t`, over the map `m`, states that it reads as
    /// with its keys erased (§13): one that leaves a key open states it,
    /// on the last index of its chain, and every property it reads is
    /// that type.
    fn stated(
        &self,
        t: &'a Type,
        m: &Type,
        top: Option<&'a Type>,
        pos: Pos,
        cx: &Context<'a>,
        span: Span,
    ) {
        let text = || crate::text::print_type(t);
        let mut inner = m;
        while let Type::Index(m, _, top) = inner {
            if top.is_some() {
                self.err(
                    span,
                    format!(
                        "`{}`: only the last index of a lookup states what it reads as",
                        text()
                    ),
                );
            }
            inner = m;
        }
        match (crate::keyed::open(t), top) {
            (true, None) => self.err(
                span,
                format!(
                    "`{0}`: a lookup by a key left open states what it reads as, `{0} = T`",
                    text()
                ),
            ),
            (false, Some(_)) => self.err(
                span,
                format!(
                    "`{}`: a lookup by literal keys is its property, and states no type",
                    text()
                ),
            ),
            (true, Some(top)) => {
                self.ty(top, pos, cx, span);
                let values = crate::keyed::values(&self.symbols, t, cx).unwrap_or_default();
                for v in values {
                    let v = crate::keyed::erased(&self.symbols, &v, cx);
                    // An enum names no type parameter: one is any value.
                    let closed = v.map_named(&|r| {
                        matches!(self.symbols.resolve(&r.path, cx), Some(Target::TypeParam))
                            .then_some(Type::Any)
                    });
                    let read = [&v, &closed].iter().any(|v| self.holds(top, v, cx));
                    if !read && !self.descends(top, &v, cx) {
                        self.err(
                            span,
                            format!(
                                "`{}`: a property is `{}`, which `{}` isn't, nor has as an arm",
                                text(),
                                self.keys.ty(&v, cx),
                                crate::text::print_type(top),
                            ),
                        );
                    }
                }
            }
            (false, None) => {}
        }
    }

    /// Whether the class `v` names is or extends the one `top` names,
    /// which a lookup may state for it, under the empties `v` has.
    fn descends(&self, top: &Type, v: &Type, cx: &Context<'_>) -> bool {
        let (top, tu, tn) = self.symbols.empties(top, cx);
        let (v, vu, vn) = self.symbols.empties(v, cx);
        let (Type::Named(top), Type::Named(v)) = (self.symbols.head(&top, cx), v) else {
            return false;
        };
        let top = self.symbols.absolute_path(&top.path, cx);
        let class = self.symbols.absolute_path(&v.path, cx) == top
            || crate::keyed::ancestors(&self.symbols, &v.path, cx).contains(&top);
        (tu || !vu) && (tn || !vn) && class
    }

    /// Whether a property of type `p` holds a `v` (§7): `p` itself, `p`
    /// less its empties, or arms of its union. A constant is its literal
    /// type, and `null` the empty it is.
    fn holds(&self, p: &Type, v: &Type, cx: &Context<'_>) -> bool {
        let (p, pu, pn) = self.symbols.empties(p, cx);
        // What holds any value holds an empty one too.
        if self.within(&p, &Type::Any, cx, 0) {
            return true;
        }
        if *v == Type::Lit(Literal::Null) {
            return pn;
        }
        let (v, vu, vn) = self.symbols.empties(v, cx);
        (pu || !vu) && (pn || !vn) && self.within(&p, &v, cx, 0)
    }

    fn within(&self, p: &Type, v: &Type, cx: &Context<'_>, depth: usize) -> bool {
        within(&self.keys, p, v, cx, depth)
    }

    /// An expression in an incoming template matches by `===`, so it's a
    /// constant: no parameters, `let`s or calls.
    fn pattern(&self, e: &Expr, scope: &Scope<'_, 'a>, span: Span) {
        let constant = match e {
            Expr::Lit(_) | Expr::Undefined => true,
            Expr::Array(_) | Expr::Fill { .. } | Expr::Spread(_) => false,
            Expr::Ref { path, call } => {
                call.is_none()
                    && path[0] != "$result"
                    && param_type(scope.member, &path[0]).is_none()
                    && !scope.lets.contains_key(path[0].as_str())
            }
        };
        if !constant {
            self.err(
                span,
                format!(
                    "`{}` in `@js(args)` of export `{}` can't be matched: an incoming pattern takes parameters, constants and constant paths",
                    crate::text::print_expr(e),
                    member_label(scope.member)
                ),
            );
        }
    }

    fn expr(&self, e: &'a Expr, scope: &mut Scope<'_, 'a>, span: Span) -> Value<'a> {
        let (segs, call) = match e {
            Expr::Lit(_) | Expr::Undefined => return Value::Unknown,
            Expr::Array(elems) => {
                for x in elems {
                    self.expr(x, scope, span);
                }
                return Value::Unknown;
            }
            Expr::Fill { over, fields } => {
                self.fill(over.as_deref(), fields, None, scope, span, false);
                return Value::Unknown;
            }
            Expr::Spread(n) => {
                self.err(span, format!("`...{n}` is a template's last element"));
                return Value::Unknown;
            }
            Expr::Ref { path, call } => (path.as_slice(), call.as_deref()),
        };
        let head = segs[0].as_str();
        if scope.member.params.iter().any(|p| p.rest && p.name == head) {
            self.err(
                span,
                format!(
                    "`{head}` is a rest parameter, which a template reads as `...{head}` alone"
                ),
            );
        }
        let (mut value, rest) = if head == "$result" {
            if !scope.result {
                self.err(span, "`$result` is only in scope in `@js(cancel = ...)`");
            }
            (Value::Unknown, &segs[1..])
        } else if let Some(t) = scope.read(head, segs.len() == 1) {
            (Value::Instance(t.clone(), scope.cx.clone()), &segs[1..])
        } else if let Some(v) = scope.lets.get(head) {
            (v.clone(), &segs[1..])
        } else {
            match self.static_head(segs, scope.cx) {
                Some((v, n)) => (v, &segs[n..]),
                None => {
                    // A bare name is a parameter, a `let` or a declaration.
                    if segs.len() == 1 && call.is_none() {
                        let label = member_label(scope.member);
                        self.err(
                            span,
                            format!("`{head}` isn't a parameter of `{label}` or a `let`"),
                        );
                    } else if !self.opts.allow_unresolved {
                        self.err(span, format!("`{}` names nothing in scope", segs.join(".")));
                    }
                    (Value::Unknown, &segs[segs.len()..])
                }
            }
        };
        for (i, seg) in rest.iter().enumerate() {
            let last = i + 1 == rest.len();
            value = self.access(value, seg, last && call.is_some(), span);
        }
        if rest.is_empty() && call.is_some() {
            if let Value::Static(..) = value {
                self.err(span, format!("`{}` isn't callable", segs.join(".")));
            }
        }
        for a in call.into_iter().flatten() {
            self.expr(a, scope, span);
        }
        value
    }

    /// The longest prefix of `segs` naming a class.
    fn static_head(&self, segs: &[String], cx: &Context<'a>) -> Option<(Value<'a>, usize)> {
        (1..=segs.len()).rev().find_map(|n| {
            let path = Path::new(segs[..n].iter().cloned());
            match self.symbols.resolve_decl(&path, cx)? {
                (loc, TypeDecl::Class(c)) => {
                    Some((Value::Static(c, loc, self.symbols.lib_of(&path, cx)), n))
                }
                _ => None,
            }
        })
    }

    /// `value.seg`, called when `call`.
    fn access(&self, value: Value<'a>, seg: &str, call: bool, span: Span) -> Value<'a> {
        let (class, loc, lib, is_static) = match value {
            Value::Unknown => return Value::Unknown,
            Value::Static(c, loc, lib) => (c, loc, lib, true),
            Value::Instance(t, cx) => match self.class_of(&t, &cx) {
                Some((c, loc, lib)) => (c, loc, lib, false),
                None => return Value::Unknown,
            },
        };
        let mut seen = HashSet::new();
        match self.find_member(class, &loc, lib, seg, is_static, &mut seen) {
            Some((m, mcx)) => match &m.kind {
                MemberKind::New(_) => Value::Instance(
                    Type::Named(TypeRef {
                        path: Path::new(loc.path.iter().cloned()),
                        args: Vec::new(),
                    }),
                    Context {
                        module: mcx.module,
                        lib: mcx.lib,
                        ..Context::default()
                    },
                ),
                MemberKind::Get(_) if !call => Value::Instance(m.result.clone(), mcx),
                MemberKind::Method(_) if call => Value::Instance(m.result.clone(), mcx),
                _ => Value::Unknown,
            },
            None => {
                let what = if is_static { "static member" } else { "member" };
                self.err(
                    span,
                    format!("`{}` has no {what} `{seg}`", crate::key::location(&loc)),
                );
                Value::Unknown
            }
        }
    }

    fn class_of(&self, t: &Type, cx: &Context<'a>) -> Option<(&'a Class, Location, Option<usize>)> {
        // A path through a nullable value is `undefined` when it's absent.
        let t = match t {
            Type::Nullable(t, _) => t,
            t => t,
        };
        let Type::Named(r) = t else {
            return None;
        };
        match self.symbols.resolve_decl(&r.path, cx)? {
            (loc, TypeDecl::Class(c)) => Some((c, loc, self.symbols.lib_of(&r.path, cx))),
            _ => None,
        }
    }

    /// A member named `seg`, here or inherited through `extends`, of the
    /// class at `loc` that `lib` declares.
    fn find_member(
        &self,
        class: &'a Class,
        loc: &Location,
        lib: Option<usize>,
        seg: &str,
        is_static: bool,
        seen: &mut HashSet<*const Class>,
    ) -> Option<(&'a Member, Context<'a>)> {
        if !seen.insert(class) {
            return None;
        }
        let cx = Context {
            lib,
            ..context_of(loc, lib.map_or(self.ir, |l| self.libs[l]))
        };
        let found = class.members.iter().find(|m| match &m.kind {
            MemberKind::New(None) => is_static && seg == "new",
            MemberKind::New(Some(n)) => is_static && seg == format!("new:{n}"),
            MemberKind::Method(n) | MemberKind::Get(n) => m.is_static == is_static && n == seg,
            // A template reads a call's result, which a constant has none of.
            MemberKind::Set(_) | MemberKind::Const(..) => false,
        });
        if let Some(m) = found {
            return Some((m, cx.with_class(class)));
        }
        class
            .extends
            .iter()
            .find_map(|e| match self.symbols.resolve_decl(&e.path, &cx)? {
                (bloc, TypeDecl::Class(b)) => {
                    let lib = self.symbols.lib_of(&e.path, &cx);
                    self.find_member(b, &bloc, lib, seg, is_static, seen)
                }
                _ => None,
            })
    }

    fn throws(&self, p: &Path, cx: &Context<'a>, span: Span) {
        if p.is_never() {
            self.err(
                span,
                "`throws never`: `never` is only a `future`'s error".to_string(),
            );
            return;
        }
        let e = match enums::resolve(&self.symbols, p, cx) {
            Some(e) => e,
            None => {
                let what = match self.symbols.resolve(p, cx) {
                    Some(_) => format!("`{}` isn't an enum", path(p)),
                    None if self.opts.allow_unresolved => return,
                    None => format!("`{}` isn't declared", path(p)),
                };
                self.err(span, format!("`throws {}`: {what}", path(p)));
                return;
            }
        };
        let key: *const Enum = e.decl;
        let cached = self.throws_ok.borrow().get(&key).copied();
        let ok = cached.unwrap_or_else(|| {
            let ok = match enums::flatten(&self.symbols, e.clone()) {
                // The enum's own errors are reported at its declaration.
                Err(_) => true,
                Ok(f) => {
                    f.fallback().is_some() && f.arms.iter().all(|a| a.arm.payload == [Type::StrBox])
                }
            };
            self.throws_ok.borrow_mut().insert(key, ok);
            ok
        });
        if !ok {
            self.err(
                span,
                format!("`{e}` is used in `throws`, so it must end in a `@fallback` and have only `(Str)` arms"),
            );
        }
    }

    fn ty(&self, t: &'a Type, pos: Pos, cx: &Context<'a>, span: Span) {
        let p = |message: String| self.err(span, message);
        let text = || crate::text::print_type(t);
        match t {
            Type::Never if !matches!(pos, Pos::Result | Pos::FutureValue) => {
                p("`never` is only a result".into())
            }
            Type::Never => {}
            Type::Unit
            | Type::Scalar(_)
            | Type::Str
            | Type::Any
            | Type::ScalarBox(_)
            | Type::StrBox
            | Type::BigInt
            | Type::BigIntBox
            | Type::Buffer
            | Type::UnitBox => {}
            // A literal type has no value to cross (§13): it is a key, a
            // union's arm, a bound's element or a row.
            Type::Lit(_) if pos != Pos::Inner => p(lone_literal(&text(), t)),
            Type::Lit(_) => {}
            Type::Index(m, k, top) => {
                if !matches!(**m, Type::Index(..)) {
                    self.ty(m, Pos::Inner, cx, span);
                }
                // A struct's fields are no properties for a lookup to read
                // (§4): one would read as `Any`, as any that names none.
                let mut map = &**m;
                while let Type::Index(inner, ..) = map {
                    map = inner;
                }
                if self.is_struct(map, cx) {
                    p(format!(
                        "`{}`: `{}` is a struct, which is no map: an index reads a property of a class or an interface",
                        text(),
                        crate::text::print_type(map)
                    ));
                }
                self.stated(t, m, top.as_deref(), pos, cx, span);
                let key = matches!(**k, Type::Lit(_)) || crate::keyed::is_key(&self.symbols, k, cx);
                if !key {
                    p(format!(
                        "`{}`: an index is a literal type or a `keyof` parameter",
                        text()
                    ));
                } else if let Type::Lit(l) = &**k {
                    let closed = matches!(
                        crate::keyed::map(&self.symbols, m, cx),
                        Some(crate::keyed::Map::Closed(_))
                    );
                    if closed && crate::keyed::index(&self.symbols, m, l, cx).is_none() {
                        p(format!("`{}`: no such property", text()));
                    }
                }
            }
            Type::Vec(e) | Type::VecBox(e) => self.element(t, e, cx, span),
            Type::View { elem, .. } => {
                if pos != Pos::ImportParam {
                    p(format!("`{}` is only an import parameter type", text()));
                }
                self.element(t, elem, cx, span);
            }
            Type::Nullable(inner, null) => match &**inner {
                Type::Unit | Type::Never => p(format!("`{}` is invalid", text())),
                Type::Named(_)
                    if matches!(self.symbols.head(inner, cx), Type::Unit | Type::Never) =>
                {
                    p(format!("`{}` is invalid", text()))
                }
                Type::Nullable(t, _) if matches!(**t, Type::View { .. }) => {
                    p(format!("`{}`: a view takes one empty", text()))
                }
                // Each empty is written once, `?` first: a `?` over a `!`
                // would take its `null`.
                Type::Nullable(t, inner_null)
                    if !*null || *inner_null || matches!(**t, Type::Nullable(..)) =>
                {
                    p(format!(
                        "`{}`: a type's empties are `?`, `!` or `?!`",
                        text()
                    ))
                }
                Type::View { .. } => self.ty(inner, pos, cx, span),
                _ if pos == Pos::Inner => self.ty(inner, Pos::Inner, cx, span),
                _ => self.ty(inner, Pos::Value, cx, span),
            },
            Type::Array(e) | Type::ArrBox(e) if **e == Type::Unit => {
                p(format!("`{}`: an array element can't be `unit`", text()))
            }
            Type::Array(e) | Type::ArrBox(e) => self.ty(e, Pos::Value, cx, span),
            Type::Tuple(ts) | Type::TupleBox(ts) => {
                for e in ts {
                    self.ty(e, Pos::Value, cx, span);
                }
            }
            Type::Future(v, e) => {
                self.ty(v, Pos::FutureValue, cx, span);
                if !e.is_err() && !e.is_never() {
                    self.throws(e, cx, span);
                }
            }
            Type::Fn(f) => {
                for a in &f.params {
                    self.ty(a, Pos::Value, cx, span);
                }
                if f.rest && !matches!(f.params.last(), Some(Type::Array(_) | Type::ArrBox(_))) {
                    self.err(
                        span,
                        format!(
                            "`{}`: a rest parameter is an `arr<T>` or `Arr<T>`",
                            crate::text::print_type(t)
                        ),
                    );
                }
                self.ty(&f.result, Pos::Result, cx, span);
                if let Some(e) = &f.throws {
                    self.throws(e, cx, span);
                }
            }
            Type::Named(r) => {
                self.named(r, cx, span);
                // An alias of a literal type is the literal where it's used.
                let head = self.symbols.head(t, cx);
                if pos != Pos::Inner && matches!(head, Type::Lit(_)) {
                    p(lone_literal(&text(), &head));
                }
            }
            Type::Union(_) => p(format!(
                "`{}`: a union is a declared enum: declare an `enum` of its arms and name it",
                text()
            )),
        }
    }

    /// `seq`'s element `e` is a typed-array type; any other is an `arr<T>`.
    fn element(&self, seq: &Type, e: &'a Type, cx: &Context<'a>, span: Span) {
        if matches!(e, Type::Scalar(s) if is_vec_element(*s)) {
            return;
        }
        if matches!(seq, Type::View { mutable: false, .. }) && *e == Type::Buffer {
            return;
        }
        self.ty(e, Pos::Inner, cx, span);
        let e = crate::text::print_type(e);
        let arr = match seq {
            Type::VecBox(_) => format!("Arr<{e}>"),
            _ => format!("arr<{e}>"),
        };
        self.err(
            span,
            format!(
                "`{}`: the element must be a typed-array type; use `{arr}`",
                crate::text::print_type(seq)
            ),
        );
    }

    fn named(&self, r: &'a TypeRef, cx: &Context<'a>, span: Span) {
        for a in &r.args {
            if crate::union::is_buffer(a) {
                self.err(
                    span,
                    "`buffer` has no box, so it isn't a type argument".to_string(),
                );
            }
            self.ty(a, Pos::Inner, cx, span);
        }
        if let [head, _, ..] = r.path.segments.as_slice() {
            if r.path.base == Base::Lexical && is_builtin_name(head) {
                self.err(
                    span,
                    format!(
                        "`{}` starts with the built-in `{head}`, so it's written rooted or module-based (`.{}`)",
                        path(&r.path),
                        path(&r.path)
                    ),
                );
                return;
            }
        }
        let expected = match self.symbols.resolve(&r.path, cx) {
            Some(Target::TypeParam) | Some(Target::Assoc) | Some(Target::Err) => 0,
            Some(Target::Decl(_, TypeDecl::Enum(_) | TypeDecl::Struct(_))) => 0,
            Some(Target::Decl(_, TypeDecl::Class(c))) => c.tparams.len(),
            Some(Target::Decl(_, TypeDecl::Alias(a))) => {
                let least = a
                    .tparams
                    .iter()
                    .rposition(|p| p.default.is_none())
                    .map_or(0, |i| i + 1);
                if !self.in_alias.get()
                    && r.args.iter().any(|t| self.open(t, cx))
                    && self.open_back_edge(&Type::Named(r.clone()), cx, &mut Vec::new())
                {
                    self.err(
                        span,
                        format!(
                            "`{}` recurses over a type parameter, which has no layout",
                            path(&r.path)
                        ),
                    );
                }
                if r.args.len() < least || r.args.len() > a.tparams.len() {
                    self.err(
                        span,
                        format!(
                            "`{}` takes {least} to {} type arguments, not {}",
                            path(&r.path),
                            a.tparams.len(),
                            r.args.len()
                        ),
                    );
                }
                return;
            }
            None if self.opts.allow_unresolved => return,
            None => {
                self.err(span, format!("`{}` isn't declared", path(&r.path)));
                return;
            }
        };
        if r.args.len() != expected {
            self.err(
                span,
                format!(
                    "`{}` takes {expected} type arguments, not {}",
                    path(&r.path),
                    r.args.len()
                ),
            );
        }
    }

    /// Members whose keys collide in the same declaration (IR.md §7: the
    /// producer renames on conflict).
    fn keys(&self) {
        let keys = &self.keys;
        let mut seen: HashMap<(String, String), Span> = HashMap::new();
        for k in keys.members() {
            let role = match &k.role {
                Role::Import(m) => m.clone(),
                Role::Export => String::new(),
            };
            if seen
                .insert((role, k.key.clone()), k.member.meta.span)
                .is_some()
            {
                self.err(
                    k.member.meta.span,
                    format!("the key `{}` is declared twice", k.key),
                );
            }
        }
        // A derived arm variant that's also declared is the same call (§7).
        let members = keys.members();
        let imports: HashMap<(&str, &str), &Member> = members
            .iter()
            .filter_map(|k| match &k.role {
                Role::Import(m) => Some(((m.as_str(), k.key.as_str()), k.member)),
                Role::Export => None,
            })
            .collect();
        for k in &members {
            let Role::Import(module) = &k.role else {
                continue;
            };
            for (key, _) in crate::union::variants(keys, k) {
                if let Some(real) = imports.get(&(module.as_str(), key.as_str())) {
                    if !crate::union::same_call(k.member, real) {
                        self.err(
                            real.meta.span,
                            format!(
                                "`{key}` is an arm variant of `{}`, but a different JS call",
                                k.key
                            ),
                        );
                    }
                }
            }
        }
    }
}

impl<'m, 'a> Scope<'m, 'a> {
    fn new(
        member: &'a Member,
        cx: &'m Context<'a>,
        lets: &'m HashMap<&'a str, Value<'a>>,
        result: bool,
    ) -> Scope<'m, 'a> {
        Scope {
            member,
            cx,
            lets,
            result,
            uses: HashMap::new(),
        }
    }

    /// The type of the parameter `name`, read here. A path through it
    /// reads it without supplying it.
    fn read(&mut self, name: &str, supplied: bool) -> Option<&'a Type> {
        let p = self.member.params.iter().find(|p| p.name == name)?;
        *self.uses.entry(p.name.as_str()).or_default() += usize::from(supplied);
        Some(&p.ty)
    }
}

/// The context a declaration at `loc` is written in.
fn context_of<'a>(loc: &Location, ir: &'a Ir) -> Context<'a> {
    let module = loc.module.as_deref().and_then(|spec| {
        ir.items.iter().find_map(|d| match d {
            Decl::Module(m) if m.spec == spec => Some(m.spec.as_str()),
            _ => None,
        })
    });
    let mut namespace = Vec::new();
    let mut items = match module {
        Some(spec) => ir
            .items
            .iter()
            .find_map(|d| match d {
                Decl::Module(m) if m.spec == spec => Some(&m.items),
                _ => None,
            })
            .unwrap(),
        None => &ir.items,
    };
    for seg in &loc.path[..loc.path.len() - 1] {
        let ns = items.iter().find_map(|d| match d {
            Decl::Namespace(n) if &n.name == seg => Some(n),
            _ => None,
        });
        match ns {
            Some(n) => {
                namespace.push(n.name.as_str());
                items = &n.items;
            }
            None => break,
        }
    }
    Context {
        module,
        namespace,
        ..Context::default()
    }
}

/// The module (`None` for the globals) and first segment of each
/// `@js(new = ...)` value among `items`, declared in `module`.
fn new_values<'a>(
    items: &'a [Decl],
    module: Option<&'a str>,
    out: &mut Vec<(Option<&'a str>, &'a str)>,
) {
    for d in items {
        match d {
            Decl::Class(c) => {
                for p in c.members.iter().filter_map(|m| m.meta.attrs.js.new_value()) {
                    let spec = match &p.base {
                        Base::Lexical => module,
                        Base::Root | Base::Lib(_, None) => None,
                        Base::Module(s) | Base::Lib(_, Some(s)) => Some(s.as_str()),
                    };
                    out.push((spec, &p.segments[0]));
                }
            }
            Decl::Namespace(n) => new_values(&n.items, module, out),
            Decl::Module(m) => new_values(&m.items, Some(&m.spec), out),
            _ => {}
        }
    }
}

fn path(p: &Path) -> String {
    crate::text::print_path(p)
}

fn member_label(m: &Member) -> String {
    match &m.kind {
        MemberKind::Method(n) => n.clone(),
        MemberKind::Get(n) => format!("get {n}"),
        MemberKind::Set(n) => format!("set {n}"),
        MemberKind::New(None) => "new".into(),
        MemberKind::New(Some(n)) => format!("new {n}"),
        MemberKind::Const(n, _) => format!("const {n}"),
    }
}

/// The name JS has for a member: its `@js(name = ...)`, else its own.
fn js_name(m: &Member) -> Option<&str> {
    m.meta.attrs.js.rename().or(m.kind.name())
}

fn param_type<'a>(m: &'a Member, name: &str) -> Option<&'a Type> {
    m.params.iter().find(|p| p.name == name).map(|p| &p.ty)
}

/// Whether a setter of `set` writes what a getter of `get` reads (§6):
/// the one type however each is spelled, with `null` where the getter
/// reads `null`, and only where it may (a `?` reads it in the default
/// mode). An export's `?` takes what `!` does.
pub fn writes(keys: &Keys<'_>, set: &Type, get: &Type, cx: &Context<'_>) -> bool {
    let (s, su, sn) = keys.symbols.empties(set, cx);
    let (g, gu, gn) = keys.symbols.empties(get, cx);
    let null = sn || su;
    let same = s == g || (within(keys, &s, &g, cx, 0) && within(keys, &g, &s, cx, 0));
    (null || !gn) && (!null || gn || gu) && same
}

/// Whether a `v` is a `p`, each less its empties: `p` itself, the
/// copy of the typed array it is (§11), or arms of the union it is,
/// one or the union of several, a nested union's as its own.
fn within(keys: &Keys<'_>, p: &Type, v: &Type, cx: &Context<'_>, depth: usize) -> bool {
    let same = match (keys.symbols.head(p, cx), v) {
        (Type::Any | Type::Index(..), _) => true,
        // A type parameter, or a name a fragment leaves opaque.
        (Type::Named(r), _)
            if !matches!(
                keys.symbols.resolve(&r.path, cx),
                Some(Target::Decl(..) | Target::Err)
            ) =>
        {
            true
        }
        (Type::Str | Type::StrBox, Type::Lit(Literal::Str(_))) => true,
        (Type::Scalar(s) | Type::ScalarBox(s), Type::Lit(Literal::Bool(_))) => s == Scalar::Bool,
        (Type::Scalar(s) | Type::ScalarBox(s), Type::Lit(Literal::Int(_))) => s != Scalar::Bool,
        (Type::Scalar(s) | Type::ScalarBox(s), Type::Lit(Literal::Float(_))) => {
            matches!(s, Scalar::F32 | Scalar::F64)
        }
        (Type::Named(r), Type::Vec(e)) if r.args.is_empty() => {
            let class = r.path.segments.last().map(String::as_str);
            matches!(**e, Type::Scalar(s) if s.typed_array() == class)
        }
        // A list of a number type is a list of numbers, as a typed
        // array or an `Array` of them.
        (Type::Array(of), Type::Array(elem) | Type::Vec(elem))
            if matches!(**elem, Type::Scalar(_)) =>
        {
            match (&*of, &**elem) {
                (Type::BigInt, Type::Scalar(Scalar::I64 | Scalar::U64)) => true,
                (Type::Scalar(Scalar::F64), Type::Scalar(s)) => {
                    !matches!(s, Scalar::Bool | Scalar::I64 | Scalar::U64)
                }
                (of, elem) => of == elem,
            }
        }
        // As written: a recursive alias spells its own back edge.
        _ => keys.ty(p, cx) == keys.ty(v, cx),
    };
    // A recursive union reaches itself.
    if same || depth > 8 {
        return same;
    }
    // The arms of the enum `t` names, or of the one its union reads as.
    let arms = |t: &Type| {
        let arms = crate::union::with_flat(&keys.symbols, t, cx, |f| {
            let carrier = match f.shape {
                Shape::Carrier(s) => Some(Type::Scalar(s)),
                _ => None,
            };
            let unit = |a: &enums::FlatArm<'_>| a.arm.meta.attrs.js.literal().cloned();
            let units = f.arms.iter().filter_map(unit).map(Type::Lit);
            let payloads = crate::union::payloads(&keys.symbols, f);
            let arms = payloads.into_iter().chain(units).chain(carrier);
            arms.collect::<Vec<Type>>()
        });
        arms.flatten().unwrap_or_default()
    };
    let vs = arms(v);
    arms(p).iter().any(|a| within(keys, a, v, cx, depth + 1))
        || !vs.is_empty() && vs.iter().all(|v| within(keys, p, v, cx, depth + 1))
}
