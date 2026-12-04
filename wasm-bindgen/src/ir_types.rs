//! IR members in the generator's signature model.
//!
//! The Rust signature pipeline renders [`ts_gen::ir`] types. A callable read
//! from the IR keeps its IR overloads, already expanded by the producer,
//! and states each type in that model. A type the model reads differently
//! from the IR (a synthesized enum the parse never saw, a name that resolves
//! elsewhere from the parse scope) has no statement, and the callable stays
//! on the parse.

use std::collections::{HashMap, HashSet};

use ts_gen_abi::ir as abi;
use ts_gen_abi::resolve::{Context, Location, Symbols, Target, TypeDecl};

use ts_gen::context::{GlobalContext, TypeId, DECLARED};
use ts_gen::ir::{AbiScalar, FunctionSig, Param, Throws, TypeKind, TypeRef};
use ts_gen::parse::scope::ScopeId;

/// One IR overload, stated in the signature model.
pub struct Overload {
    pub params: Vec<Param>,
    /// The JS arguments it passes, in order.
    pub args: Vec<Arg>,
    /// Its own type parameters.
    pub tparams: Vec<String>,
    /// Each of [`Self::tparams`]' default.
    pub defaults: Vec<Option<TypeRef>>,
    pub return_type: TypeRef,
    pub throws: Throws,
    pub doc: Option<String>,
    /// Each parameter's enum arms, where it takes an enum: the types an
    /// overload per arm takes for it.
    pub members: Vec<Option<Vec<TypeRef>>>,
    /// Whether Rust takes each parameter's enum whole: one of only
    /// literals, or a payload enum the IR doesn't expand (`union`).
    /// Otherwise it expands an overload per arm.
    pub whole: Vec<bool>,
    /// Whether each parameter's enum is a payload enum, whose
    /// [`Self::whole`] is the IR's to say, whatever the parse wrote.
    pub flagged: Vec<bool>,
    /// The literals the call fills dictionary parameters with:
    /// `(parameter, field, literal)`.
    pub fills: Vec<(usize, String, String)>,
    /// The parameters standing for a dictionary the bridge makes and fills
    /// with constants alone, which a binding's wrapper makes.
    pub made: Vec<usize>,
    /// What the IR names the overload beyond its JS name (`Byob` of
    /// `getReaderByob`), where dropping such a parameter made it collide.
    pub made_suffix: String,
}

impl Overload {
    /// The literals filling parameter `j`, joined as a cohort arm names
    /// them.
    pub fn fill_tag(&self, j: usize) -> Option<String> {
        let mut lits: Vec<&str> = self
            .fills
            .iter()
            .filter(|f| f.0 == j)
            .map(|f| f.2.as_str())
            .collect();
        lits.dedup();
        (!lits.is_empty()).then(|| lits.join("_"))
    }
}

/// What a callable's types resolve against.
pub struct Cx<'a> {
    pub gctx: &'a GlobalContext,
    pub symbols: &'a Symbols<'a>,
    pub ids: &'a HashMap<Location, TypeId>,
    pub locations: &'a HashMap<TypeId, Location>,
    /// See [`synthesised_names`].
    pub names: &'a HashMap<Location, String>,
    /// The container the members are declared in.
    pub module: Option<&'a str>,
    pub namespace: Vec<&'a str>,
    /// The type parameters in scope: the class's, then the member's.
    pub tparams: Vec<&'a str>,
    /// The class's associated types.
    pub assoc: Vec<&'a abi::Assoc>,
    /// Whether an associated type reads as its parameter's (mono), rather
    /// than its first row (erased).
    pub mono: bool,
    /// The parse scope the callable's types resolve in.
    pub scope: ScopeId,
    /// Type parameters of a parent the child doesn't pass its own to,
    /// which read as the parent's default instantiation does: `Any`.
    pub erased: Vec<&'a str>,
    /// The member's own type parameters, which its own overload binds
    /// when another overload's scope doesn't.
    pub own: Vec<&'a str>,
    /// The scopes of the callable's other parse overloads, whose type
    /// parameters the IR's may name (a generic constructor's, which the
    /// IR states as the class's).
    pub bound: &'a [ScopeId],
}

impl Cx<'_> {
    fn context(&self) -> Context<'_> {
        Context {
            module: self.module,
            namespace: self.namespace.clone(),
            tparams: self.tparams.clone(),
            assoc: self.assoc.clone(),
            ..Context::default()
        }
    }
}

/// One JS argument of a call.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    /// The parameter at this index, spread when it's variadic.
    Param(usize),
    Str(String),
    Null,
}

/// Whether `m` is the member JS names `js_name`: `[Symbol.iterator]` for a
/// `@js(symbol = iterator)` one.
pub fn is_named(m: &abi::Member, js_name: &str) -> bool {
    match js_name
        .strip_prefix("[Symbol.")
        .and_then(|s| s.strip_suffix(']'))
    {
        Some(symbol) => m
            .meta
            .attrs
            .js
            .iter()
            .any(|e| matches!(e, abi::JsEntry::Symbol(s) if s == symbol)),
        None => self::js_name(m) == Some(js_name),
    }
}

/// The JS name a member binds.
pub fn js_name(m: &abi::Member) -> Option<&str> {
    m.meta
        .attrs
        .js
        .iter()
        .find_map(|e| match e {
            abi::JsEntry::Name(n) => Some(n.as_str()),
            _ => None,
        })
        .or_else(|| m.kind.name())
}

/// `m` as a plain call: no `@js` facts beyond a rename, no type parameters.
fn plain(m: &abi::Member) -> bool {
    m.tparams.is_empty()
        && m.meta
            .attrs
            .js
            .iter()
            .all(|e| matches!(e, abi::JsEntry::Name(_)))
        && !m.meta.attrs.once
}

/// A method or function overload, or `None` when the model can't state it.
pub fn overload(cx: &Cx<'_>, m: &abi::Member) -> Option<Overload> {
    let mut template = None;
    for e in &m.meta.attrs.js {
        match e {
            // The value a constructor `new`s is the binding's `js_class`.
            abi::JsEntry::Name(_) | abi::JsEntry::Symbol(_) | abi::JsEntry::New(_) => {}
            // wasm-bindgen: a binding can't cancel its call, so reads it
            // without the `AbortSignal` it would pass.
            abi::JsEntry::Let(..) | abi::JsEntry::Cancel(_) => {}
            abi::JsEntry::Args(t) => template = Some(t),
            _ => return None,
        }
    }
    if m.meta.attrs.once {
        return None;
    }
    let mut cx = Cx {
        tparams: cx.tparams.clone(),
        namespace: cx.namespace.clone(),
        assoc: cx.assoc.clone(),
        erased: cx.erased.clone(),
        own: m.tparams.iter().map(|p| p.name.as_str()).collect(),
        ..*cx
    };
    cx.tparams.extend(m.tparams.iter().map(|p| p.name.as_str()));
    let cx = &cx;
    // A dictionary the bridge makes for the call and fills with string
    // constants alone: its `let` and the class it's made of.
    let made: Vec<(&str, TypeRef)> = template.map_or(Vec::new(), |t| {
        t.iter()
            .filter_map(|e| {
                let abi::Telem::Fill { param, fields } = e else {
                    return None;
                };
                if !fields
                    .iter()
                    .all(|(_, x)| matches!(x, abi::Expr::Lit(abi::Literal::Str(_))))
                {
                    return None;
                }
                let class = m.meta.attrs.js.iter().find_map(|e| match e {
                    abi::JsEntry::Let(
                        n,
                        abi::Expr::Ref {
                            path,
                            call: Some(args),
                        },
                    ) if n == param && args.is_empty() => match path.split_last() {
                        Some((new, class)) if new == "new" && !class.is_empty() => {
                            Some(abi::Path::new(class.iter().map(String::as_str)))
                        }
                        _ => None,
                    },
                    _ => None,
                })?;
                Some((param.as_str(), named(cx, &class)?))
            })
            .collect()
    });
    let index = |n: &str| {
        m.params.iter().position(|p| p.name == n).or_else(|| {
            let at = made.iter().position(|(name, _)| *name == n)?;
            Some(m.params.len() + at)
        })
    };
    let args = match template {
        None => (0..m.params.len()).map(Arg::Param).collect(),
        // A fill of a `let` is an object the bridge makes, which a
        // wasm-bindgen binding doesn't pass.
        Some(t) => t
            .iter()
            .filter(|e| !matches!(e, abi::Telem::Fill { param, .. } if index(param).is_none()))
            .map(|e| match e {
                abi::Telem::Param(n)
                | abi::Telem::Spread(n)
                | abi::Telem::Fill { param: n, .. } => index(n).map(Arg::Param),
                abi::Telem::Lit(abi::Literal::Str(v)) => Some(Arg::Str(v.clone())),
                abi::Telem::Lit(abi::Literal::Null) => Some(Arg::Null),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?,
    };
    let fills = template.map_or(Vec::new(), |t| {
        t.iter()
            .filter_map(|e| match e {
                abi::Telem::Fill { param, fields } => Some((index(param)?, fields)),
                _ => None,
            })
            .flat_map(|(j, fields)| {
                fields.iter().filter_map(move |(f, x)| match x {
                    abi::Expr::Lit(abi::Literal::Str(v)) => Some((j, f.clone(), v.clone())),
                    _ => None,
                })
            })
            .collect()
    });
    let spread = |n: &str| {
        template.is_some_and(|t| {
            t.iter()
                .any(|e| matches!(e, abi::Telem::Spread(s) if s == n))
        })
    };
    // wasm-bindgen: a filled argument is absent only to be filled, with
    // the `AbortSignal` a binding doesn't pass or the literals its wrapper
    // sets on the caller's, so takes its type alone.
    let filled = |n: &str| {
        template.is_some_and(|t| {
            t.iter()
                .any(|e| matches!(e, abi::Telem::Fill { param, .. } if param == n))
        })
    };
    let params = m
        .params
        .iter()
        .map(|p| {
            if p.once {
                return None;
            }
            let t = ty(cx, &p.ty)?;
            // A view of the module's memory, shared unless the callee
            // rejects it.
            let view = match p.ty {
                abi::Type::View { mutable, .. } => Some(mutable),
                _ => None,
            };
            let t = match t {
                TypeRef::TypedSlice(e, _) if view.is_some() => TypeRef::TypedSlice(
                    e,
                    match p.unshared {
                        true => ts_gen::ir::SharedMemory::Rejected,
                        false => ts_gen::ir::SharedMemory::Accepted,
                    },
                ),
                t => t,
            };
            Some(Param {
                name: ts_gen::util::naming::to_snake_case(&p.name),
                js_name: None,
                type_ref: match filled(&p.name) {
                    true => t.without_undefined(),
                    false => t,
                },
                optional: false,
                variadic: spread(&p.name),
                slice_mode: view.map(|mutable| ts_gen::ir::SliceModeHint::View { mutable }),
            })
        })
        .chain(made.iter().map(|(name, t)| {
            Some(Param {
                name: ts_gen::util::naming::to_snake_case(name),
                js_name: None,
                type_ref: t.clone(),
                optional: false,
                variadic: false,
                slice_mode: None,
            })
        }))
        .collect::<Option<Vec<_>>>()?;
    let return_type = ty(cx, &m.result)?;
    // A named throws enum is typed, by the classes it declares; `err` is
    // untyped.
    let failure = |p: &abi::Path| match p {
        p if p.is_err() => Some(Throws::None),
        p if throws_enum(cx, p) => Some(throws_classes(cx, p).map_or(Throws::None, Throws::Type)),
        _ => None,
    };
    // A future rejects with its own error, unless it never rejects.
    let (rejects, settles) = match &m.result {
        abi::Type::Future(_, p) if p.is_never() => (None, true),
        abi::Type::Future(_, p) => (Some(p), false),
        _ => (None, false),
    };
    let throws = match (m.throws.as_ref(), rejects) {
        // Rust has one error for what the call throws and what its future
        // rejects with: both enums' classes.
        (Some(t), Some(r)) => match (failure(t)?, failure(r)?) {
            (Throws::Type(a), Throws::Type(b)) => Throws::Type(TypeRef::union([a, b])),
            _ => Throws::None,
        },
        (Some(p), None) | (None, Some(p)) => failure(p)?,
        (None, None) if !settles && return_type.as_promise_inner().is_some() => Throws::None,
        (None, None) => Throws::Never,
    };
    let flagged: Vec<bool> = m
        .params
        .iter()
        .map(|p| payload_enum(cx, &p.ty))
        .chain(made.iter().map(|_| false))
        .collect();
    Some(Overload {
        params,
        args,
        fills,
        tparams: m.tparams.iter().map(|p| p.name.clone()).collect(),
        defaults: m
            .tparams
            .iter()
            .map(|p| {
                let default = p.default.as_ref().and_then(|d| ty(cx, d));
                default.or_else(|| bound(cx, p, &m.tparams))
            })
            .collect(),
        return_type,
        throws,
        doc: m.meta.doc.clone(),
        members: m
            .params
            .iter()
            .map(|p| members(cx, &p.ty))
            .chain(made.iter().map(|_| None))
            .collect(),
        whole: m
            .params
            .iter()
            .zip(&flagged)
            .map(|(p, flagged)| match flagged {
                true => !p.union,
                false => whole(cx, &p.ty),
            })
            .chain(made.iter().map(|_| false))
            .collect(),
        flagged,
        made: (0..made.len()).map(|at| m.params.len() + at).collect(),
        made_suffix: match (made.is_empty(), m.kind.name(), js_name(m)) {
            (false, Some(ours), Some(js)) => ours.strip_prefix(js).unwrap_or_default().to_string(),
            _ => String::new(),
        },
    })
}

/// The class or interface bounding `p`, unless it names the callable's
/// `own` parameters.
fn bound(cx: &Cx<'_>, p: &abi::TypeParam, own: &[abi::TypeParam]) -> Option<TypeRef> {
    let Some(abi::Bound::Subtype(t)) = &p.bound else {
        return None;
    };
    let mut names_own = false;
    t.walk(&mut |t| {
        if let abi::Type::Named(r) = t {
            names_own |=
                matches!(r.path.segments.as_slice(), [n] if own.iter().any(|o| o.name == *n));
        }
    });
    if names_own {
        return None;
    }
    ty(cx, t)
}

/// The arms of the enum at `path`, its bases' first.
fn enum_arms<'a>(cx: &Cx<'a>, path: &abi::Path) -> Option<Vec<&'a abi::Arm>> {
    let (loc, TypeDecl::Enum(decl)) = cx.symbols.resolve_decl(path, &cx.context())? else {
        return None;
    };
    let this = ts_gen_abi::enums::EnumRef {
        loc: Some(loc),
        lib: cx.symbols.lib_of(path, &cx.context()),
        decl,
    };
    let flat = ts_gen_abi::enums::flatten(cx.symbols, this).ok()?;
    Some(flat.arms.iter().map(|a| a.arm).collect())
}

/// Whether `t` names, through its `?`s, an enum with a payload arm other
/// than a fallback, which the IR expands or not by its `union` flag. An
/// open set of literals isn't one.
fn payload_enum(cx: &Cx<'_>, t: &abi::Type) -> bool {
    let payload = |a: &&abi::Arm| !a.payload.is_empty() && !a.meta.attrs.fallback;
    ts_gen_abi::union::enum_path(t)
        .and_then(|path| enum_arms(cx, path))
        .is_some_and(|arms| arms.iter().any(payload))
}

/// Whether `t` is a `buffer`, or an enum of only literals.
fn whole(cx: &Cx<'_>, t: &abi::Type) -> bool {
    let t = match t {
        abi::Type::Nullable(t, _) => t,
        t => t,
    };
    match t {
        abi::Type::Buffer => true,
        abi::Type::Named(r) => {
            enum_arms(cx, &r.path).is_some_and(|arms| arms.iter().all(|a| a.payload.is_empty()))
        }
        _ => false,
    }
}

/// The arms of the enum `t` names, as the type each stands for: its
/// literal, or its one payload's type.
fn members(cx: &Cx<'_>, t: &abi::Type) -> Option<Vec<TypeRef>> {
    // An optional enum's arms, each as itself or omitted.
    if let abi::Type::Nullable(t, _) = t {
        let arms = members(cx, t)?;
        let omitted = arms
            .iter()
            .map(|a| TypeRef::union([a.clone(), TypeRef::Undefined]));
        return Some(arms.iter().cloned().chain(omitted).collect());
    }
    // Per-monomorphization takes a `buffer` whole.
    if *t == abi::Type::Buffer {
        return (!cx.mono).then(|| buffer_arms(cx)).flatten();
    }
    let abi::Type::Named(r) = t else {
        return None;
    };
    let (loc, TypeDecl::Enum(decl)) = cx.symbols.resolve_decl(&r.path, &cx.context())? else {
        return None;
    };
    let flat = ts_gen_abi::enums::flatten(
        cx.symbols,
        ts_gen_abi::enums::EnumRef {
            loc: Some(loc.clone()),
            lib: cx.symbols.lib_of(&r.path, &cx.context()),
            decl,
        },
    )
    .ok()?;
    let arms = flat
        .arms
        .iter()
        .map(|a| match &a.arm.payload[..] {
            [] => Some(vec![a.arm.meta.attrs.js.iter().find_map(|e| match e {
                abi::JsEntry::Literal(s) => Some(TypeRef::StringLiteral(s.clone())),
                _ => None,
            })?]),
            [abi::Type::Buffer] if !cx.mono => buffer_arms(cx),
            [p] => Some(vec![ty(cx, p)?]),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(arms.into_iter().flatten().collect())
}

/// Whether `t` is the two classes of a `buffer`, in either order.
pub fn buffer_pair(t: &TypeRef) -> bool {
    let is = |m: &TypeRef, name: &str| match m {
        TypeRef::ArrayBufferView => name == "ArrayBufferView",
        TypeRef::Reference {
            segments,
            generic_args,
        } => generic_args.is_empty() && segments.len() == 1 && segments[0] == name,
        _ => false,
    };
    let TypeRef::Union(u) = t else {
        return false;
    };
    matches!(u.members(), [a, b]
        if is(a, "ArrayBuffer") && is(b, "ArrayBufferView")
            || is(a, "ArrayBufferView") && is(b, "ArrayBuffer"))
}

/// The two classes a `buffer` is one of, which Rust takes each as itself.
fn buffer_handles(cx: &Cx<'_>) -> Option<Vec<TypeRef>> {
    ts_gen_abi::union::BUFFER_HANDLES
        .iter()
        .map(|n| named(cx, &abi::Path::new([*n])))
        .collect()
}

/// What a `buffer` argument takes without per-monomorphization: either
/// class, or its bytes as a copy.
fn buffer_arms(cx: &Cx<'_>) -> Option<Vec<TypeRef>> {
    let mut arms = buffer_handles(cx)?;
    arms.push(TypeRef::TypedSlice(
        ts_gen::ir::TypedArrayElement::U8,
        ts_gen::ir::SharedMemory::Accepted,
    ));
    Some(arms)
}

/// Whether `p` is a throws enum (IR.md §15): one extending `err`, or one
/// with its own `@fallback` (`@throws {TypeError | RangeError}`).
fn throws_enum(cx: &Cx<'_>, p: &abi::Path) -> bool {
    matches!(
        cx.symbols.resolve_decl(p, &cx.context()),
        Some((_, TypeDecl::Enum(e))) if e.extends.iter().any(abi::Path::is_err)
            || e.arms.last().is_some_and(|a| a.meta.attrs.fallback)
                && e.arms.iter().all(|a| a.payload == [abi::Type::StrBox])
    )
}

/// What the getter `m` throws: a named throws enum's classes, else nothing,
/// as a getter catches only a typed `@throws`.
pub fn getter_throws(cx: &Cx<'_>, m: &abi::Member) -> Throws {
    match &m.throws {
        Some(p) if !p.is_err() && throws_enum(cx, p) => {
            throws_classes(cx, p).map_or(Throws::None, Throws::Type)
        }
        _ => Throws::None,
    }
}

/// The classes the throws enum `p` declares arms for, as the parse names
/// them, beside `err`'s or its own fallback.
fn throws_classes(cx: &Cx<'_>, p: &abi::Path) -> Option<TypeRef> {
    let Some((_, TypeDecl::Enum(e))) = cx.symbols.resolve_decl(p, &cx.context()) else {
        return None;
    };
    let classes: Vec<TypeRef> = e
        .arms
        .iter()
        .filter(|a| !a.meta.attrs.fallback)
        .filter_map(|a| {
            a.meta.attrs.js.iter().find_map(|j| match j {
                abi::JsEntry::Class(preds) => preds.first(),
                _ => None,
            })
        })
        .map(|pred| {
            named(cx, &pred.class)
                .filter(|t| declared(t).is_none())
                .unwrap_or_else(|| {
                    TypeRef::ident(pred.class.segments.last().cloned().unwrap_or_default())
                })
        })
        .collect();
    match classes.len() {
        0 => None,
        1 => classes.into_iter().next(),
        _ => Some(TypeRef::union(classes)),
    }
}

/// What a getter reads or a setter writes, unless it stands for one arm of
/// a property. What it throws is the parse's.
pub fn accessor(cx: &Cx<'_>, m: &abi::Member) -> Option<TypeRef> {
    let throws = |p: &abi::Path| p.is_err() || throws_enum(cx, p);
    if let Some(t) = constant_write(m) {
        return Some(t);
    }
    if !plain(m) || m.throws.as_ref().is_some_and(|p| !throws(p)) {
        return None;
    }
    match (&m.kind, &m.params[..]) {
        (abi::MemberKind::Get(_), []) => ty(cx, &m.result),
        (abi::MemberKind::Set(_), [p]) if !p.once => ty(cx, &p.ty),
        _ => None,
    }
}

/// The literal a setter of a constant arm writes, `@js(name = "kind",
/// args = ("text")) set kindText()`, as the parse's literal type.
fn constant_write(m: &abi::Member) -> Option<TypeRef> {
    if !matches!(m.kind, abi::MemberKind::Set(_)) || !m.params.is_empty() || m.throws.is_some() {
        return None;
    }
    let mut lit = None;
    for e in &m.meta.attrs.js {
        match e {
            abi::JsEntry::Name(_) => {}
            abi::JsEntry::Args(args) => match &args[..] {
                [abi::Telem::Lit(l)] => lit = Some(l),
                _ => return None,
            },
            _ => return None,
        }
    }
    Some(match lit? {
        abi::Literal::Str(s) => TypeRef::StringLiteral(s.clone()),
        abi::Literal::Int(n) => TypeRef::NumberLiteral(*n as f64),
        abi::Literal::Bool(b) => TypeRef::BooleanLiteral(*b),
        abi::Literal::Null => TypeRef::Null,
    })
}

/// `t` in the signature model. `T!` reads as `T | null` and `T?` as
/// `T | undefined`.
fn ty(cx: &Cx<'_>, t: &abi::Type) -> Option<TypeRef> {
    use abi::Type as T;
    Some(match t {
        T::Unit => TypeRef::Void,
        T::Never => TypeRef::Never,
        T::Str => TypeRef::String,
        T::Any => TypeRef::Any,
        T::Scalar(s) => scalar(*s)?,
        T::Buffer => TypeRef::union(buffer_handles(cx)?),
        T::View { elem, .. } if **elem == T::Buffer => TypeRef::TypedSlice(
            ts_gen::ir::TypedArrayElement::U8,
            ts_gen::ir::SharedMemory::Accepted,
        ),
        // `any` already holds `null` and `undefined`.
        T::Nullable(inner, _) if **inner == T::Any => TypeRef::Any,
        // A three-state read, `x?: T | null`.
        T::Nullable(inner, _) if matches!(**inner, T::Nullable(..)) => {
            let T::Nullable(t, _) = &**inner else {
                unreachable!()
            };
            TypeRef::union([ty(cx, t)?, TypeRef::Null, TypeRef::Undefined])
        }
        T::Nullable(inner, js_null) => {
            let absent = if *js_null {
                TypeRef::Null
            } else {
                TypeRef::Undefined
            };
            TypeRef::union([ty(cx, inner)?, absent])
        }
        // The classes a throws enum adds to `err` are the parse's `@throws`.
        T::Future(inner, err) if err.is_err() || err.is_never() || throws_enum(cx, err) => {
            TypeRef::Reference {
                segments: vec!["Promise".into()],
                generic_args: vec![ty(cx, inner)?],
            }
        }
        // Boxes are how a generic argument holds a value type.
        T::StrBox => TypeRef::String,
        T::BigInt | T::BigIntBox => TypeRef::BigInt,
        T::ScalarBox(s) => scalar(*s)?,
        T::Vec(e) | T::View { elem: e, .. } => match **e {
            T::Scalar(s) => {
                use ts_gen::ir::TypedArrayElement as E;
                let element = match s {
                    abi::Scalar::I8 => E::I8,
                    abi::Scalar::U8 => E::U8,
                    abi::Scalar::I16 => E::I16,
                    abi::Scalar::U16 => E::U16,
                    abi::Scalar::I32 => E::I32,
                    abi::Scalar::U32 => E::U32,
                    abi::Scalar::F32 => E::F32,
                    abi::Scalar::F64 => E::F64,
                    abi::Scalar::I64 => E::I64,
                    abi::Scalar::U64 => E::U64,
                    _ => return None,
                };
                TypeRef::TypedSlice(element, ts_gen::ir::SharedMemory::Accepted)
            }
            _ => return None,
        },
        T::Array(e) | T::ArrBox(e) => TypeRef::Array(Box::new(ty(cx, e)?)),
        T::Tuple(ts) | T::TupleBox(ts) => {
            TypeRef::Tuple(ts.iter().map(|t| ty(cx, t)).collect::<Option<_>>()?)
        }
        T::Fn(f) if f.throws.is_none() => TypeRef::Function(FunctionSig {
            params: f
                .params
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    Some(Param {
                        name: format!("arg{i}"),
                        js_name: None,
                        type_ref: ty(cx, t)?,
                        optional: false,
                        variadic: f.rest && i + 1 == f.params.len(),
                        slice_mode: None,
                    })
                })
                .collect::<Option<_>>()?,
            return_type: Box::new(ty(cx, &f.result)?),
        }),
        T::Named(r) if r.args.is_empty() && r.path.segments == [ts_gen_abi::layout::SYMBOL] => {
            TypeRef::Symbol
        }
        T::Named(r) if index_only(cx, r).is_some() => index_only(cx, r)?,
        T::Named(r) => {
            let named = named(cx, &r.path)?;
            let segments = match named {
                TypeRef::Reference { segments, .. } if segments[0] != SYNTHESISED => segments,
                named => return Some(named),
            };
            // Under mono, an enum argument the producer synthesised keeps
            // its literals, for the use site to declare it by.
            let generic_args = r
                .args
                .iter()
                .map(|t| match ty(cx, t)? {
                    // A `unit` argument is TypeScript's `undefined`.
                    TypeRef::Void => Some(TypeRef::Undefined),
                    a if cx.mono && synthesised(&a).is_some_and(|(_, l)| l.is_empty()) => {
                        literals(cx, t).or(Some(a))
                    }
                    a => Some(a),
                })
                .collect::<Option<Vec<_>>>()?;
            TypeRef::Reference {
                segments,
                generic_args,
            }
        }
        _ => return None,
    })
}

/// An interface of index access alone (a `Record`, an index signature)
/// the parse doesn't declare, as the `Record<K, V>` the model reads as
/// `Object<V>`.
fn index_only(cx: &Cx<'_>, r: &abi::TypeRef) -> Option<TypeRef> {
    let Some((loc, TypeDecl::Class(c))) = cx.symbols.resolve_decl(&r.path, &cx.context()) else {
        return None;
    };
    // One the parse declares too reads by its name.
    if cx.ids.contains_key(&loc) {
        return None;
    }
    let index = |m: &abi::Member| m.meta.attrs.js.contains(&abi::JsEntry::Index);
    if c.members.is_empty() || !c.members.iter().all(index) {
        return None;
    }
    let at = c
        .members
        .iter()
        .find(|m| matches!(&m.kind, abi::MemberKind::Method(n) if n == "at"))?;
    let [key] = &at.params[..] else {
        return None;
    };
    let key = match key.ty {
        abi::Type::Str => TypeRef::String,
        abi::Type::Scalar(_) => TypeRef::Number,
        _ => return None,
    };
    let value = match &at.result {
        abi::Type::Nullable(v, _) => &**v,
        v => v,
    };
    // The class's own type parameters stand for its arguments.
    let value = match value {
        abi::Type::Named(v) if v.args.is_empty() && v.path.segments.len() == 1 => c
            .tparams
            .iter()
            .position(|p| p.name == v.path.segments[0])
            .map_or(Some(value), |i| r.args.get(i))?,
        v => v,
    };
    Some(TypeRef::Reference {
        segments: vec!["Record".into()],
        generic_args: vec![key, ty(cx, value)?],
    })
}

fn scalar(s: abi::Scalar) -> Option<TypeRef> {
    use abi::Scalar as S;
    Some(match s {
        S::Bool => TypeRef::Boolean,
        S::F64 => TypeRef::Number,
        S::I8 => TypeRef::AbiScalar(AbiScalar::I8),
        S::U8 => TypeRef::AbiScalar(AbiScalar::U8),
        S::I16 => TypeRef::AbiScalar(AbiScalar::I16),
        S::U16 => TypeRef::AbiScalar(AbiScalar::U16),
        S::I32 => TypeRef::AbiScalar(AbiScalar::I32),
        S::U32 => TypeRef::AbiScalar(AbiScalar::U32),
        S::F32 => TypeRef::AbiScalar(AbiScalar::F32),
        S::I53 => TypeRef::AbiScalar(AbiScalar::I53),
        S::U53 => TypeRef::AbiScalar(AbiScalar::U53),
        S::F16 => TypeRef::AbiScalar(AbiScalar::F16),
        // `bigint` and `@tw-abi i64` both lower to `i64`, which the parse
        // tells apart.
        S::I64 => TypeRef::BigInt,
        S::U64 => TypeRef::AbiScalar(AbiScalar::U64),
    })
}

/// An enum of string literals alone, as the parse's union of them, which
/// takes the enum's name (see [`synthesised`]).
fn literals(cx: &Cx<'_>, t: &abi::Type) -> Option<TypeRef> {
    let abi::Type::Named(r) = t else {
        return None;
    };
    let (loc, TypeDecl::Enum(decl)) = cx.symbols.resolve_decl(&r.path, &cx.context())? else {
        return None;
    };
    let flat = ts_gen_abi::enums::flatten(
        cx.symbols,
        ts_gen_abi::enums::EnumRef {
            loc: Some(loc.clone()),
            lib: cx.symbols.lib_of(&r.path, &cx.context()),
            decl,
        },
    )
    .ok()?;
    if flat.shape != ts_gen_abi::enums::Shape::Unit {
        return None;
    }
    let members = flat
        .arms
        .iter()
        .map(|a| {
            a.arm.meta.attrs.js.iter().find_map(|e| match e {
                abi::JsEntry::Literal(s) => Some(TypeRef::StringLiteral(s.clone())),
                _ => None,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(TypeRef::Reference {
        segments: vec![SYNTHESISED.into(), synthesised_name(cx, &loc)?],
        generic_args: members,
    })
}

/// The first segment of the path [`ty`] reads an enum the producer
/// synthesised as, which no TS name can be: the parse reads its union.
pub const SYNTHESISED: &str = "#enum";

fn declared_ref(id: ts_gen::context::TypeId) -> TypeRef {
    TypeRef::Reference {
        segments: vec![DECLARED.into(), id.index().to_string()],
        generic_args: Vec::new(),
    }
}

/// The id of the declaration `t` names by its id.
pub fn declared(t: &TypeRef) -> Option<&str> {
    match t {
        TypeRef::Reference { segments, .. } if segments[0] == DECLARED => Some(&segments[1]),
        _ => None,
    }
}

/// The name of the enum the producer synthesised for `t`, if it is one,
/// and the literals it stands for, when the parse's own reading isn't.
pub fn synthesised(t: &TypeRef) -> Option<(&str, &[TypeRef])> {
    match t {
        TypeRef::Reference {
            segments,
            generic_args,
        } if segments[0] == SYNTHESISED => Some((&segments[1], generic_args)),
        _ => None,
    }
}

/// A path's TS names, where the producer escaped a built-in IR name
/// (`Unit_`).
pub(crate) fn ts_segments(path: &abi::Path) -> Vec<String> {
    path.segments
        .iter()
        .map(|s| match s.strip_suffix('_') {
            Some(js) if abi::is_builtin_name(js) => js.to_string(),
            _ => s.clone(),
        })
        .collect()
}

/// The name the model gives an enum the parse doesn't declare. One of a
/// lib is named as the lib names it.
fn synthesised_name(cx: &Cx<'_>, loc: &Location) -> Option<String> {
    cx.names.get(loc).or(loc.path.last()).cloned()
}

/// The steps of [`synthesised_names`]: each enum's own name where it is
/// free, then a spelling for the rest.
#[derive(Clone, Copy)]
enum Pass {
    Own,
    Spell,
}

/// The model's name for each enum of `ir` that the parse doesn't declare.
/// The IR names an enum per place (the producer makes one where a union
/// is read, `Exclude<...>` in a namespace and at the root), where the
/// model has one set of names, `taken` saying which its declarations
/// have. So a name has one owner, the root's enum of it, else the first
/// in the IR, which keeps it where it is free. Another enum of that name
/// has the owner's name where the two are the same enum, and otherwise
/// its path. One the producer numbered at the top of a module or the root
/// (`numbered`) is first the enum it is the same as that had its name
/// before the number and kept it, the root's union read in a module with
/// one of its own. One whose path is taken has the name of an enum it is the
/// same as, if the two were named alike before the producer numbered
/// either in its place (`numbered`), and failing that a number after the
/// name it had before the producer's. An alias's enum (`aliases`) is the
/// alias in the model, and shares no name.
pub fn synthesised_names(
    ir: &abi::Ir,
    libs: &[&abi::Ir],
    ids: &HashMap<Location, TypeId>,
    aliases: &HashSet<Location>,
    numbered: &HashMap<Location, String>,
    taken: &dyn Fn(&str) -> bool,
) -> HashMap<Location, String> {
    fn collect<'a>(
        module: Option<&str>,
        ns: &mut Vec<String>,
        items: &'a [abi::Decl],
        ids: &HashMap<Location, TypeId>,
        enums: &mut Vec<(Location, &'a abi::Enum)>,
    ) {
        for d in items {
            match d {
                abi::Decl::Namespace(n) => {
                    ns.push(n.name.clone());
                    collect(module, ns, &n.items, ids, enums);
                    ns.pop();
                }
                abi::Decl::Module(m) => {
                    collect(Some(&m.spec), &mut Vec::new(), &m.items, ids, enums);
                }
                abi::Decl::Enum(e) => {
                    let mut path = ns.clone();
                    path.push(e.name.clone());
                    let loc = Location {
                        module: module.map(Into::into),
                        path,
                    };
                    if !ids.contains_key(&loc) && enums.iter().all(|(l, _)| *l != loc) {
                        enums.push((loc, e));
                    }
                }
                _ => {}
            }
        }
    }
    let symbols = Symbols::with_libs(ir, libs);
    let mut enums = Vec::new();
    collect(None, &mut Vec::new(), &ir.items, ids, &mut enums);
    let root = |(loc, _): &(Location, &abi::Enum)| loc.module.is_none() && loc.path.len() == 1;
    let (roots, rest): (Vec<_>, Vec<_>) = enums.into_iter().partition(root);
    let enums: Vec<_> = roots.into_iter().chain(rest).collect();

    let mut owners: HashMap<&str, usize> = HashMap::new();
    for (i, (loc, _)) in enums.iter().enumerate() {
        if let Some(name) = loc.path.last() {
            owners.entry(name).or_insert(i);
        }
    }
    let base = |j: usize| {
        let loc = &enums[j].0;
        numbered.get(loc).or(loc.path.last())
    };
    let mut names: Vec<Option<String>> = vec![None; enums.len()];
    let mut used: HashSet<String> = HashSet::new();
    for pass in [Pass::Own, Pass::Spell] {
        for i in 0..enums.len() {
            if names[i].is_some() {
                continue;
            }
            let (loc, e) = &enums[i];
            let owner = loc.path.last().and_then(|n| owners.get(n.as_str()));
            let owner = owner.copied().unwrap_or(i);
            let one = |j: usize| {
                let (other, f) = &enums[j];
                j != i
                    && !aliases.contains(loc)
                    && !aliases.contains(other)
                    && one_enum(&symbols, (loc, e), (other, f))
            };
            let free = |n: &String| !taken(n) && !used.contains(n);
            // What the producer numbered at the top of a place has no path
            // to tell it from the enum it was numbered past.
            let top = loc.path.len() == 1 && numbered.contains_key(loc);
            let kept = |j: usize| !numbered.contains_key(&enums[j].0) && base(j) == base(i);
            let first = || (0..enums.len()).find(|&j| kept(j) && one(j));
            let first = top.then(first).flatten();
            let shared = first.and_then(|j| names[j].clone());
            let name = match pass {
                _ if one(owner) => names[owner].clone(),
                _ if shared.is_some() => shared,
                Pass::Own if owner == i && first.is_none() => {
                    loc.path.last().filter(|n| free(n)).cloned()
                }
                Pass::Own => None,
                Pass::Spell => {
                    let path = loc.path.concat();
                    let alike = |j: &usize| names[*j].is_some() && base(*j) == base(i) && one(*j);
                    let same = (0..enums.len()).find(alike);
                    let ns = loc.path.split_last().map_or(&[][..], |(_, ns)| ns);
                    let stem = ns.concat() + base(i).map_or("", String::as_str);
                    let numbered = || (2..).map(|n| format!("{stem}{n}")).find(free);
                    match (free(&path), same) {
                        (true, _) => Some(path),
                        (false, Some(j)) => names[j].clone(),
                        (false, None) => numbered(),
                    }
                }
            };
            used.extend(name.clone());
            names[i] = name;
        }
    }
    let named = enums.into_iter().zip(names);
    named.filter_map(|((loc, _), n)| Some((loc, n?))).collect()
}

/// Where the declaration at `l` is written.
fn place(l: &Location) -> Context<'_> {
    let namespace = l.path.split_last().map_or(&[][..], |(_, ns)| ns);
    Context {
        module: l.module.as_deref(),
        namespace: namespace.iter().map(String::as_str).collect(),
        ..Context::default()
    }
}

/// The parsed declarations the arms of the enum at `loc` hold.
pub fn payloads(
    symbols: &Symbols<'_>,
    ids: &HashMap<Location, TypeId>,
    loc: &Location,
) -> Vec<TypeId> {
    let cx = place(loc);
    let held = |t: &abi::Type| match t {
        abi::Type::Named(r) => match symbols.resolve(&r.path, &cx) {
            Some(Target::Decl(l, _)) => ids.get(l).copied(),
            _ => None,
        },
        _ => None,
    };
    match symbols.resolve(&loc.absolute(), &Context::default()) {
        Some(Target::Decl(_, TypeDecl::Enum(e))) => {
            let arms = e.arms.iter().flat_map(|a| &a.payload);
            arms.filter_map(held).collect()
        }
        _ => Vec::new(),
    }
}

/// Whether two enums are one: the same arms, naming the same declarations
/// from either place.
fn one_enum(symbols: &Symbols<'_>, a: (&Location, &abi::Enum), b: (&Location, &abi::Enum)) -> bool {
    let ((la, ea), (lb, eb)) = (a, b);
    let (ca, cb) = (place(la), place(lb));
    let same = |p: &abi::Path| match (symbols.resolve(p, &ca), symbols.resolve(p, &cb)) {
        (Some(Target::Decl(x, _)), Some(Target::Decl(y, _))) => x == y,
        _ => false,
    };
    if ea.carrier != eb.carrier || ea.extends != eb.extends || ea.arms != eb.arms {
        return false;
    }
    let mut one = ea.extends.iter().all(&same);
    for t in ea.arms.iter().flat_map(|a| &a.payload) {
        t.walk(&mut |t| {
            if let abi::Type::Named(r) = t {
                one &= same(&r.path);
            }
        });
    }
    one
}

/// A declared class, interface or enum, as the name the parse scope
/// resolves to the same declaration.
fn named(cx: &Cx<'_>, path: &abi::Path) -> Option<TypeRef> {
    let segments = ts_segments(path);
    let parsed = cx.gctx.resolve_path(cx.scope, &segments.join("."));
    // A path that names another declaration from the container root may
    // be the producer printing a shadowed outer name.
    let root = Context {
        module: cx.module,
        ..Context::default()
    };
    let at_root = match cx.symbols.resolve(path, &root) {
        Some(Target::Decl(loc, _)) => Some(loc),
        _ => None,
    };
    match cx.symbols.resolve(path, &cx.context())? {
        Target::Assoc => {
            let a = cx.context().assoc(path)?;
            if cx.mono {
                return Some(TypeRef::Reference {
                    segments: vec![a.param.clone(), a.name.clone()],
                    generic_args: Vec::new(),
                });
            }
            let (_, row) = a.rows.first()?;
            return match ty(cx, row)? {
                t if synthesised(&t).is_some() => literals(cx, row).or(Some(t)),
                t => Some(t),
            };
        }
        Target::TypeParam if segments.len() == 1 && cx.erased.contains(&segments[0].as_str()) => {
            return Some(TypeRef::Any);
        }
        Target::TypeParam if segments.len() == 1 && cx.own.contains(&segments[0].as_str()) => {}
        // A type parameter the parse binds by the same name.
        Target::TypeParam => {
            let binds = |scope| {
                matches!(
                    cx.gctx.scopes.resolve_binding(scope, &segments[0]),
                    Some(ts_gen::parse::scope::Binding::TypeParam)
                )
            };
            if !binds(cx.scope) && !cx.bound.iter().copied().any(binds) {
                return None;
            }
        }
        // An enum the parse doesn't declare shadows none it could name.
        Target::Decl(loc, decl)
            if at_root.is_some_and(|r| r != loc)
                && (cx.ids.contains_key(loc) || !matches!(decl, TypeDecl::Enum(_))) =>
        {
            return cx.ids.get(loc).map(|&id| declared_ref(id));
        }
        // An alias, back-edges included, as the parse's alias of that name.
        Target::Decl(_, TypeDecl::Alias(_)) => {
            let id = parsed?;
            if !matches!(cx.gctx.get_type(id).kind, TypeKind::TypeAlias(_)) {
                return None;
            }
        }
        Target::Decl(loc, decl) => {
            // The model's own name for a lib type.
            if !cx.ids.contains_key(loc) && segments == ["ArrayBufferView"] {
                return Some(TypeRef::ArrayBufferView);
            }
            // std's `Object`, which TS `object` lowers to.
            if !cx.ids.contains_key(loc) && segments == ["Object"] {
                return Some(TypeRef::Object);
            }
            if !cx.ids.contains_key(loc) && matches!(decl, TypeDecl::Enum(_)) {
                // The enum of a named union, which the parse reads as its
                // alias. A name the parse declares somewhere else, a
                // module's in the globals too, is none of this enum's.
                let here = ts_segments(&loc.absolute()).join(".");
                let here = cx.gctx.resolve_path(cx.scope, &here);
                let own = |id: &TypeId| {
                    let module = cx.gctx.get_type(*id).module_context.specifier();
                    here == Some(*id) && module == loc.module.as_deref()
                };
                if let Some(id) = parsed.filter(own) {
                    let alias = matches!(cx.gctx.get_type(id).kind, TypeKind::TypeAlias(_));
                    return alias.then_some(TypeRef::Reference {
                        segments,
                        generic_args: Vec::new(),
                    });
                }
                return Some(TypeRef::Reference {
                    segments: vec![SYNTHESISED.into(), synthesised_name(cx, loc)?],
                    generic_args: Vec::new(),
                });
            }
            // A lib class, which the parse resolves to a lib declaration of
            // its own, if any.
            if !cx.ids.contains_key(loc) {
                let lib = parsed.is_none_or(|id| !cx.locations.contains_key(&id));
                if !matches!(decl, TypeDecl::Class(_)) || !lib {
                    return None;
                }
            } else if parsed != cx.ids.get(loc).copied() {
                return cx.ids.get(loc).map(|&id| declared_ref(id));
            }
        }
        _ => return None,
    }
    Some(TypeRef::Reference {
        segments,
        generic_args: Vec::new(),
    })
}
