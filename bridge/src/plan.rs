//! Matching the language module's imports to what the bridge provides: IR
//! members by key, and `tw` protocol operations by group and subject.

use std::collections::HashMap;
use std::rc::Rc;

use ts_gen_abi::ir::{Bound, MemberKind, Path, Type};
use ts_gen_abi::key::{Keyed, Role};
use ts_gen_abi::layout::{
    EnumLayout, Flow, FuncType, Kind, LangCore, Layouts, Repr, Signature, ValType,
};
use ts_gen_abi::profile::{Refs, Results, Throws};
use ts_gen_abi::protocol;
use ts_gen_abi::resolve::Context;
use ts_gen_abi::text;
use ts_gen_abi::union;

use crate::module::{ImportKind, Module};
use crate::{Error, Result};

pub enum Op<'a> {
    Member(Keyed<'a>),
    InstanceOf(Path),
    Box(Repr),
    Unbox {
        repr: Repr,
        checked: bool,
    },
    /// `("tw:new", ctor)`: `new C(...)` through JS (§17).
    New(Keyed<'a>),
    /// `("tw:tryUnbox", C)`, on the `C?` result's repr.
    TryUnbox(Repr),
    ArrLen,
    ArrGet(Repr),
    IsNullish,
    IsUndefined,
    /// `("tw:const", c)`, by `c`'s default name: served by the bridge
    /// module.
    Constant(&'static str),
    /// `("tw:destroy", F | C)` on the handle position's repr (§14).
    Destroy(Repr),
    /// `("tw:call", F)`: the language calls a JS function (§18).
    CallFn,
    /// `("tw:future", ...)` (§16).
    FutureState,
    Get,
    FutureError(Rc<EnumLayout>),
    FutureCancel,
    AddListener,
    RemoveListener,
    FutureNew,
    /// Several futures together, as the profile's `arr<Any>`.
    States,
    AddListenerList,
    RemoveListenerList,
    /// `suspend` and `suspend_list`, under `jspi = on`: the bridge
    /// module's suspending wrappers over these.
    Suspend,
    SuspendList,
    Resolve(Option<Repr>),
    Reject(Rc<EnumLayout>),
    /// `("tw:ret", vt)` and `("tw:ret", "push:vt")` (§12): served by the
    /// bridge module's spill.
    RetPop(&'static str),
    RetPush(&'static str),
    /// `("tw:err", E)` and `("tw:err", "set:E")` (§15).
    ErrRead(Rc<EnumLayout>),
    ErrSet(Rc<EnumLayout>),
    /// `("tw:err", "get:")` and `("tw:err", "set:")`, under `throws = status`:
    /// the kept exception, and the one an export throws.
    ErrTake,
    ErrRethrow,
    /// `("tw:loop", ...)` (§16).
    WorkAvailable,
    LoopDrop,
}

impl Op<'_> {
    /// An operation whose core type is fixed, not its signature's.
    fn fixed(&self) -> bool {
        matches!(
            self,
            Op::InstanceOf(_)
                | Op::ArrLen
                | Op::IsNullish
                | Op::IsUndefined
                | Op::Constant(_)
                | Op::FutureState
                | Op::FutureCancel
                | Op::AddListener
                | Op::RemoveListener
                | Op::Suspend
                | Op::FutureNew
                | Op::WorkAvailable
                | Op::LoopDrop
        )
    }
}

pub struct Func<'a> {
    pub module: String,
    pub name: String,
    pub op: Op<'a>,
    pub sig: Signature,
    /// The core type and its spilled slots, as the glue serves it.
    pub core: LangCore,
    /// Under `throws = status`, the status the call reports when it
    /// throws: the language declares it ahead of `core`'s results (§15).
    pub status: Option<i32>,
}

pub struct Tag {
    pub module: String,
    pub name: String,
    pub layout: Rc<EnumLayout>,
}

pub struct Plan<'a> {
    pub funcs: Vec<Func<'a>>,
    pub tags: Vec<Tag>,
}

impl<'a> Plan<'a> {
    pub fn new(l: &Layouts<'a>, m: &Module) -> Result<Plan<'a>> {
        let p = l.profile;
        let mut members: HashMap<(String, String), Keyed<'a>> = HashMap::new();
        let mut ctors: HashMap<String, Keyed<'a>> = HashMap::new();
        // Members with a payload enum or `buffer` parameter, by import module,
        // whose variants are derived when imported (§7).
        let mut unions: HashMap<String, Vec<Keyed<'a>>> = HashMap::new();
        // A lib's members are imports too (§5), after the IR's own. Each is
        // under the module the language declares it with (§12).
        for k in l.keys.members().into_iter().chain(l.keys.lib_members()) {
            match &k.role {
                Role::Import(module) => {
                    let module = p.module(module).to_string();
                    if union::varies(&l.keys, &k) {
                        unions.entry(module.clone()).or_default().push(k.clone());
                    }
                    members.entry((module, k.key.clone())).or_insert(k);
                }
                Role::Export if matches!(k.member.kind, MemberKind::New(_)) => {
                    ctors.insert(k.key.clone(), k);
                }
                Role::Export => {}
            }
        }
        let group = |default: &str| p.name(default).to_string();
        let defaults = [
            protocol::GLOBAL,
            protocol::INSTANCEOF,
            protocol::DESTROY,
            protocol::CALL,
            protocol::BOX,
            protocol::UNBOX,
            protocol::UNBOX_UNCHECKED,
            protocol::TRY_UNBOX,
            protocol::NEW,
            protocol::ARR,
            protocol::IS,
            protocol::CONST,
            protocol::TAG,
            protocol::FUTURE,
            protocol::LOOP,
            protocol::RET,
            protocol::ERR,
        ];
        let groups: Vec<String> = defaults.iter().map(|g| group(g)).collect();
        let mut plan = Plan {
            funcs: Vec::new(),
            tags: Vec::new(),
        };
        for i in &m.imports {
            let what = || format!("(\"{}\", \"{}\")", i.module, i.name);
            // A module neither the IR nor the protocol names is the
            // embedder's, passed to `instantiate` alongside the bridge.
            let embedders = !groups.contains(&i.module)
                && !i.module.starts_with(protocol::PREFIX)
                && !members.keys().any(|(m, _)| *m == i.module);
            // Under `mangle` (§19) the bridge provides symbols of one module.
            if let Some(m) = &p.mangle {
                if i.foreign && !embedders {
                    let to = p.import(&i.module, &i.name);
                    return Err(Error::Import(format!(
                        "{}: under `mangle = {m}` the language imports it as (\"{m}\", \"{}\")",
                        what(),
                        to.name
                    )));
                }
                if !i.foreign && embedders {
                    return Err(Error::Import(format!(
                        "{}: no IR member or protocol operation is of this module",
                        what()
                    )));
                }
            }
            if embedders {
                continue;
            }
            if let ImportKind::Unreadable(e) = &i.kind {
                return Err(Error::Import(format!("{}: {e}", what())));
            }
            if i.module == protocol::TABLE {
                table_import(l, &i.name, &i.kind, &what)?;
                continue;
            }
            if let ImportKind::Tag(ty) = &i.kind {
                if p.throws != Throws::Tag {
                    return Err(Error::Import(format!(
                        "{}: `throws = {}` uses no tags; read JS exceptions with `tw:err`",
                        what(),
                        p.throws
                    )));
                }
                if i.module != group(protocol::TAG) {
                    return Err(Error::Import(format!("{}: an unknown tag", what())));
                }
                let path = type_path(&i.name, &what)?;
                let layout = l.enum_of(&path, &Context::default(), Flow::ToLang)?;
                let want = l.tag(&path, &Context::default())?;
                let want: Vec<ValType> = want.iter().map(|v| l.lang_val(v)).collect();
                check(&what(), &ty.params, &want)?;
                plan.tags.push(Tag {
                    module: i.module.clone(),
                    name: i.name.clone(),
                    layout,
                });
                continue;
            }
            let ImportKind::Func(ty) = &i.kind else {
                return Err(Error::Import(format!(
                    "{}: the bridge provides only functions and tags",
                    what()
                )));
            };
            let cx = Context::default();
            let arm = |name: &str| {
                unions.get(&i.module)?.iter().find_map(|k| {
                    union::variants(&l.keys, k)
                        .into_iter()
                        .find(|(key, _)| key == name)
                        .map(|(_, tys)| (k.clone(), tys))
                })
            };
            let (op, sig) = if let Some(k) = members.get(&(i.module.clone(), i.name.clone())) {
                let sig = l.member(k, &[])?;
                (Op::Member(k.clone()), sig)
            } else if let Some((k, tys)) = arm(&i.name) {
                // An arm variant: the same call, the arm's payload converted.
                let sig = l.member_as(&k, &[], Some(&tys))?;
                (Op::Member(k), sig)
            } else if i.module == group(protocol::INSTANCEOF) {
                let path = type_path(&i.name, &what)?;
                let sig = Signature::default();
                (Op::InstanceOf(path), sig)
            } else if i.module == group(protocol::BOX) {
                let t = subject(&i.name, &what)?;
                let sig = l.box_(&t, &cx)?;
                (Op::Box(sig.params[0].repr.clone()), sig)
            } else if i.module == group(protocol::UNBOX)
                || i.module == group(protocol::UNBOX_UNCHECKED)
            {
                let t = subject(&i.name, &what)?;
                let sig = l.unbox(&t, &cx)?;
                let repr = match sig.results.first() {
                    Some(r) => r.repr.clone(),
                    None => l.repr(&t, &cx, Flow::ToLang)?,
                };
                let checked = i.module == group(protocol::UNBOX);
                (Op::Unbox { repr, checked }, sig)
            } else if i.module == group(protocol::NEW) {
                let Some(k) = ctors.get(&i.name) else {
                    return Err(Error::Import(format!(
                        "{}: not an exported class's constructor",
                        what()
                    )));
                };
                (Op::New(k.clone()), l.construct(k)?)
            } else if i.module == group(protocol::TRY_UNBOX) {
                let t = subject(&i.name, &what)?;
                let sig = l.try_unbox(&t, &cx)?;
                (Op::TryUnbox(sig.results[0].repr.clone()), sig)
            } else if i.module == group(protocol::IS) && i.name == protocol::IS_NULLISH {
                (Op::IsNullish, Signature::default())
            } else if i.module == group(protocol::IS) && i.name == protocol::IS_UNDEFINED {
                (Op::IsUndefined, Signature::default())
            } else if let Some(c) = [protocol::UNIT, protocol::TRUE, protocol::FALSE]
                .into_iter()
                .find(|c| i.module == group(protocol::CONST) && i.name == *c)
            {
                (Op::Constant(c), Signature::default())
            } else if i.module == group(protocol::ARR) && i.name == "len" {
                let sig = Signature::default();
                (Op::ArrLen, sig)
            } else if i.module == group(protocol::ARR) && i.name.starts_with("get<") {
                let t = subject(&i.name["get<".len()..i.name.len() - 1], &what)?;
                let sig = l.arr_get(&t, &cx)?;
                let repr = l.repr(&t, &cx, Flow::ToLang)?;
                (Op::ArrGet(repr), sig)
            } else if i.module == group(protocol::DESTROY) {
                let t = subject(&i.name, &what)?;
                let handle = l.box_(&t, &cx)?.params.remove(0);
                if !matches!(
                    handle.repr.kind,
                    Kind::Handle { .. }
                        | Kind::Fn {
                            provided: Some(_),
                            ..
                        }
                ) {
                    return Err(Error::Import(format!(
                        "{}: only exported classes and function types have handles",
                        what()
                    )));
                }
                let sig = Signature {
                    params: vec![handle.clone()],
                    results: Vec::new(),
                    throws: None,
                };
                (Op::Destroy(handle.repr), sig)
            } else if i.module == group(protocol::CALL) {
                let Type::Fn(f) = subject(&i.name, &what)? else {
                    return Err(Error::Import(format!(
                        "{}: expected a function type",
                        what()
                    )));
                };
                (Op::CallFn, l.call_import(&f, &cx)?)
            } else if i.module == group(protocol::FUTURE) {
                let empty = Signature::default();
                let arg = |prefix: &str| {
                    i.name
                        .strip_prefix(prefix)
                        .and_then(|n| n.strip_suffix('>'))
                };
                match i.name.as_str() {
                    "state" => (Op::FutureState, empty),
                    "cancel" => (Op::FutureCancel, empty),
                    "add_listener" => (Op::AddListener, empty),
                    "remove_listener" => (Op::RemoveListener, empty),
                    "states" => (Op::States, l.future_states()?),
                    "add_listener_list" => (Op::AddListenerList, l.future_listener_list()?),
                    "remove_listener_list" => (Op::RemoveListenerList, l.future_listener_list()?),
                    "suspend" | "suspend_list" if !p.jspi => {
                        return Err(Error::Import(format!(
                            "{}: `{}` needs `jspi = on`",
                            what(),
                            i.name
                        )));
                    }
                    "suspend" => (Op::Suspend, empty),
                    "suspend_list" => (Op::SuspendList, l.future_suspend_list()?),
                    "new" => (Op::FutureNew, empty),
                    _ => {
                        if let Some(s) = arg("get<") {
                            let (t, e) = protocol::split_future_subject(s);
                            let sig =
                                l.future_get(&subject(t, &what)?, &type_path(e, &what)?, &cx)?;
                            (Op::Get, sig)
                        } else if let Some(t) = arg("resolve<") {
                            let sig = l.future_resolve(&subject(t, &what)?, &cx)?;
                            (Op::Resolve(sig.params.get(1).map(|p| p.repr.clone())), sig)
                        } else if let Some(e) = arg("error<") {
                            let path = type_path(e, &what)?;
                            let sig = l.future_error(&path, &cx)?;
                            (Op::FutureError(l.enum_of(&path, &cx, Flow::ToLang)?), sig)
                        } else if let Some(e) = arg("reject<") {
                            let path = type_path(e, &what)?;
                            let sig = l.future_reject(&path, &cx)?;
                            (Op::Reject(l.enum_of(&path, &cx, Flow::ToJs)?), sig)
                        } else {
                            return Err(Error::Import(format!(
                                "{}: not a future operation",
                                what()
                            )));
                        }
                    }
                }
            } else if i.module == group(protocol::RET) {
                if p.results != Results::Single {
                    return Err(Error::Import(format!(
                        "{}: the spill needs `results = single`",
                        what()
                    )));
                }
                if p.refs == Refs::Index && i.name.ends_with("externref") {
                    return Err(Error::Import(format!(
                        "{}: under `refs = index` a spilled reference is an `i32` slot",
                        what()
                    )));
                }
                let (push, vt) = match i.name.strip_prefix(protocol::RET_PUSH) {
                    Some(vt) => (true, vt),
                    None => (false, i.name.as_str()),
                };
                let Some(vt) = protocol::SPILL_TYPES.iter().find(|t| **t == vt) else {
                    return Err(Error::Import(format!("{}: not a spill type", what())));
                };
                let empty = Signature::default();
                (
                    if push {
                        Op::RetPush(vt)
                    } else {
                        Op::RetPop(vt)
                    },
                    empty,
                )
            } else if i.module == group(protocol::ERR) {
                if p.throws == Throws::Tag {
                    return Err(Error::Import(format!(
                        "{}: `tw:err` needs `throws = js` or `throws = status`",
                        what()
                    )));
                }
                let (set, e) = match i.name.strip_prefix(protocol::ERR_SET) {
                    Some(e) => (true, e),
                    None => (false, i.name.as_str()),
                };
                let empty = Signature::default();
                if i.name == protocol::err_take().name || i.name == protocol::err_rethrow().name {
                    if p.throws != Throws::Status {
                        return Err(Error::Import(format!(
                            "{}: an exception crosses as itself only under `throws = status`",
                            what()
                        )));
                    }
                    (if set { Op::ErrRethrow } else { Op::ErrTake }, empty)
                } else {
                    let path = type_path(e, &what)?;
                    let op = if set {
                        Op::ErrSet(l.enum_of(&path, &cx, Flow::ToJs)?)
                    } else {
                        Op::ErrRead(l.enum_of(&path, &cx, Flow::ToLang)?)
                    };
                    (op, empty)
                }
            } else if i.module == group(protocol::LOOP) {
                let empty = Signature::default();
                match i.name.as_str() {
                    "work_available" => (Op::WorkAvailable, empty),
                    "drop" => (Op::LoopDrop, empty),
                    _ => return Err(Error::Import(format!("{}: not a loop operation", what()))),
                }
            } else if let Some((base, targs)) = mono(&i.name) {
                // A mono variant (§13): the generic member, with its type
                // arguments substituted.
                // Or an arm variant of one, which converts the arm's payload.
                let (k, over) = match members.get(&(i.module.clone(), base.clone())) {
                    Some(k) => (k.clone(), None),
                    None => match arm(&base) {
                        Some((k, tys)) => (k, Some(tys)),
                        None => {
                            return Err(Error::Import(format!(
                                "{}: no generic IR member has this name",
                                what()
                            )))
                        }
                    },
                };
                let targs = mono_args(&targs, &what)?;
                bounds(l, &k, &targs, &what)?;
                let sig = l.member_as(&k, &targs, over.as_deref())?;
                (Op::Member(k), sig)
            } else {
                return Err(Error::Import(format!(
                    "{}: no IR member or protocol operation has this name",
                    what()
                )));
            };
            let want = if let Op::RetPop(vt) | Op::RetPush(vt) = &op {
                let v = spill_type(vt);
                if matches!(op, Op::RetPush(_)) {
                    FuncType {
                        params: vec![v],
                        results: Vec::new(),
                    }
                } else {
                    FuncType {
                        params: Vec::new(),
                        results: vec![v],
                    }
                }
            } else if let Op::ErrTake | Op::ErrRethrow = &op {
                let ex = vec![ValType::EXTERNREF];
                match op {
                    Op::ErrTake => FuncType {
                        params: Vec::new(),
                        results: ex,
                    },
                    _ => FuncType {
                        params: ex,
                        results: Vec::new(),
                    },
                }
            } else if let Op::ErrRead(e) | Op::ErrSet(e) = &op {
                let wire = l.tag(&type_path(&e.path, &what)?, &cx)?;
                if matches!(op, Op::ErrSet(_)) {
                    FuncType {
                        params: wire,
                        results: Vec::new(),
                    }
                } else {
                    // Under `throws = status` the exception is the one an
                    // import reported, which the bridge holds.
                    let params = match p.throws {
                        Throws::Status => Vec::new(),
                        _ => vec![ValType::EXTERNREF],
                    };
                    FuncType {
                        params,
                        results: wire,
                    }
                }
            } else if op.fixed() {
                let default = match &op {
                    Op::InstanceOf(_) => protocol::INSTANCEOF,
                    Op::ArrLen => protocol::ARR,
                    Op::IsNullish | Op::IsUndefined => protocol::IS,
                    Op::Constant(_) => protocol::CONST,
                    Op::WorkAvailable | Op::LoopDrop => protocol::LOOP,
                    _ => protocol::FUTURE,
                };
                l.fixed_op(Some(default), &i.name)
                    .expect("a fixed protocol operation")
            } else {
                sig.core()
            };
            let core = if matches!(op, Op::RetPop(_) | Op::RetPush(_)) {
                LangCore {
                    ty: want.clone(),
                    spill: Vec::new(),
                }
            } else {
                l.lang_core(&want)?
            };
            // An import that runs JS or validates a JS value reports a
            // status in place of throwing (§15).
            let default = defaults
                .iter()
                .find(|d| group(d) == i.module)
                .map_or(i.module.as_str(), |d| *d);
            let reports = protocol::reports_status(default, &i.name);
            let status = (p.throws == Throws::Status && reports).then(|| {
                if sig.throws.is_some() {
                    protocol::STATUS_ERROR
                } else {
                    protocol::STATUS_EXCEPTION
                }
            });
            let lang = match status {
                // Its own slot 0 spills under `results = single`, which a GC
                // reference can't (§12).
                Some(_) => l
                    .lang_core(&l.status(&want))
                    .map_err(|e| Error::Import(format!("{}: {e}", what())))?,
                None => core.clone(),
            };
            let lang = l.lang_ty(&lang.ty);
            check(&what(), &ty.params, &lang.params)?;
            check(&what(), &ty.results, &lang.results)?;
            plan.funcs.push(Func {
                module: i.module.clone(),
                name: i.name.clone(),
                op,
                sig,
                core,
                status,
            });
        }
        Ok(plan)
    }
}

/// An import of the bridge's `tw:table` (§14): the table, a base, or the
/// allocator, which the bridge module defines when the language imports it.
fn table_import(
    l: &Layouts<'_>,
    name: &str,
    kind: &ImportKind,
    what: &dyn Fn() -> String,
) -> Result<()> {
    let bad = |m: &str| Err(Error::Import(format!("{}: {m}", what())));
    match (name, kind) {
        (
            protocol::TABLE_TABLE,
            ImportKind::Table {
                externref,
                table64,
                initial,
                maximum,
            },
        ) => {
            if !externref {
                return bad("the table holds `externref`");
            }
            if *table64 {
                return bad("the table is 32-bit indexed, so its import can't be `table64`");
            }
            if maximum.is_some() {
                return bad(
                    "the bridge's table grows without a maximum, so the import can't declare one",
                );
            }
            if *initial > u64::from(protocol::DEFAULT_HEAP_BASE) {
                return bad(&format!(
                    "the table starts at {} slots, so it can't require more",
                    protocol::DEFAULT_HEAP_BASE
                ));
            }
            Ok(())
        }
        (
            protocol::TABLE_STACK_BASE | protocol::TABLE_CONST_BASE | protocol::TABLE_HEAP_BASE,
            ImportKind::Global(t, mutable),
        ) => {
            if *t != wasmparser::ValType::I32 || *mutable {
                return bad("a base is an immutable `i32` global");
            }
            Ok(())
        }
        (_, ImportKind::Func(ty)) => match l.fixed_op(Some(protocol::TABLE), name) {
            Some(want) => {
                check(&what(), &ty.params, &want.params)?;
                check(&what(), &ty.results, &want.results)
            }
            None => bad("not a table operation"),
        },
        _ => bad("not in `tw:table`"),
    }
}

fn spill_type(vt: &str) -> ValType {
    match vt {
        "i32" => ValType::I32,
        "i64" => ValType::I64,
        "f32" => ValType::F32,
        "f64" => ValType::F64,
        _ => ValType::EXTERNREF,
    }
}

/// Splits a mono key into the generic key and its type argument list:
/// `Map#get<Str,f64>(K)` is `Map#get(K)` and `Str,f64`.
pub(crate) fn mono(key: &str) -> Option<(String, String)> {
    // A quoted name holds any character.
    let (open, _) = protocol::unquoted(key).find(|(_, c)| matches!(c, b'<' | b'('))?;
    if key.as_bytes()[open] != b'<' {
        return None;
    }
    let bytes = key.as_bytes();
    let mut depth = 0i32;
    for (i, c) in protocol::unquoted(key).skip_while(|(i, _)| *i < open) {
        match c {
            b'<' | b'(' => depth += 1,
            b'>' if i > 0 && bytes[i - 1] == b'-' => {}
            b'>' | b')' => {
                depth -= 1;
                if depth == 0 {
                    if c != b'>' || !key[i + 1..].starts_with('(') {
                        return None;
                    }
                    let base = format!("{}{}", &key[..open], &key[i + 1..]);
                    return Some((base, key[open + 1..i].to_string()));
                }
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn mono_args(list: &str, what: &dyn Fn() -> String) -> Result<Vec<Type>> {
    match subject(&format!("T<{list}>"), what)? {
        Type::Named(r) => Ok(r.args),
        _ => Err(Error::Import(format!("{}: bad type arguments", what()))),
    }
}

/// A concrete bound `T in (A, B)` admits only its listed types (§13).
pub(crate) fn bounds(
    l: &Layouts<'_>,
    k: &Keyed<'_>,
    targs: &[Type],
    what: &dyn Fn() -> String,
) -> Result<()> {
    let tparams = k
        .class()
        .into_iter()
        .flat_map(|c| &c.tparams)
        .chain(&k.member.tparams);
    let global = Context::default();
    let tparams: Vec<_> = tparams.collect();
    let none = std::collections::HashMap::new();
    let subst: std::collections::HashMap<&str, Type> = tparams
        .iter()
        .zip(targs)
        .map(|(p, t)| (p.name.as_str(), l.keys.symbols.absolute(t, &global, &none)))
        .collect();
    for (p, t) in tparams.into_iter().zip(targs) {
        // A key is a literal type naming a property of its map, or `str`
        // (§13).
        if let Some(Bound::KeyOf(m)) = &p.bound {
            use ts_gen_abi::keyed::{self, Map};
            let m = l.keys.symbols.absolute(m, &k.cx, &subst);
            let named = match (keyed::map(&l.keys.symbols, &m, &global), t) {
                // A key that stays a value.
                (Some(_), Type::Str) => true,
                (Some(Map::Open(_)), Type::Lit(ts_gen_abi::ir::Literal::Str(_))) => true,
                (Some(Map::Closed(_)), Type::Lit(lit)) => {
                    keyed::index(&l.keys.symbols, &m, lit, &global).is_some()
                }
                _ => false,
            };
            if !named {
                return Err(Error::Import(format!(
                    "{}: `{}` isn't a key of `{}`",
                    what(),
                    l.keys.ty(t, &global),
                    l.keys.ty(&m, &global)
                )));
            }
            continue;
        }
        let Some(Bound::In(allowed)) = &p.bound else {
            continue;
        };
        let got = l.keys.ty(t, &global);
        if !allowed.iter().any(|a| l.keys.ty(a, &k.cx) == got) {
            return Err(Error::Import(format!(
                "{}: `{got}` isn't in the bound of `{}`",
                what(),
                p.name
            )));
        }
    }
    Ok(())
}

fn subject(s: &str, what: &dyn Fn() -> String) -> Result<Type> {
    text::parse_type(s).map_err(|e| Error::Import(format!("{}: {e}", what())))
}

fn type_path(s: &str, what: &dyn Fn() -> String) -> Result<Path> {
    match subject(s, what)? {
        Type::Named(r) if r.args.is_empty() => Ok(r.path),
        _ => Err(Error::Import(format!(
            "{}: expected a declaration path",
            what()
        ))),
    }
}

pub(crate) fn check(what: &str, got: &[ValType], want: &[ValType]) -> Result<()> {
    if got == want {
        return Ok(());
    }
    let list = |vs: &[ValType]| {
        let vs: Vec<String> = vs.iter().map(ToString::to_string).collect();
        format!("({})", vs.join(", "))
    };
    Err(Error::Import(format!(
        "{what}: the language declares {}, the layout is {}",
        list(got),
        list(want)
    )))
}
