//! IR members in the generator's signature model.
//!
//! The Rust signature pipeline renders [`ts_gen_model::ir`] types. A callable read
//! from the IR keeps its IR overloads, already expanded by the producer,
//! and states each type in that model. A type the model has no statement
//! for leaves its callable unbound, with the reason ([`Cx::why`]).

use std::collections::HashMap;

use ts_gen_abi::ir as abi;
use ts_gen_abi::resolve::{Context, Location, Symbols, Target, TypeDecl};

use ts_gen_model::context::{GlobalContext, TypeId, DECLARED};
use ts_gen_model::ir::{AbiScalar, FunctionSig, Param, Throws, TypeRef};
use ts_gen_model::scope::ScopeId;

/// One IR overload, stated in the signature model.
#[derive(Clone)]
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
    /// Whether it states what the call throws apart from what the future
    /// it returns rejects with (`future<T, E> throws X`).
    pub throws_apart: bool,
    pub doc: Option<String>,
    /// The types a binding per arm takes for each parameter that expands:
    /// a `union` one's arms, or a `buffer`'s classes and bytes.
    pub arms: Vec<Option<Vec<TypeRef>>>,
    /// The arms of the union alias each parameter that names one takes
    /// whole, which bind where Rust declares no type for it.
    pub taken: Vec<Option<Vec<TypeRef>>>,
    /// The literals the call fills dictionary parameters with:
    /// `(parameter, field, literal)`.
    pub fills: Vec<(usize, String, String)>,
    /// The parameters standing for a dictionary the bridge makes and fills
    /// with constants alone, which a binding's wrapper makes.
    pub made: Vec<usize>,
}

impl Overload {
    /// A setter's overload writing `t`.
    pub fn writing(t: TypeRef) -> Self {
        Overload {
            params: vec![Param {
                name: "value".to_string(),
                js_name: None,
                type_ref: t,
                optional: false,
                variadic: false,
                slice_mode: None,
            }],
            args: vec![Arg::Param(0)],
            tparams: Vec::new(),
            defaults: Vec::new(),
            return_type: TypeRef::Void,
            throws: Throws::Never,
            throws_apart: false,
            doc: None,
            arms: vec![None],
            taken: vec![None],
            fills: Vec::new(),
            made: Vec::new(),
        }
    }
}

/// What a callable's types resolve against.
pub struct Cx<'a> {
    pub gctx: &'a GlobalContext,
    pub symbols: &'a Symbols<'a>,
    pub ids: &'a HashMap<Location, TypeId>,
    pub locations: &'a HashMap<TypeId, Location>,
    /// See [`union_aliases`].
    pub aliases: &'a HashMap<String, Location>,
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
    /// The first construct the model couldn't state.
    pub why: &'a std::cell::RefCell<Option<String>>,
    /// The payload enums whose arms are being stated.
    pub stating: &'a std::cell::RefCell<Vec<Location>>,
}

impl Cx<'_> {
    /// `None`, for `construct`, which the model can't state.
    fn unstated<T>(&self, construct: impl FnOnce() -> String) -> Option<T> {
        let mut why = self.why.borrow_mut();
        if why.is_none() {
            *why = Some(construct());
        }
        None
    }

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
    /// A constant, as the literal type of its value.
    Lit(TypeRef),
    /// `null`, in place of the `T!` parameter of this name where it has one.
    Null(Option<String>),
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
/// `nulls` names the `T!` parameters whose `null` arm it is, by the
/// place of each in its `@js(args)`, and `omittable` the parameters a
/// shorter overload leaves out.
pub fn overload(
    cx: &Cx<'_>,
    m: &abi::Member,
    nulls: &[(usize, String)],
    omittable: &[String],
) -> Option<Overload> {
    let mut template = None;
    for e in &m.meta.attrs.js {
        match e {
            // The value a constructor `new`s is the binding's `js_class`.
            abi::JsEntry::Name(_) | abi::JsEntry::Symbol(_) | abi::JsEntry::New(_) => {}
            // wasm-bindgen: a binding can't cancel its call, so reads it
            // without the `AbortSignal` it would pass.
            abi::JsEntry::Let(..) | abi::JsEntry::Cancel(_) => {}
            abi::JsEntry::Args(t) => template = Some(t),
            abi::JsEntry::Object(_) => return cx.unstated(|| "`@js(object)`".into()),
            abi::JsEntry::Index => return cx.unstated(|| "`@js(index)`".into()),
            abi::JsEntry::This(_) => return cx.unstated(|| "`@js(this)`".into()),
            abi::JsEntry::Super(_) => return cx.unstated(|| "`@js(super)`".into()),
            abi::JsEntry::Literal(_) | abi::JsEntry::Class(_) => {
                return cx.unstated(|| "an enum arm's `@js` entry".into())
            }
        }
    }
    if m.meta.attrs.once {
        return cx.unstated(|| "`@once`".into());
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
                let abi::Expr::Fill {
                    over: Some(param),
                    fields,
                } = e
                else {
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
            .enumerate()
            .filter(
                |(_, e)| !matches!(e, abi::Expr::Fill { over: Some(p), .. } if index(p).is_none()),
            )
            .map(|(at, e)| match e {
                abi::Expr::Spread(n) | abi::Expr::Fill { over: Some(n), .. } => {
                    index(n).map(Arg::Param)
                }
                abi::Expr::Lit(abi::Literal::Null) => {
                    let name = nulls.iter().find(|(i, _)| *i == at);
                    Some(Arg::Null(name.map(|(_, n)| n.clone())))
                }
                abi::Expr::Lit(l) => Some(Arg::Lit(literal_type(l))),
                abi::Expr::Undefined => cx.unstated(|| "an `undefined` argument".into()),
                e => match e.as_name() {
                    Some(n) => index(n).map(Arg::Param),
                    None => cx.unstated(|| "an argument the bridge computes".into()),
                },
            })
            .collect::<Option<Vec<_>>>()?,
    };
    let fills = template.map_or(Vec::new(), |t| {
        t.iter()
            .filter_map(|e| match e {
                abi::Expr::Fill {
                    over: Some(param),
                    fields,
                } => Some((index(param)?, fields)),
                _ => None,
            })
            .flat_map(|(j, fields)| {
                fields.iter().filter_map(move |(f, x)| match x {
                    abi::Expr::Lit(abi::Literal::Str(v)) => Some((j, f.clone(), v.clone())),
                    _ => None,
                })
            })
            // A field the caller's dictionary declares by the literal is
            // set by its own factories.
            .filter(|(j, f, v)| !m.params.get(*j).is_some_and(|p| sets_itself(cx, p, f, v)))
            .collect()
    });
    let spread = |n: &str| {
        template.is_some_and(|t| {
            t.iter()
                .any(|e| matches!(e, abi::Expr::Spread(s) if s == n))
        })
    };
    // wasm-bindgen: a filled argument is absent only to be filled, with
    // the `AbortSignal` a binding doesn't pass or the literals its wrapper
    // sets on the caller's, so takes its type alone.
    let filled = |n: &str| {
        template.is_some_and(|t| {
            t.iter()
                .any(|e| matches!(e, abi::Expr::Fill { over: Some(p), .. } if p == n))
        })
    };
    let params = m
        .params
        .iter()
        .map(|p| {
            if p.once {
                return cx.unstated(|| format!("the `@once` parameter `{}`", p.name));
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
                        true => ts_gen_model::ir::SharedMemory::Rejected,
                        false => ts_gen_model::ir::SharedMemory::Accepted,
                    },
                ),
                t => t,
            };
            Some(Param {
                name: ts_gen_model::util::naming::to_snake_case(&p.name),
                js_name: None,
                type_ref: match filled(&p.name) {
                    true => t.without_undefined(),
                    false => t,
                },
                optional: false,
                variadic: spread(&p.name),
                slice_mode: view.map(|mutable| ts_gen_model::ir::SliceModeHint::View { mutable }),
            })
        })
        .chain(made.iter().map(|(name, t)| {
            Some(Param {
                name: ts_gen_model::util::naming::to_snake_case(name),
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
        p => cx.unstated(|| {
            format!(
                "`throws {}`, which isn't a throws enum",
                p.segments.join(".")
            )
        }),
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
    let mut arms: Vec<Option<Vec<TypeRef>>> = m
        .params
        .iter()
        .map(|p| arms(cx, p, omittable.contains(&p.name)))
        .chain(made.iter().map(|_| Some(None)))
        .collect::<Option<_>>()?;
    // A setter takes each named enum the enum it writes extends as itself
    // too (`enum CodeOrT1 extends Code`).
    if let ([whole], [slot @ None]) = (&params[..], &mut arms[..]) {
        let bases = bases(cx, m).into_iter().map(|(t, _)| t);
        let each: Vec<_> = std::iter::once(whole.type_ref.clone())
            .chain(bases)
            .collect();
        *slot = (each.len() > 1).then_some(each);
    }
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
        throws_apart: m.throws.is_some() && matches!(m.result, abi::Type::Future(..)),
        doc: m.meta.doc.clone(),
        arms,
        taken: m
            .params
            .iter()
            .map(|p| taken_arms(cx, p, omittable.contains(&p.name)))
            .chain(made.iter().map(|_| None))
            .collect(),
        made: (0..made.len()).map(|at| m.params.len() + at).collect(),
    })
}

/// Whether the dictionary `p` takes writes `field` only as the literal `v`.
fn sets_itself(cx: &Cx<'_>, p: &abi::Param, field: &str, v: &str) -> bool {
    let t = match &p.ty {
        abi::Type::Nullable(t, _) => &**t,
        t => t,
    };
    let abi::Type::Named(r) = t else {
        return false;
    };
    let Some((_, TypeDecl::Class(c))) = cx.symbols.resolve_decl(&r.path, &cx.context()) else {
        return false;
    };
    let mut setters = c
        .members
        .iter()
        .filter(|m| matches!(m.kind, abi::MemberKind::Set(_)) && js_name(m) == Some(field))
        .peekable();
    setters.peek().is_some()
        && setters.all(|m| constant_write(m) == Some(TypeRef::StringLiteral(v.to_string())))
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

/// The types a binding per arm takes for `p`, where Rust expands it: a
/// `union` parameter's arms, each its literal or its one payload's type,
/// or the classes and bytes of a `buffer` without per-monomorphization.
/// An optional one a call can leave out (`omittable`) passes `undefined`
/// at its first arm alone, so no two bindings make the same call; one it
/// can't, at each. An arm `None` adds nothing to doesn't: a literal, or
/// `any`. The outer `None` is one the model can't state.
fn arms(cx: &Cx<'_>, p: &abi::Param, omittable: bool) -> Option<Option<Vec<TypeRef>>> {
    let (t, optional) = match &p.ty {
        abi::Type::Nullable(t, false) => (&**t, true),
        t => (t, false),
    };
    let arms = match t {
        abi::Type::Buffer if !cx.mono => buffer_arms(cx)?,
        _ if p.union => union_arms(cx, p)?,
        _ => return Some(None),
    };
    Some(Some(omitted(arms, optional, omittable)))
}

/// The arms of the union alias `p` takes whole, as [`arms`] has a `union`
/// parameter's, which bind where Rust declares no type for the alias.
fn taken_arms(cx: &Cx<'_>, p: &abi::Param, omittable: bool) -> Option<Vec<TypeRef>> {
    let (t, optional) = match &p.ty {
        abi::Type::Nullable(t, false) => (&**t, true),
        t => (t, false),
    };
    if p.union || !matches!(t, abi::Type::Named(_)) {
        return None;
    }
    let arms = quiet(cx, || union_arms(cx, p))?;
    Some(omitted(arms, optional, omittable))
}

/// The type each arm of the union `p` takes stands for (IR.md §7): its
/// literal, or its one payload's.
fn union_arms(cx: &Cx<'_>, p: &abi::Param) -> Option<Vec<TypeRef>> {
    let unstated = || format!("the `union` parameter `{}`", p.name);
    let arm = |a: &ts_gen_abi::enums::FlatArm<'_>| match &a.arm.payload[..] {
        [] => literal(a.arm).map(|l| vec![l]),
        [abi::Type::Buffer] if !cx.mono => buffer_arms(cx),
        [t] => {
            let t = cx.symbols.absolute(t, &a.context(), &HashMap::new());
            Some(vec![ty(cx, &t)?])
        }
        _ => None,
    };
    let each = |flat: &ts_gen_abi::enums::Flat<'_>| {
        let arms = flat.arms.iter().map(arm);
        Some(arms.collect::<Option<Vec<_>>>()?.concat())
    };
    match ts_gen_abi::union::with_flat(cx.symbols, &p.ty, &cx.context(), each) {
        Some(Some(Some(arms))) => Some(arms),
        _ => cx.unstated(unstated),
    }
}

/// `arms` with the `undefined` an `optional` parameter passes.
fn omitted(mut arms: Vec<TypeRef>, optional: bool, omittable: bool) -> Vec<TypeRef> {
    let takes = |a: &TypeRef| !matches!(a, TypeRef::StringLiteral(_) | TypeRef::Any);
    let at = match (optional, omittable) {
        (false, _) => 0,
        (true, true) => 1,
        (true, false) => arms.len(),
    };
    for arm in arms[..at].iter_mut().filter(|a| takes(a)) {
        *arm = TypeRef::union([arm.clone(), TypeRef::Undefined]);
    }
    arms
}

/// The type of the one value an arm without a payload stands for.
fn literal(arm: &abi::Arm) -> Option<TypeRef> {
    arm.meta.attrs.js.iter().find_map(|e| match e {
        abi::JsEntry::Literal(s) => Some(TypeRef::StringLiteral(s.clone())),
        _ => None,
    })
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
        ts_gen_model::ir::TypedArrayElement::U8,
        ts_gen_model::ir::SharedMemory::Accepted,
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

/// What a getter reads or a setter writes: a setter of a constant arm
/// its literal.
pub fn accessor(cx: &Cx<'_>, m: &abi::Member) -> Option<TypeRef> {
    let throws = |p: &abi::Path| p.is_err() || throws_enum(cx, p);
    if let Some(t) = constant_write(m) {
        return Some(t);
    }
    if !plain(m) {
        return cx.unstated(|| "an accessor with `@js` entries or type parameters".into());
    }
    if let Some(p) = m.throws.as_ref().filter(|p| !throws(p)) {
        return cx.unstated(|| {
            format!(
                "`throws {}`, which isn't a throws enum",
                p.segments.join(".")
            )
        });
    }
    match (&m.kind, &m.params[..]) {
        (abi::MemberKind::Get(_), []) => ty(cx, &m.result),
        (abi::MemberKind::Set(_), [p]) if !p.once => ty(cx, &p.ty),
        _ => cx.unstated(|| "an accessor of another shape".into()),
    }
}

/// The union aliases of string literals alone a setter's union names
/// (`Code | "T1"`), each of which it takes as itself too, and the literals
/// they hold. One that names another in turn (`type Code2 = Code | "CC"`)
/// stands for what it names.
pub fn bases(cx: &Cx<'_>, m: &abi::Member) -> Vec<(TypeRef, Vec<TypeRef>)> {
    let context = cx.context();
    let literals = |r: &abi::TypeRef| {
        let (arms, ..) = cx.symbols.union(&[abi::Type::Named(r.clone())], &context);
        let strings = arms.iter().map(|t| match t {
            abi::Type::Lit(abi::Literal::Str(s)) => Some(TypeRef::StringLiteral(s.clone())),
            _ => None,
        });
        strings
            .collect::<Option<Vec<_>>>()
            .filter(|all| all.len() > 1)
    };
    // Bounded, since a chain of aliases can be circular.
    fn leaves(
        cx: &Cx<'_>,
        arms: &[abi::Type],
        set: &dyn Fn(&abi::TypeRef) -> bool,
        depth: u8,
        out: &mut Vec<abi::TypeRef>,
    ) {
        for arm in arms {
            let abi::Type::Named(r) = arm else {
                continue;
            };
            if !set(r) {
                continue;
            }
            let inner = match cx.symbols.unfold(r, &cx.context()) {
                Some((_, abi::Type::Union(inner))) if depth < 32 => inner,
                _ => Vec::new(),
            };
            let before = out.len();
            leaves(cx, &inner, set, depth + 1, out);
            if out.len() == before {
                out.push(r.clone());
            }
        }
    }
    let (abi::MemberKind::Set(_), [p]) = (&m.kind, &m.params[..]) else {
        return Vec::new();
    };
    let abi::Type::Union(arms) = &p.ty else {
        return Vec::new();
    };
    let mut named = Vec::new();
    leaves(cx, arms, &|r| literals(r).is_some(), 0, &mut named);
    let base = |r: &abi::TypeRef| {
        Some((
            quiet(cx, || ty(cx, &abi::Type::Named(r.clone())))?,
            literals(r)?,
        ))
    };
    named.iter().filter_map(base).collect()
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
                [abi::Expr::Lit(l)] => lit = Some(l),
                _ => return None,
            },
            _ => return None,
        }
    }
    Some(literal_type(lit?))
}

/// A constant as the parse's literal type.
pub fn literal_type(l: &abi::Literal) -> TypeRef {
    match l {
        abi::Literal::Str(s) => TypeRef::StringLiteral(s.clone()),
        abi::Literal::Int(n) => TypeRef::NumberLiteral(*n as f64),
        abi::Literal::Bool(b) => TypeRef::BooleanLiteral(*b),
        abi::Literal::Null => TypeRef::Null,
    }
}

/// `t` in the signature model. `T!` reads as `T | null` and `T?` as
/// `T | undefined`.
fn ty(cx: &Cx<'_>, t: &abi::Type) -> Option<TypeRef> {
    use abi::Type as T;
    let unstated = || format!("the type `{}`", ts_gen_abi::text::print_type(t));
    Some(match t {
        T::Unit => TypeRef::Void,
        T::Never => TypeRef::Never,
        T::Str => TypeRef::String,
        T::Any => TypeRef::Any,
        T::Scalar(s) => scalar(*s)?,
        T::Buffer => TypeRef::union(buffer_handles(cx)?),
        T::View { elem, .. } if **elem == T::Buffer => TypeRef::TypedSlice(
            ts_gen_model::ir::TypedArrayElement::U8,
            ts_gen_model::ir::SharedMemory::Accepted,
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
                use ts_gen_model::ir::TypedArrayElement as E;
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
                    _ => return cx.unstated(unstated),
                };
                TypeRef::TypedSlice(element, ts_gen_model::ir::SharedMemory::Accepted)
            }
            _ => return cx.unstated(unstated),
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
            let segments = match named(cx, &r.path)? {
                TypeRef::Reference { segments, .. } => segments,
                named => return Some(named),
            };
            // Arguments that are each its parameter's default are the bare
            // name's.
            let tparams = match cx.symbols.resolve_decl(&r.path, &cx.context()) {
                Some((_, TypeDecl::Class(c))) => &c.tparams[..],
                Some((_, TypeDecl::Alias(a))) => &a.tparams[..],
                _ => &[],
            };
            let generic_args = match at_defaults(cx.symbols, r, tparams, &cx.context()) {
                true => Vec::new(),
                false => r
                    .args
                    .iter()
                    .map(|t| match ty(cx, t)? {
                        // A `unit` argument is TypeScript's `undefined`.
                        TypeRef::Void => Some(TypeRef::Undefined),
                        a => Some(a),
                    })
                    .collect::<Option<Vec<_>>>()?,
            };
            TypeRef::Reference {
                segments,
                generic_args,
            }
        }
        // A union an alias declares is that alias, wherever it is written.
        T::Union(arms) => match cx.aliases.get(&union_key(cx.symbols, arms, &cx.context())) {
            Some(alias) => named(cx, &alias.absolute())?,
            None => TypeRef::union(arms.iter().map(|t| ty(cx, t)).collect::<Option<Vec<_>>>()?),
        },
        T::Lit(l) => literal_type(l),
        _ => return cx.unstated(unstated),
    })
}

/// Whether each argument of `r`, written in `cx`, is the default of its
/// parameter among `tparams`: both name the same declarations, the default
/// from where its type is declared. A default naming a parameter before
/// it is no argument's.
pub(crate) fn at_defaults(
    symbols: &Symbols<'_>,
    r: &abi::TypeRef,
    tparams: &[abi::TypeParam],
    cx: &Context<'_>,
) -> bool {
    if r.args.len() != tparams.len() {
        return false;
    }
    let Some(declared) = symbols.inside(&r.path, cx) else {
        return false;
    };
    let declared = declared.with_tparams(tparams);
    let absolute = |t: &abi::Type, cx: &Context<'_>| symbols.absolute(t, cx, &HashMap::new());
    r.args.iter().zip(tparams).all(|(a, p)| {
        let Some(default) = &p.default else {
            return false;
        };
        let mut own = false;
        default.walk(&mut |t| {
            if let abi::Type::Named(n) = t {
                own |= matches!(symbols.resolve(&n.path, &declared), Some(Target::TypeParam));
            }
        });
        !own && absolute(default, &declared) == absolute(a, cx)
    })
}

/// What tells a union of `arms`, written in `cx`, from every other
/// (IR.md §8): its arms as they read, in order, each declaration by its
/// absolute path.
pub(crate) fn union_key(symbols: &Symbols<'_>, arms: &[abi::Type], cx: &Context<'_>) -> String {
    let (arms, ..) = symbols.union(arms, cx);
    let absolute = |t: &abi::Type| symbols.absolute(t, cx, &HashMap::new());
    ts_gen_abi::text::print_type(&abi::Type::Union(arms.iter().map(absolute).collect()))
}

/// The alias that names each union of `ir`, by the union's [`union_key`]:
/// the first of those `emitted` to declare it, which is the Rust type of
/// that union wherever it is written. An alias over type parameters names
/// none.
pub fn union_aliases(
    ir: &abi::Ir,
    symbols: &Symbols<'_>,
    emitted: &dyn Fn(&Location) -> bool,
) -> HashMap<String, Location> {
    fn collect<'a>(
        items: &'a [abi::Decl],
        cx: &Context<'a>,
        symbols: &Symbols<'_>,
        emitted: &dyn Fn(&Location) -> bool,
        out: &mut HashMap<String, Location>,
    ) {
        for d in items {
            match d {
                abi::Decl::Alias(a) if a.tparams.is_empty() => {
                    if let abi::Type::Union(arms) = &a.ty {
                        let loc = Location {
                            module: cx.module.map(Into::into),
                            path: cx
                                .namespace
                                .iter()
                                .copied()
                                .chain([&*a.name])
                                .map(Into::into)
                                .collect(),
                        };
                        if emitted(&loc) {
                            out.entry(union_key(symbols, arms, cx)).or_insert(loc);
                        }
                    }
                }
                abi::Decl::Namespace(n) => {
                    let mut inner = cx.clone();
                    inner.namespace.push(&n.name);
                    collect(&n.items, &inner, symbols, emitted, out);
                }
                abi::Decl::Module(m) => {
                    let inner = Context {
                        module: Some(&m.spec),
                        ..Context::default()
                    };
                    collect(&m.items, &inner, symbols, emitted, out);
                }
                _ => {}
            }
        }
    }
    let mut out = HashMap::new();
    collect(&ir.items, &Context::default(), symbols, emitted, &mut out);
    out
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
        S::I64 => TypeRef::AbiScalar(AbiScalar::I64),
        S::U64 => TypeRef::AbiScalar(AbiScalar::U64),
    })
}

/// The payload enum at `loc`, which Rust declares no type for, as the
/// union of what its arms stand for: each its literal, its number, or its
/// one payload's type. One with an arm that can't be stated so, or that
/// holds itself, is `any`.
fn enum_union(cx: &Cx<'_>, path: &abi::Path, loc: &Location, decl: &abi::Enum) -> TypeRef {
    let this = ts_gen_abi::enums::EnumRef {
        loc: Some(loc.clone()),
        lib: cx.symbols.lib_of(path, &cx.context()),
        decl,
    };
    // Its arms' types are written where it is declared.
    let cx = &Cx {
        module: loc.module.as_deref(),
        namespace: loc.path[..loc.path.len() - 1]
            .iter()
            .map(String::as_str)
            .collect(),
        tparams: cx.tparams.clone(),
        assoc: cx.assoc.clone(),
        erased: cx.erased.clone(),
        own: cx.own.clone(),
        ..*cx
    };
    let recursive = cx.stating.borrow().contains(loc);
    cx.stating.borrow_mut().push(loc.clone());
    let arms = ts_gen_abi::enums::flatten(cx.symbols, this)
        .ok()
        .filter(|_| !recursive)
        .and_then(|flat| {
            let carrier = matches!(flat.shape, ts_gen_abi::enums::Shape::Carrier(_));
            let arm = |a: &ts_gen_abi::enums::FlatArm<'_>| match &a.arm.payload[..] {
                [] if carrier => Some(TypeRef::NumberLiteral(a.value as f64)),
                [] => literal(a.arm),
                [p] => quiet(cx, || ty(cx, p)),
                _ => None,
            };
            flat.arms.iter().map(arm).collect::<Option<Vec<_>>>()
        });
    cx.stating.borrow_mut().pop();
    arms.map_or(TypeRef::Any, TypeRef::union)
}

/// `f`, whose failure isn't the callable's.
fn quiet<T>(cx: &Cx<'_>, f: impl FnOnce() -> Option<T>) -> Option<T> {
    let before = cx.why.borrow().clone();
    let r = f();
    if r.is_none() {
        *cx.why.borrow_mut() = before;
    }
    r
}

pub(crate) fn declared_ref(id: ts_gen_model::context::TypeId) -> TypeRef {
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

/// A declared class, interface or enum, as the name the parse scope
/// resolves to the same declaration.
fn named(cx: &Cx<'_>, path: &abi::Path) -> Option<TypeRef> {
    let segments = ts_segments(path);
    let name = || segments.join(".");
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
    let Some(target) = cx.symbols.resolve(path, &cx.context()) else {
        return cx.unstated(|| format!("`{}`, which the IR doesn't declare", name()));
    };
    match target {
        Target::Assoc => {
            let a = cx.context().assoc(path)?;
            if cx.mono {
                return Some(TypeRef::Reference {
                    segments: vec![a.param.clone(), a.name.clone()],
                    generic_args: Vec::new(),
                });
            }
            let (_, row) = a.rows.first()?;
            return ty(cx, row);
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
                    Some(ts_gen_model::scope::Binding::TypeParam)
                )
            };
            if !binds(cx.scope) && !cx.bound.iter().copied().any(binds) {
                return cx.unstated(|| {
                    format!(
                        "the type parameter `{}`, which its declaration doesn't bind",
                        name()
                    )
                });
            }
        }
        // An enum the model doesn't declare shadows none it could name.
        Target::Decl(loc, decl)
            if at_root.is_some_and(|r| r != loc)
                && (cx.ids.contains_key(loc) || !matches!(decl, TypeDecl::Enum(_))) =>
        {
            return match cx.ids.get(loc) {
                Some(&id) => Some(declared_ref(id)),
                None => cx.unstated(|| format!("`{}`, a shadowed declaration", name())),
            };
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
            if let (false, TypeDecl::Enum(e)) = (cx.ids.contains_key(loc), decl) {
                return Some(enum_union(cx, path, loc, e));
            }
            // A lib class, which the parse resolves to a lib declaration of
            // its own, if any.
            if !cx.ids.contains_key(loc) {
                let lib = parsed.is_none_or(|id| !cx.locations.contains_key(&id));
                if !matches!(decl, TypeDecl::Class(_)) || !lib {
                    return cx.unstated(|| format!("the lib declaration `{}`", name()));
                }
            } else if parsed != cx.ids.get(loc).copied() {
                return cx.ids.get(loc).map(|&id| declared_ref(id));
            }
        }
        _ => return cx.unstated(|| format!("`{}`, which names no type", name())),
    }
    Some(TypeRef::Reference {
        segments,
        generic_args: Vec::new(),
    })
}
