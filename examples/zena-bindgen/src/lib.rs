//! Zena bindings for the ts-gen IR (IR.md), compiled with Zena's `-t js`
//! against a `tw` bridge in the GC profile with host strings ([`profile`]).
//!
//! Every imported IR member is one `@external(module, key, "tw")` declare
//! function whose Zena types lower exactly to the member's wire layout from
//! [`ts_gen_abi::layout`]. The `tw` option makes a `String` cross as its JS
//! string handle and a GC reference as itself, so most positions need no
//! conversion; the rest (nullable scalars, payload enums, `arr<str>`, tuples)
//! are converted by the member's wrapper.
//!
//! Host classes and interfaces are extension classes on `externref`. They
//! are erased, so a host value is its handle wherever it goes, including a
//! generic external instantiated at it. Members of a generic class and
//! generic members are imported per instantiation through a templated name
//! (`Map#get<{K},{V}>(K)`), which the Zena compiler renders with the IR
//! spelling of each type argument: the bindings are fully monomorphized.
//! A callback over type parameters is called through a generic trampoline
//! whose `@export` name is templated the same way (`tw:call:fn({T})->{U}`),
//! so it exports at each instantiation it is passed at.
//!
//! An extension class has one superclass, which is the class a class
//! extends: its prototype chain. An interface it implements (IR.md §4) is
//! a method instead, `asI()`, which views the value as an `I` at no cost.
//! The class declares the interface's members, so the view is for a value
//! that goes where an `I` is taken. An interface's superclass is the first
//! it extends.
//!
//! A `type interface` (IR.md §4) is no value's type, so nothing of it is
//! bound: it is a class with no member, parent or `__wrap`, for the type
//! argument that names it as a map (`EventTarget<WebSocketEventMap>`),
//! which the compiler spells into that instantiation's imports. One no
//! binding names is not declared. A keyed member (IR.md §13) reads erased,
//! its key a `String`, and names no map.
//!
//! A parameter of a payload enum is an overload per arm (IR.md §7), each
//! importing the arm's variant, which crosses as itself: no case object
//! is made and none is encoded. A caller knows the arm it writes, so the
//! enum itself is taken only where the program can hold one whose arm it
//! doesn't name: one it reads, holds in an element or a type argument,
//! or a lib declares, and one with a literal arm, which has no variant.
//! A member one of whose arm overloads Zena can't bind takes it too.
//! Zena has one constructor per name, so a constructor's arm variants
//! are named constructors, named as a class's several constructors are
//! (`new Response.newWithStrAndInit(...)`). A payload enum no binding
//! names is not declared.
//!
//! A box as a type argument is typed for its conversion: `Str` and the
//! scalar boxes are the instantiation at the unboxed type, and a tuple,
//! array or typed array box is a handle class whose `unbox` converts it.
//! An enum argument is such a handle class too (`EntryBox`), instantiating
//! as `Any`: the IR spells no box for an enum, and at the enum itself the
//! member lays out its flattened value, which no one Zena type argument
//! is. A box over type parameters is a generic handle class (`Tuple2<K,
//! V>`, `ArrBox<T>`), and a future argument is `FutureBox<T>`, whose
//! `unbox` is the Zena future. No type argument is left the `externref`
//! of `Any` but in a class's own instantiation at a box of its type
//! parameters, which has no end.
//!
//! `Any` holds `null`, so it is an `externref | null`. As a type argument
//! it is `externref`, the Zena type that spells `Any` (`externref | null`
//! spells `Any?`), and a `future<Any>` is a `Future<externref | null>`
//! read and resolved at `externref`.
//!
//! A future of an enum with payloads from JS is read at the enum's name
//! as its arm and slots. One passed to JS is skipped.
//!
//! A `T!` has no Zena spelling: its Zena type, `T | null` or `Option<T>`,
//! spells `T?`. So a `future<T!>` is read and resolved at the `T` under
//! it, through operations whose templates write the `!` (`get<{T}!>`,
//! `resolve<{T}!>`). A type argument's name is the compiler's to spell,
//! from the argument's Zena type, so a `T!` there is an extension class
//! on `T | null` that is spelled `T!`: a `Map<Str, Str!>` is a
//! `Map<String, StrNull>`, whose members import at `<str,str!>`. Its
//! `value` is the `T | null`, and its constructor takes one. No class
//! lays out as a scalar's `T!` or spells a type parameter's, so a member
//! with either as a type argument is skipped.
//!
//! A `Str?` type argument is a class too, `StrOpt`, spelled `str?`. Its
//! `String | null` spells the same, but a member that reads its parameter
//! as a `T?` is an `Option<T>`, and Zena lays an `Option` of a
//! `String | null` out as a struct, where one of the class is the IR's
//! `str?`: a `Record<Str?>` is a `Record<StrOpt>`.
//!
//! The standard library's `Iterator<T>` gains `step()`, which reads one
//! `next()` result as `(false, _)` where the bridge read it as the
//! `IteratorReturnResult<T>` arm, and otherwise through
//! `IteratorYieldResult<T>` as `(true, value)`, the form a
//! `while (let (true, x) = it.step())` loop takes.
//!
//! A lib's bindings carry the runtime: the `err` tag class, those of the
//! lib's own `throws` enums, and the tw loop. The bindings over a lib
//! import them from the lib's, so a module has one class per tag and one
//! loop.
//!
//! A struct (IR.md §4) is the tuple of its fields wherever it is named:
//! it lays out as that tuple, so a parameter, a result, an element and a
//! payload of one are a Zena tuple, in the order its fields are declared,
//! and nothing is declared for it. The compiler spells a tuple by its
//! elements where the IR spells a struct by its path, so a member with a
//! struct in a type argument or in a future's value is skipped.
//!
//! What the IR states `@deprecated` says so in its doc comment, as the
//! `@deprecated` tag Zena's doc comments take, with its note: a class,
//! an enum and its arms, a function and a member, a property by its
//! getter's, a constant. A setter has no doc comment, and an alias, a
//! namespace and a module block no declaration. `@feature` is not read:
//! every declaration is bound, whatever its features.
//!
//! What has no Zena form yet is left out with a `// skipped` line and
//! listed in [`Output::skipped`]: type parameters anywhere but whole
//! positions, host type arguments and generic callbacks' whole positions.
//!
//! So is a method Zena's checker doesn't take as the class's bases and
//! the classes beside it declare theirs, or types as another class's
//! (`overloads`). That is read off the bindings as they are written, so
//! they are written again without each such method. Zena's rule is one
//! cause, and two bugs of its checker are the others: a method left out
//! for a bug says so in its reason.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;

use ts_gen_abi::ir::*;
use ts_gen_abi::key::{as_type, location, Constant, Declared, Keyed, Owner, Role};
use ts_gen_abi::layout::{
    ArmLayout, EnumLayout, Flow, FnLayout, Host, Kind, Layouts, Lend, Origin, Pos, Repr,
    ScalarNull, Shape, Storage, ValType,
};
use ts_gen_abi::naming::Slot;
use ts_gen_abi::profile::{Profile, StrCarrier};
use ts_gen_abi::resolve::{Context, Location, TypeDecl};

mod overloads;

/// The profile the bindings are generated for: every category GC, with
/// strings on the host carrier, which is what a Zena `String` is on `-t js`,
/// and a box's none `ref.null`, Zena's `null`.
pub fn profile() -> Profile {
    Profile {
        str: StrCarrier::Host,
        ..Profile::all_gc()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Export a `__probe_<n>` function calling each non-generic import, so
    /// a compiled module keeps every import for inspection.
    pub probe: bool,
    /// Write an entry module ([`Output::entry`]) exporting the IR's exports
    /// under their keys, each calling the app module's implementation.
    pub entry: Option<Entry>,
}

/// The modules an entry module imports, as Zena import specifiers.
#[derive(Clone, Debug)]
pub struct Entry {
    pub bindings: String,
    pub app: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub key: String,
    pub reason: String,
}

pub struct Output {
    pub zena: String,
    /// With [`Options::entry`]: the module to compile, whose exports are
    /// the IR's exports.
    pub entry: Option<String>,
    pub skipped: Vec<Skipped>,
}

/// The tw loop over Zena's async runtime (IR.md §16), for bindings with
/// futures.
const ASYNC_RUNTIME: &str = r#"import { Future, Completer, drainMicrotasks } from 'zena:async';

@external("tw:future", "state", "tw")
declare function __tw_future_state(future: externref): i32;

@external("tw:future", "get<{T}>", "tw, throws:err")
declare function __tw_future_get<T>(future: externref): inline (i32, T);

@external("tw:future", "get<Any?>", "tw, throws:err")
declare function __tw_future_get_any(future: externref): inline (i32, externref | null);

@external("tw:future", "get<Any!>", "tw, throws:err")
declare function __tw_future_get_null(future: externref): inline (i32, externref | null);

@external("tw:future", "get<{T}!>", "tw, throws:err")
declare function __tw_future_get_null_ref<V, T>(future: externref): inline (i32, V);

@external("tw:future", "error<err>", "tw")
declare function __tw_future_error(future: externref): inline (i32, String);

@external("tw:future", "add_listener", "tw")
declare function __tw_future_add_listener(future: externref, waker: i32): void;

@external("tw:future", "remove_listener", "tw")
declare function __tw_future_remove_listener(future: externref, waker: i32): void;

@external("tw:future", "cancel", "tw")
declare function __tw_future_cancel(future: externref): void;

@external("tw:future", "new", "tw")
declare function __tw_future_new(): inline (externref, externref);

@external("tw:future", "resolve<{T}>", "tw")
declare function __tw_future_resolve<T>(resolver: externref, value: T): void;

@external("tw:future", "resolve<{T}!>", "tw")
declare function __tw_future_resolve_null<V, T>(resolver: externref, value: V): void;

@external("tw:future", "reject<err>", "tw")
declare function __tw_future_reject(resolver: externref, arm: i32, message: String): void;

@external("tw:loop", "work_available", "tw")
declare function __tw_work_available(loop: i32): void;

// The bindings run one tw loop, Zena's microtask queue: a JS future
// settling wakes its awaiter, whose completion asks the bridge for a
// tick, which drains the queue.
interface __TwPoll {
  poll(): void;
}

let __tw_polls = new HashMap<i32, __TwPoll>();
var __tw_next_waker = 1;

class __TwAwait<T> implements __TwPoll {
  future: externref;
  waker: i32;
  completer: Completer<T>;
  get: (future: externref, completer: Completer<T>) => boolean;
  fail: (future: externref) => Error;

  new(future: externref, waker: i32,
      get: (future: externref, completer: Completer<T>) => boolean,
      fail: (future: externref) => Error)
      : future = future, waker = waker, completer = new Completer<T>(), get = get,
        fail = fail {}

  poll(): void {
    while (true) {
      // The value is validated as it's read: one that isn't a `T` throws
      // the error a rejection of that kind fails with.
      try {
        let get = this.get;
        if (get(this.future, this.completer)) {
          break;
        }
      } catch (e) {
        this.completer.fail(e);
        break;
      }
      let state = __tw_future_state(this.future);
      if (state == 0) {
        __tw_future_add_listener(this.future, this.waker);
        __tw_polls[this.waker] = this;
        return;
      }
      if (state == 2) {
        let fail = this.fail;
        this.completer.fail(fail(this.future));
        break;
      }
    }
    __tw_work_available(1);
  }
}

/** A JS future as a Zena future: `get` completes the completer with its
 * value, if it has one yet, and `fail` maps its rejection to the error it
 * fails with. Cancelling its awaiter requests the JS future's
 * cancellation, and stops reading it: it still settles as its promise
 * does. */
export async function __tw_await_with<T>(
    future: externref, get: (future: externref, completer: Completer<T>) => boolean,
    fail: (future: externref) => Error): Future<T> {
  let waker = __tw_next_waker;
  __tw_next_waker += 1;
  let a = new __TwAwait<T>(future, waker, get, fail);
  a.poll();
  try {
    return await a.completer.future;
  } cancel {
    __tw_polls.delete(waker);
    __tw_future_remove_listener(future, waker);
    __tw_future_cancel(future);
  }
}

function __tw_err_get<T>(future: externref, completer: Completer<T>): boolean {
  let (present, value) = __tw_future_get<T>(future);
  if (present == 0) {
    return false;
  }
  completer.complete(value);
  return true;
}

// A `future<T?>`'s none is read as an `Any?`'s, then its value as a `T`.
function __tw_err_get_option<T>(future: externref, completer: Completer<Option<T>>): boolean {
  let (present, any) = __tw_future_get_any(future);
  if (present == 0) {
    return false;
  }
  if (any == null) {
    completer.complete(none);
  } else {
    let (_, value) = __tw_future_get<T>(future);
    completer.complete(some<T>(value));
  }
  return true;
}

// A `future<T!>`'s none is an `Any!`'s: `undefined` is read as a `T`.
function __tw_err_get_null<T>(future: externref, completer: Completer<Option<T>>): boolean {
  let (present, any) = __tw_future_get_null(future);
  if (present == 0) {
    return false;
  }
  if (any == null) {
    completer.complete(none);
  } else {
    let (_, value) = __tw_future_get<T>(future);
    completer.complete(some<T>(value));
  }
  return true;
}

// A reference's `T!` is laid out in `get`'s result as its Zena type `V`.
function __tw_err_get_null_ref<V, T>(future: externref, completer: Completer<V>): boolean {
  let (present, value) = __tw_future_get_null_ref<V, T>(future);
  if (present == 0) {
    return false;
  }
  completer.complete(value);
  return true;
}

export function __tw_err_fail(future: externref): Error {
  let (arm, message) = __tw_future_error(future);
  return new ErrException(arm as ErrArm, message);
}

export function __tw_await<T>(future: externref): Future<T> {
  return __tw_await_with<T>(
      future, (f: externref, c: Completer<T>): boolean => __tw_err_get<T>(f, c), __tw_err_fail);
}

/** `__tw_await` for a `future<T?>`. Zena lays an `Option<T>` out as the
 * IR's `T?` only as a whole parameter or result, not inside the
 * `(i32, T)` of `get<T?>`, so the none is read apart from the value. */
export function __tw_await_option<T>(future: externref): Future<Option<T>> {
  return __tw_await_with<Option<T>>(
      future, (f: externref, c: Completer<Option<T>>): boolean => __tw_err_get_option<T>(f, c),
      __tw_err_fail);
}

/** `__tw_await_option` for a `future<T!>`. */
export function __tw_await_null<T>(future: externref): Future<Option<T>> {
  return __tw_await_with<Option<T>>(
      future, (f: externref, c: Completer<Option<T>>): boolean => __tw_err_get_null<T>(f, c),
      __tw_err_fail);
}

/** `__tw_await` for a `future<T!>` of a reference, a `V` to Zena. `V`
 * spells `T?`, as every Zena type with a none does, so the operation is
 * named at `T`, with its `!` written out. */
export function __tw_await_null_ref<V, T>(future: externref): Future<V> {
  return __tw_await_with<V>(
      future, (f: externref, c: Completer<V>): boolean => __tw_err_get_null_ref<V, T>(f, c),
      __tw_err_fail);
}

async function __tw_settle<T>(
    resolver: externref, future: Future<T>,
    reject: (resolver: externref, e: Error) => void): Future<void> {
  try {
    __tw_future_resolve<T>(resolver, await future);
  } catch (e) {
    reject(resolver, e);
  }
}

function __tw_err_reject(resolver: externref, e: Error): void {
  if (e is ErrException) {
    __tw_future_reject(resolver, e.arm as i32, e.message);
  } else {
    __tw_future_reject(resolver, -1, e.message);
  }
}

/** A Zena future as a JS future, `reject` rejecting it with the error
 * the Zena future fails with. */
export function __tw_promise_with<T>(
    future: Future<T>, reject: (resolver: externref, e: Error) => void): externref {
  let (promise, resolver) = __tw_future_new();
  __tw_settle<T>(resolver, future, reject);
  __tw_work_available(1);
  return promise;
}

export function __tw_promise<T>(future: Future<T>): externref {
  return __tw_promise_with<T>(future, __tw_err_reject);
}

async function __tw_settle_null<V, T>(
    resolver: externref, future: Future<V>,
    reject: (resolver: externref, e: Error) => void): Future<void> {
  try {
    __tw_future_resolve_null<V, T>(resolver, await future);
  } catch (e) {
    reject(resolver, e);
  }
}

/** `__tw_promise_with` for a `future<T!>`, a `Future<V>` to Zena: its none
 * resolves the JS future with `null`. */
export function __tw_promise_null_with<V, T>(
    future: Future<V>, reject: (resolver: externref, e: Error) => void): externref {
  let (promise, resolver) = __tw_future_new();
  __tw_settle_null<V, T>(resolver, future, reject);
  __tw_work_available(1);
  return promise;
}

export function __tw_promise_null<V, T>(future: Future<V>): externref {
  return __tw_promise_null_with<V, T>(future, __tw_err_reject);
}

// A `future<Any>` crosses at `externref`, which spells `Any`, and its
// value is an `externref | null` to Zena: `Any` holds `null`.
export async function __tw_any_in(future: Future<externref>): Future<externref | null> {
  return await future;
}

export async function __tw_any_out(future: Future<externref | null>): Future<externref> {
  return (await future) as externref;
}

// A wake is a hint: its awaiter may be gone, and `poll` reads the future
// again.
@export("tw:future/wake")
export function __tw_wake(waker: i32): void {
  if (let (true, p) = __tw_polls.get(waker)) {
    __tw_polls.delete(waker);
    p.poll();
  }
}

@export("tw:loop/tick")
export function __tw_tick(loop: i32, max: i32): i32 {
  drainMicrotasks();
  return 0;
}

@export("tw:loop/next_sleep")
export function __tw_next_sleep(loop: i32): i64 {
  return (-9223372036854775808 as i64);
}
"#;

/// What the bindings over a lib import from its bindings: the `err` tag
/// class and the tw loop's functions. A module has one of each: the tag
/// has one class, and the bridge calls one loop.
const RUNTIME: &[&str] = &[
    "ErrException",
    "ErrArm",
    "__tw_await",
    "__tw_await_option",
    "__tw_await_null",
    "__tw_await_null_ref",
    "__tw_await_with",
    "__tw_err_fail",
    "__tw_promise",
    "__tw_promise_null",
    "__tw_promise_with",
    "__tw_promise_null_with",
    "__tw_any_in",
    "__tw_any_out",
    "__tw_entered",
];

/// Names the generated code relies on, which IR declarations can't take.
const RESERVED: &[&str] = &[
    "String",
    "FixedArray",
    "Option",
    "Some",
    "None",
    "some",
    "none",
    "Error",
    "Future",
    "Completer",
    "drainMicrotasks",
    "ErrException",
    "ErrArm",
];

/// Zena's keywords (docs/language-reference.md).
const KEYWORDS: &[&str] = &[
    "abstract",
    "as",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "continue",
    "declare",
    "decorator",
    "distinct",
    "else",
    "enum",
    "export",
    "extends",
    "extension",
    "false",
    "final",
    "finally",
    "for",
    "from",
    "function",
    "gen",
    "if",
    "implements",
    "import",
    "in",
    "inline",
    "interface",
    "is",
    "let",
    "match",
    "mixin",
    "new",
    "null",
    "on",
    "opaque",
    "operator",
    "ref",
    "return",
    "sealed",
    "static",
    "super",
    "symbol",
    "this",
    "throw",
    "true",
    "try",
    "type",
    "using",
    "var",
    "while",
    "with",
    "yield",
];

/// A lib IR the generated IR resolves against (`with`, §5), and the Zena
/// module its own bindings are, which the generated bindings import its
/// declarations from.
pub struct Lib<'a> {
    pub ir: &'a Ir,
    pub module: String,
}

pub fn generate(ir: &Ir, opts: &Options) -> anyhow::Result<Output> {
    generate_with(ir, &[], opts)
}

/// [`generate`] for an IR with libs, in its `with` order.
pub fn generate_with(ir: &Ir, libs: &[Lib<'_>], opts: &Options) -> anyhow::Result<Output> {
    Ok(declared(ir, libs, opts)?.0)
}

/// The bindings and the classes they declare. They are written again
/// without each method Zena doesn't take of what was written, and with
/// the enum of each member an arm overload of which it can't bind, until
/// neither is left.
fn declared(
    ir: &Ir,
    libs: &[Lib<'_>],
    opts: &Options,
) -> anyhow::Result<(Output, Vec<overloads::Class>)> {
    let mut before = Vec::new();
    for (i, lib) in libs.iter().enumerate() {
        before.extend(declared(lib.ir, &libs[i + 1..], &Options::default())?.1);
    }
    let mut refused = HashMap::new();
    let mut whole = HashSet::new();
    loop {
        let (out, classes, unbound) = pass(ir, libs, opts, &refused, &whole)?;
        let more = overloads::refused(&before, &classes);
        if more.is_empty() && unbound.is_empty() {
            return Ok((out, classes));
        }
        refused.extend(more);
        whole.extend(unbound);
    }
}

/// The bindings without the methods `refused` lists, by class and key,
/// and with the members `whole` lists taking their enums whole. Also
/// returns the members left to arm overloads one of which was skipped.
fn pass(
    ir: &Ir,
    libs: &[Lib<'_>],
    opts: &Options,
    refused: &HashMap<(String, String), String>,
    whole: &HashSet<String>,
) -> anyhow::Result<(Output, Vec<overloads::Class>, HashSet<String>)> {
    let profile = profile();
    let irs: Vec<&Ir> = libs.iter().map(|l| l.ir).collect();
    let layouts = Layouts::with_libs(ir, &irs, &profile);
    let mut g = Gen::new(&layouts, opts);
    g.refused = refused.clone();
    g.whole = whole.clone();
    g.lib = ir.lib.is_some();
    g.collect(&ir.items, None, &mut Vec::new());
    g.assign_names();
    g.assign_specs();
    // The last lib resolves against no other, so the runtime is its.
    if let Some(root) = libs.last() {
        for name in RUNTIME {
            g.used.insert(name.to_string());
            g.lib_names
                .insert(name.to_string(), (root.module.clone(), name.to_string()));
        }
        g.runtime = true;
    }
    // A lib's declarations take the names its own bindings give them.
    for (i, lib) in libs.iter().enumerate() {
        let ll = Layouts::with_libs(lib.ir, &irs[i + 1..], &profile);
        let mut lg = Gen::new(&ll, opts);
        lg.lib = true;
        lg.collect(&lib.ir.items, None, &mut Vec::new());
        lg.assign_names();
        lg.assign_specs();
        lg.lib_tags();
        let mut tags: Vec<(String, Tag)> = lg.tags.into_iter().collect();
        tags.sort_by(|a, b| a.0.cmp(&b.0));
        for (path, tag) in tags {
            if g.tags.contains_key(&path) {
                continue;
            }
            let tag = if path == "err" {
                if i + 1 < libs.len() {
                    continue;
                }
                tag
            } else {
                Tag {
                    class: g.lib_name(&lib.module, &tag.class),
                    arm: g.lib_name(&lib.module, &tag.arm),
                    fallback: tag.fallback,
                }
            };
            g.tags.insert(path, tag);
        }
        let mut specs: Vec<(String, Vec<Spec>)> = lg.specs.into_iter().collect();
        specs.sort_by(|a, b| a.0.cmp(&b.0));
        let mut names: Vec<(String, String)> = lg.names.into_iter().collect();
        names.sort();
        for (canonical, name) in names {
            if !g.names.contains_key(&canonical) {
                let local = g.lib_name(&lib.module, &name);
                g.names.insert(canonical, local);
            }
        }
        for (canonical, rows) in specs {
            if g.specs.contains_key(&canonical) {
                continue;
            }
            let rows = rows
                .into_iter()
                .map(|s| Spec {
                    name: g.lib_name(&lib.module, &s.name),
                    arg: s.arg,
                })
                .collect();
            g.specs.insert(canonical, rows);
        }
    }
    g.lib_tags();
    let members = layouts.keys.members();
    // A keyed member reads erased (IR.md §13), under its own key.
    let erased: Vec<Option<Member>> = members
        .iter()
        .map(|k| ts_gen_abi::keyed::erased_member(&layouts.keys.symbols, k.member, &k.cx))
        .collect();
    let members: Vec<Keyed<'_>> = members
        .into_iter()
        .zip(&erased)
        .map(|(k, m)| match m {
            Some(member) => {
                let declared = k
                    .member
                    .tparams
                    .iter()
                    .map(|p| (p.name.clone(), matches!(p.bound, Some(Bound::KeyOf(_)))));
                g.member_keys.insert(k.key.clone(), declared.collect());
                Keyed { member, ..k }
            }
            None => k,
        })
        .collect();
    let constant = |d| match d {
        Declared::Const(c) => Some(c),
        Declared::Call(_) => None,
    };
    g.consts = (layouts.keys.declared().into_iter())
        .filter_map(constant)
        .collect();
    g.enums()?;
    g.held = g.held(&members);
    g.classes(&members)?;
    g.functions(&members)?;
    g.constants();
    g.declare_enums();
    let classes = std::mem::take(&mut g.declared);
    let unbound = std::mem::take(&mut g.unbound);
    Ok((g.finish(), classes, unbound))
}

impl<'a> Gen<'a> {
    fn new(layouts: &'a Layouts<'a>, opts: &'a Options) -> Gen<'a> {
        Gen {
            layouts,
            opts,
            names: HashMap::new(),
            used: RESERVED.iter().map(|s| s.to_string()).collect(),
            decls: Vec::new(),
            externs: String::new(),
            types: String::new(),
            funcs: String::new(),
            helpers: String::new(),
            probes: String::new(),
            helper_done: HashSet::new(),
            parents: HashSet::new(),
            specs: HashMap::new(),
            skipped: Vec::new(),
            raw_count: 0,
            probe_count: 0,
            tmp: 0,
            uses_promise: false,
            skipped_enums: HashSet::new(),
            int_enums: HashSet::new(),
            in_export: false,
            exports: String::new(),
            export_uses: BTreeSet::new(),
            app_uses: BTreeSet::new(),
            generic_trampolines: HashMap::new(),
            lib_names: HashMap::new(),
            lib_used: RefCell::new(BTreeSet::new()),
            arm: None,
            held: HashSet::new(),
            whole: HashSet::new(),
            consts: Vec::new(),
            unbound: HashSet::new(),
            enum_decls: Vec::new(),
            enum_refs: HashSet::new(),
            boxes: HashMap::new(),
            nulls: HashMap::new(),
            iter_result: None,
            lib: false,
            runtime: false,
            member_keys: HashMap::new(),
            tags: HashMap::new(),
            owner: None,
            opaque_boxes: false,
            spelled: false,
            declared: Vec::new(),
            locals: HashMap::new(),
            refused: HashMap::new(),
        }
    }

    /// The local name of a lib's declaration `name`, aliased if one of
    /// ours has it.
    fn lib_name(&mut self, module: &str, name: &str) -> String {
        let local = unique(&mut self.used, name.to_string());
        self.lib_names
            .insert(local.clone(), (module.to_string(), name.to_string()));
        local
    }
}

/// A class, interface or enum, with where it's declared.
struct DeclRef<'a> {
    loc: Location,
    decl: TypeDecl<'a>,
}

struct Gen<'a> {
    layouts: &'a Layouts<'a>,
    opts: &'a Options,
    /// The type parameters a keyed member is declared with, by its key,
    /// each with whether it is a key: its instantiations give a key `str`.
    member_keys: HashMap<String, Vec<(String, bool)>>,
    /// Zena names by canonical location (`key::location`).
    names: HashMap<String, String>,
    used: HashSet<String>,
    decls: Vec<DeclRef<'a>>,
    externs: String,
    types: String,
    funcs: String,
    helpers: String,
    probes: String,
    helper_done: HashSet<String>,
    /// Classes another extends, which take a `__wrap` constructor.
    parents: HashSet<String>,
    /// Per class over a type parameter bounded `in (...)`, by canonical
    /// location, a class per element of the bound. Associated types vary
    /// with the argument, which a generic Zena class can't say, and the
    /// elements are mostly enums, over which a generic Zena class can't
    /// import per instantiation.
    specs: HashMap<String, Vec<Spec>>,
    skipped: Vec<Skipped>,
    raw_count: usize,
    probe_count: usize,
    tmp: usize,
    uses_promise: bool,
    /// Generating an entry module export, where the app's classes are in
    /// scope.
    in_export: bool,
    /// Enums left out, by canonical location: what names one is left out too.
    skipped_enums: HashSet<String>,
    /// The Zena `enum`s, by name, which Zena's overloads can't tell apart.
    int_enums: HashSet<String>,
    /// The IR's enum declarations and its `type interface`s, which
    /// [`Gen::types`] takes at their offsets once the bindings are written
    /// ([`Gen::declare_enums`]).
    enum_decls: Vec<EnumDecl>,
    /// The IR's payload enums and classes the bindings name, by canonical
    /// location.
    enum_refs: HashSet<String>,
    /// The entry module's export wrappers, and the names it imports from
    /// the bindings and the app.
    exports: String,
    export_uses: BTreeSet<String>,
    app_uses: BTreeSet<String>,
    /// Generic callbacks' trampolines, by templated key.
    generic_trampolines: HashMap<String, GenericTrampoline>,
    /// Lib declarations by local name: their module and name there.
    lib_names: HashMap<String, (String, String)>,
    /// The lib declarations named, which the bindings import.
    lib_used: RefCell<BTreeSet<String>>,
    /// The arm variant (IR.md §7) being emitted: its key and parameter
    /// types.
    arm: Option<Arm>,
    /// The enums the program can hold a value of ([`Gen::held`]), by
    /// [`EnumLayout::id`].
    held: HashSet<String>,
    /// Members that take their enums whole, by key: an arm overload of
    /// theirs was skipped ([`Gen::unbound`]).
    whole: HashSet<String>,
    /// The IR's constants, which are no members with a key.
    consts: Vec<Constant<'a>>,
    /// Members left to their arm overloads, by key, one of which was
    /// skipped: the arm is reached only through the enum.
    unbound: HashSet<String>,
    /// Box handle classes, by the box's canonical spelling.
    boxes: HashMap<String, String>,
    /// The classes of `T!` and `Str?` type arguments
    /// ([`Gen::empty_class`]), by their spelling and the Zena type under
    /// it.
    nulls: HashMap<(String, String), String>,
    /// The class of a JS iterator's results, where the IR declares the
    /// iterator protocol ([`Gen::iterator_protocol`]), and the arm of
    /// `next()`'s enum that is done.
    iter_result: Option<(String, usize)>,
    /// The IR is a lib: its bindings carry the runtime and the tag classes
    /// of its `throws` enums, for the bindings over it.
    lib: bool,
    /// The runtime is a lib's, imported ([`RUNTIME`]).
    runtime: bool,
    /// The tag classes of `throws` enums, by canonical spelling.
    tags: HashMap<String, Tag>,
    /// The class whose members are being generated, by canonical location.
    owner: Option<String>,
    /// Inside the type arguments of a reference to [`Gen::owner`], where a
    /// box over type parameters isn't typed ([`Gen::host_ref`]).
    opaque_boxes: bool,
    /// Inside a type the compiler spells into an import's name, where a
    /// bare `Any` stays `externref`: `externref | null` spells `Any?`.
    spelled: bool,
    /// The classes written, with their methods, as [`overloads`] reads
    /// them.
    declared: Vec<overloads::Class>,
    /// The canonical location of each declaration, by its Zena name.
    locals: HashMap<String, String>,
    /// The methods to leave out, by their class in [`Gen::declared`] and
    /// key, each with the reason.
    refused: HashMap<(String, String), String>,
}

struct EnumDecl {
    canonical: String,
    text: String,
    at: usize,
    /// For a payload enum or a `type interface`, what its text names: it
    /// is declared only where the bindings name it.
    refs: Option<HashSet<String>>,
}

/// The class a `throws` enum's tag carries, the enum of its arms, and the
/// fallback arm's name there.
#[derive(Clone)]
struct Tag {
    class: String,
    arm: String,
    fallback: String,
}

type Arm = (String, Vec<Type>);

/// A generic callback's trampoline: the function's Zena type, and the
/// statement that instantiates the trampoline where it is passed.
#[derive(Clone)]
struct GenericTrampoline {
    surface: String,
    keep: String,
}

/// A class as an interface it implements.
struct Upcast {
    /// The interface, as a Zena type.
    to: String,
    via: Via,
}

#[derive(PartialEq)]
enum Via {
    /// `this as I`.
    Cast,
    /// `new I<T>.__wrap(this)`.
    Wrap,
    /// Neither: no method is written.
    Unbound,
}

/// A class instantiated at one element of its type parameter's bound.
struct Spec {
    name: String,
    /// The argument as keys spell it.
    arg: String,
}

/// Why a member has no binding.
struct Skip(String);

type R<T> = std::result::Result<T, Skip>;

/// A struct (IR.md §4) is bound as the tuple of its fields, which lays
/// out as it does. The compiler spells that tuple by its elements where
/// the IR spells the struct by its path, so a struct has no binding in a
/// type the compiler spells into an import's name.
const UNSPELLED_STRUCT: &str =
    "a struct in a type argument or a future's value, which Zena spells as a tuple";

fn skip<T>(why: impl Into<String>) -> R<T> {
    Err(Skip(why.into()))
}

fn class_cx(loc: &Location) -> Context<'_> {
    Context {
        module: loc.module.as_deref(),
        namespace: loc.path[..loc.path.len() - 1]
            .iter()
            .map(String::as_str)
            .collect(),
        ..Context::default()
    }
}

/// A Zena identifier for any text: invalid characters become `_`, and a
/// keyword takes a trailing `_`. A name that is a number, as an arm of a
/// number literal has, keeps its sign: `-1` is `_Neg1`.
pub fn ident(s: &str) -> String {
    let number = ts_gen_abi::text::is_number(s);
    let s = match number {
        true => s.replace('-', "Neg"),
        false => s.to_string(),
    };
    let mut out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if number || out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    if KEYWORDS.contains(&out.as_str()) {
        out.push('_');
    }
    out
}

/// The identifier of each arm of an enum, two spelt as one numbered.
fn arm_idents(arms: &[ArmLayout]) -> Vec<String> {
    let mut used = HashSet::new();
    let name = |a: &ArmLayout| unique(&mut used, ident(&a.name));
    arms.iter().map(name).collect()
}

fn unique(used: &mut HashSet<String>, base: String) -> String {
    if used.insert(base.clone()) {
        return base;
    }
    (2..)
        .map(|n| format!("{base}{n}"))
        .find(|n| used.insert(n.clone()))
        .unwrap()
}

/// The Zena type of a scalar on the wire and in the surface API.
fn scalar(s: Scalar) -> &'static str {
    match s {
        Scalar::Bool => "boolean",
        Scalar::I8 => "i8",
        Scalar::U8 => "u8",
        Scalar::I16 => "i16",
        Scalar::U16 => "u16",
        Scalar::I32 => "i32",
        Scalar::U32 => "u32",
        Scalar::I53 | Scalar::I64 => "i64",
        Scalar::U53 | Scalar::U64 => "u64",
        Scalar::F16 | Scalar::F32 => "f32",
        Scalar::F64 => "f64",
    }
}

/// A `T[]` element: the storage `abi::layout` gives it.
fn vec_elem(s: Scalar) -> &'static str {
    match s {
        Scalar::F16 => "u16",
        s => scalar(s),
    }
}

/// An enum of unit arms over an `i32`, which a Zena enum is.
fn i32_enum(layout: &EnumLayout) -> bool {
    match layout.shape {
        Shape::Index => true,
        Shape::Carrier(s) => matches!(layout::carrier_of(s), ValType::I32) && s != Scalar::Bool,
        Shape::Payload { .. } => false,
    }
}

/// The zero of a scalar's Zena type, for an absent value's slot.
fn zero(s: Scalar) -> &'static str {
    match s {
        Scalar::Bool => "false",
        Scalar::I53 | Scalar::I64 => "(0 as i64)",
        Scalar::U53 | Scalar::U64 => "(0 as u64)",
        Scalar::F16 | Scalar::F32 => "(0.0 as f32)",
        Scalar::F64 => "0.0",
        Scalar::U32 => "(0 as u32)",
        Scalar::I8 => "(0 as i8)",
        Scalar::U8 => "(0 as u8)",
        Scalar::I16 => "(0 as i16)",
        Scalar::U16 => "(0 as u16)",
        Scalar::I32 => "0",
    }
}

/// The Zena type of a wire value standing alone: an enum slot.
fn wire_type(v: &ValType) -> R<String> {
    Ok(match v {
        ValType::I32 => "i32".into(),
        ValType::I64 => "i64".into(),
        ValType::F32 => "f32".into(),
        ValType::F64 => "f64".into(),
        ValType::Ref(r) => {
            use ts_gen_abi::layout::{Def, Heap};
            let base = match &r.heap {
                Heap::Extern => "externref".to_string(),
                Heap::Any => "anyref".to_string(),
                Heap::Def(d) => match &**d {
                    Def::Array(Storage::I8) => "array<var u8>".into(),
                    Def::Array(Storage::I16) => "array<var u16>".into(),
                    Def::Array(Storage::Val(v)) => format!("array<var {}>", wire_type(v)?),
                    Def::Struct(_) => return skip("a tuple slot"),
                },
            };
            nullable_ty(base, r.nullable)
        }
    })
}

/// The literal for an absent value in a slot of wire type `v`.
fn slot_zero(v: &ValType) -> &'static str {
    match v {
        ValType::I32 => "0",
        ValType::I64 => "(0 as i64)",
        ValType::F32 => "(0.0 as f32)",
        ValType::F64 => "0.0",
        ValType::Ref(_) => "null",
    }
}

/// How a member's wrapper reaches its import.
struct Call {
    /// The wrapper's own parameters.
    params: Vec<(String, String)>,
    /// The import's parameters, by wire value.
    raw_params: Vec<String>,
    /// Statements before the call.
    pre: Vec<String>,
    args: Vec<String>,
    raw_results: Vec<String>,
    /// The wrapper's result type and the expression over the import's
    /// results (`$r0`, `$r1`, …).
    result: String,
    decode: String,
}

impl<'a> Gen<'a> {
    fn collect(&mut self, items: &'a [Decl], module: Option<&str>, ns: &mut Vec<String>) {
        for d in items {
            match d {
                Decl::Namespace(n) => {
                    ns.push(n.name.clone());
                    self.collect(&n.items, module, ns);
                    ns.pop();
                }
                Decl::Module(m) => self.collect(&m.items, Some(&m.spec), &mut Vec::new()),
                Decl::Class(c) => self.push_decl(module, ns, &c.name, TypeDecl::Class(c)),
                Decl::Enum(e) => self.push_decl(module, ns, &e.name, TypeDecl::Enum(e)),
                // A struct is the tuple of its fields wherever it is named,
                // and declares nothing.
                Decl::Member(_) | Decl::Alias(_) | Decl::Struct(_) => {}
            }
        }
    }

    fn push_decl(&mut self, module: Option<&str>, ns: &[String], name: &str, decl: TypeDecl<'a>) {
        let mut path = ns.to_vec();
        path.push(name.into());
        self.decls.push(DeclRef {
            loc: Location {
                module: module.map(Into::into),
                path,
            },
            decl,
        });
    }

    /// Globals first, so a module declaration only takes its specifier as
    /// a prefix when a global holds its name. A type argument spells as
    /// its Zena name in a templated import, so only a global declaration
    /// outside namespaces keeps the spelling the IR gives it (see the
    /// README).
    fn assign_names(&mut self) {
        for global in [true, false] {
            for d in &self.decls {
                if d.loc.module.is_none() != global {
                    continue;
                }
                let base = ident(&d.loc.path.join("_"));
                let base = match &d.loc.module {
                    Some(spec) if self.used.contains(&base) => {
                        format!("{}_{base}", ident(spec))
                    }
                    _ => base,
                };
                let name = unique(&mut self.used, base);
                self.names.insert(location(&d.loc), name);
            }
        }
    }

    fn assign_specs(&mut self) {
        for i in 0..self.decls.len() {
            let TypeDecl::Class(c) = self.decls[i].decl else {
                continue;
            };
            let [TypeParam {
                bound: Some(Bound::In(rows)),
                ..
            }] = c.tparams.as_slice()
            else {
                continue;
            };
            if c.export {
                continue;
            }
            let canonical = location(&self.decls[i].loc);
            let base = self.names[&canonical].clone();
            let loc = self.decls[i].loc.clone();
            let cx = class_cx(&loc);
            let args: Vec<String> = rows.iter().map(|row| self.spelling(row, &cx)).collect();
            let specs = args
                .into_iter()
                .map(|arg| {
                    let name = unique(&mut self.used, ident(&format!("{base}{arg}")));
                    Spec { name, arg }
                })
                .collect();
            self.specs.insert(canonical, specs);
        }
    }

    /// `t` as keys spell a type argument.
    fn spelling(&self, t: &Type, cx: &Context<'_>) -> String {
        match t {
            Type::Named(r) if r.args.is_empty() => {
                match self.layouts.keys.symbols.resolve_decl(&r.path, cx) {
                    Some((loc, _)) => as_type(location(&loc)),
                    None => ts_gen_abi::text::print_type(t),
                }
            }
            t => ts_gen_abi::text::print_type(t),
        }
    }

    /// The class instantiating the class at `canonical` with `args`, where
    /// its bound makes it one.
    fn spec_of(&self, canonical: &str, args: &[Type], cx: &Context<'_>) -> Option<String> {
        let specs = self.specs.get(canonical)?;
        let [arg] = args else { return None };
        let arg = self.spelling(arg, cx);
        let name = specs
            .iter()
            .find(|s| s.arg == arg)
            .map(|s| s.name.clone())?;
        self.note_lib(&name);
        Some(name)
    }

    fn name_of(&self, canonical: &str) -> R<String> {
        match self.names.get(canonical) {
            Some(n) => {
                self.note_lib(n);
                Ok(n.clone())
            }
            None => skip(format!("`{canonical}` has no Zena declaration")),
        }
    }

    /// A class's Zena name where the bindings name it, which declares a
    /// `type interface`.
    fn class_name(&mut self, canonical: &str) -> R<String> {
        self.enum_refs.insert(canonical.to_string());
        self.name_of(canonical)
    }

    fn note_lib(&self, name: &str) {
        if self.lib_names.contains_key(name) {
            self.lib_used.borrow_mut().insert(name.to_string());
        }
    }

    /// `import { … } from "<lib>";` for the lib declarations in `names`.
    fn lib_imports<'n>(&self, names: impl Iterator<Item = &'n String>) -> String {
        let mut by_module: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for local in names {
            if let Some((module, name)) = self.lib_names.get(local) {
                by_module.entry(module).or_default().push(if name == local {
                    local.clone()
                } else {
                    format!("{name} as {local}")
                });
            }
        }
        by_module
            .into_iter()
            .map(|(m, names)| {
                format!(
                    "import {{ {} }} from {};\n",
                    names.join(", "),
                    zena_string(m)
                )
            })
            .collect()
    }

    fn fresh(&mut self) -> String {
        self.tmp += 1;
        format!("t{}", self.tmp)
    }

    fn finish(mut self) -> Output {
        // The tw loop is the bindings' own unless a lib's is imported.
        let own = !self.runtime && (self.lib || self.uses_promise);
        if own {
            if let Ok(err) = self.layouts.enum_of(
                &ts_gen_abi::ir::Path::err(),
                &Context::default(),
                Flow::ToLang,
            ) {
                let _ = self.tag_class(&err);
            }
        }
        let trampolines = self.helper_done.iter().any(|h| h.starts_with("tramp "));
        if self.runtime {
            let text = [&self.types, &self.externs, &self.helpers, &self.funcs];
            for w in text
                .iter()
                .flat_map(|t| t.split(|c: char| !(c.is_alphanumeric() || c == '_')))
            {
                if w.starts_with("__tw_") {
                    self.note_lib(w);
                }
            }
        }
        let mut out = String::new();
        out.push_str("// Generated by zena-bindgen from the ts-gen IR. Do not edit.\n");
        out.push_str("// Compile with `zena build -t js` and link against the tw bridge.\n\n");
        out.push_str("import { Option, Some, None, none, some } from 'zena:core';\n");
        out.push_str(&self.lib_imports(self.lib_used.borrow().iter()));
        if self.runtime && self.uses_promise {
            // A future's own error enum completes it through functions of
            // these bindings.
            let names = if self.helpers.contains("Completer<") {
                "Future, Completer"
            } else {
                "Future"
            };
            let _ = writeln!(out, "import {{ {names} }} from 'zena:async';");
        }
        out.push('\n');
        if own {
            out.push_str(ASYNC_RUNTIME);
            out.push('\n');
        }
        // A callback can complete Zena futures outside a tick, so it asks
        // for one.
        if self.lib && own {
            out.push_str(
                "export function __tw_entered(): void {\n  __tw_work_available(1);\n}\n\n",
            );
        } else if trampolines && !self.runtime {
            out.push_str(if own {
                "function __tw_entered(): void {\n  __tw_work_available(1);\n}\n\n"
            } else {
                "function __tw_entered(): void {}\n\n"
            });
        }
        out.push_str(&self.types);
        out.push_str(&self.externs);
        out.push_str(&self.helpers);
        out.push_str(&self.funcs);
        out.push_str(&self.probes);
        let entry = self.opts.entry.as_ref().map(|e| {
            let mut m = String::new();
            m.push_str("// Generated by zena-bindgen from the ts-gen IR. Do not edit.\n");
            m.push_str("// The IR's exports, under their keys, over the app's functions.\n\n");
            if self.exports.contains("Future<") {
                m.push_str("import { Future } from 'zena:async';\n");
            }
            // The exported classes are the app's, and a lib's declarations
            // the lib's.
            let ours =
                |s: &&String| !self.app_uses.contains(*s) && !self.lib_names.contains_key(*s);
            m.push_str(&self.lib_imports(self.export_uses.iter()));
            if self.export_uses.iter().any(|s| ours(&s)) {
                let names: Vec<&str> = self
                    .export_uses
                    .iter()
                    .filter(ours)
                    .map(|s| s.as_str())
                    .collect();
                let _ = writeln!(
                    m,
                    "import {{ {} }} from {};",
                    names.join(", "),
                    zena_string(&e.bindings)
                );
            }
            if !self.app_uses.is_empty() {
                let names: Vec<&str> = self.app_uses.iter().map(|s| s.as_str()).collect();
                let _ = writeln!(
                    m,
                    "import {{ {} }} from {};",
                    names.join(", "),
                    zena_string(&e.app)
                );
            }
            m.push('\n');
            m.push_str(&self.exports);
            m.trim_end().to_string() + "\n"
        });
        Output {
            zena: out.trim_end().to_string() + "\n",
            entry,
            skipped: self.skipped,
        }
    }

    fn export(&mut self, k: &Keyed<'_>) -> R<()> {
        self.in_export = true;
        let r = self.export_with(k);
        self.in_export = false;
        r?;
        if matches!(k.member.kind, MemberKind::New(_)) {
            if let Err(Skip(why)) = self.construct(k) {
                let _ = writeln!(self.funcs, "// skipped tw:new {}: {why}", k.key);
            }
        }
        Ok(())
    }

    /// `new<Class>(...)`: constructs an exported class with an imported
    /// base through JS (`tw:new`), which runs its JS constructor and
    /// re-enters the constructor export, and returns the instance's handle
    /// for the app to cast to its class (§17). The app constructs a
    /// base-less one itself, and the bridge wraps it on crossing. Under
    /// GC the pairing is keyed by the handle, so the wrapper lives as long
    /// as the app keeps the instance.
    fn construct(&mut self, k: &Keyed<'_>) -> R<()> {
        let class = k.class().unwrap();
        let path = Path::new([class.name.as_str()]);
        let Some((loc, _)) = self.layouts.keys.symbols.resolve_decl(&path, &k.cx) else {
            return skip("an unresolved class");
        };
        if !self.layouts.imported_base(&loc) {
            return Ok(());
        }
        let mut import = k.clone();
        import.role = Role::Import(ts_gen_abi::protocol::NEW.into());
        if let Err(e) = self.layouts.construct(k) {
            return skip(e.to_string());
        }
        let call = self.call(&import, &[])?;
        let raw = self.external(&import, &call, false, None);
        let canonical = location(&loc);
        let unbox = format!("__tw_unbox_{}", ident(&canonical));
        if self.used.insert(unbox.clone()) {
            let _ = writeln!(
                self.externs,
                "@external(\"tw:unbox\", {}, \"tw\")\ndeclare function {unbox}(p0: externref): anyref;\n",
                zena_string(&canonical)
            );
        }
        let suffix = k.member.kind.name().map(upper_first).unwrap_or_default();
        let fname = unique(&mut self.used, format!("new{}{suffix}", ident(&class.name)));
        let invoke = format!("{unbox}({raw}({}))", call.args.join(", "));
        let mut body = String::new();
        for p in &call.pre {
            let _ = writeln!(body, "  {p}");
        }
        let _ = writeln!(body, "  return {invoke};");
        let _ = writeln!(
            self.funcs,
            "/** A new `{}` constructed through JS, as its handle. */\nexport function {fname}({}): anyref {{\n{body}}}\n",
            class.name,
            param_list(&call.params)
        );
        Ok(())
    }

    /// An export: an `@export` function in the entry module that decodes
    /// its wire values, calls the app's function named after the member
    /// (a `default` namespace dropped), and encodes the result. An
    /// exported class's members are the app's class of the same name, its
    /// instances their handles; the constructor doesn't see the JS
    /// instance.
    fn export_with(&mut self, k: &Keyed<'_>) -> R<()> {
        if self.opts.entry.is_none() {
            return skip("no entry module (--entry)");
        }
        if !k.member.tparams.is_empty() {
            return skip("a generic export");
        }
        let sig = match self.layouts.member(k, &[]) {
            Ok(s) => s,
            Err(e) => return skip(e.to_string()),
        };
        let mut raw_params = Vec::new();
        let mut args = Vec::new();
        let mut decodes = Vec::new();
        let mut used: HashSet<String> = HashSet::new();
        let class = k.class().map(|c| ident(&c.name));
        if let Some(c) = &class {
            self.app_uses.insert(c.clone());
        }
        for p in &sig.params {
            let i = match p.role {
                Pos::Param(i) => i,
                Pos::This => {
                    raw_params.push("this_: externref".into());
                    continue;
                }
                Pos::Handle => {
                    raw_params.push("handle: anyref".into());
                    decodes.push(format!(
                        "  let self_ = (handle as {});\n",
                        class.as_deref().unwrap_or_default()
                    ));
                    continue;
                }
                _ => return skip(format!("{:?} positions", p.role)),
            };
            let pname = unique(&mut used, ident(&k.member.params[i].name));
            let raw = self.raw(&p.repr)?;
            let raws: Vec<String> = (0..raw.len()).map(|j| format!("{pname}_{j}")).collect();
            for (n, t) in raws.iter().zip(&raw) {
                raw_params.push(format!("{n}: {t}"));
            }
            let surface = self.surface(&p.repr)?;
            decodes.push(format!(
                "  let {pname}: {surface} = {};\n",
                self.decode(&p.repr, &raws)?
            ));
            self.uses_surface(&surface);
            args.push(pname);
        }
        let (app, shown, call) = match &class {
            Some(c) => {
                let on = if k.member.is_static {
                    c.as_str()
                } else {
                    "self_"
                };
                let name = k.member.kind.name().map(ident);
                let call = match (&k.member.kind, name) {
                    (MemberKind::New(_), None) => format!("new {c}({})", args.join(", ")),
                    (MemberKind::New(_), Some(n)) => {
                        format!("new {c}.{n}({})", args.join(", "))
                    }
                    (MemberKind::Get(_), Some(n)) => format!("{on}.{n}"),
                    (MemberKind::Set(_), Some(n)) => format!("{on}.{n} = {}", args.join(", ")),
                    (_, n) => format!("{on}.{}({})", n.unwrap_or_default(), args.join(", ")),
                };
                let name = k.member.kind.name().unwrap_or("new");
                let sep = if k.member.is_static || matches!(k.member.kind, MemberKind::New(_)) {
                    "."
                } else {
                    "#"
                };
                (
                    ident(&format!("{c}_{name}")),
                    format!("{c}{sep}{name}"),
                    call,
                )
            }
            None => {
                let mut path: Vec<String> = k.cx.namespace.iter().map(|s| s.to_string()).collect();
                if path.first().is_some_and(|s| s == "default") {
                    path.remove(0);
                }
                path.push(k.member.kind.name().unwrap_or("new").to_string());
                let app = ident(&path.join("_"));
                self.app_uses.insert(app.clone());
                let call = format!("{app}({})", args.join(", "));
                (app.clone(), app, call)
            }
        };
        let mut body: String = decodes.concat();
        let result = match sig.results.first() {
            None => {
                let _ = writeln!(body, "  {call};");
                "void".to_string()
            }
            Some(r) if matches!(r.repr.kind, Kind::Never) => {
                let _ = writeln!(body, "  {call};");
                "never".to_string()
            }
            Some(r) => {
                let raw = self.raw(&r.repr)?;
                let surface = self.surface(&r.repr)?;
                self.uses_surface(&surface);
                let _ = writeln!(body, "  let result: {surface} = {call};");
                let mut pre = Vec::new();
                let enc = self.encode(&r.repr, "result", &mut pre)?;
                for st in pre {
                    let _ = writeln!(body, "  {st}");
                }
                match &raw[..] {
                    [raw] => {
                        let _ = writeln!(body, "  return {};", enc.join(", "));
                        raw.clone()
                    }
                    _ => {
                        let _ = writeln!(body, "  return ({});", enc.join(", "));
                        format!("inline ({})", raw.join(", "))
                    }
                }
            }
        };
        // The conversions' helpers are the bindings'.
        for w in body.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
            if w.starts_with("__") && (self.used.contains(w) || self.helper_done.contains(w)) {
                self.export_uses.insert(w.to_string());
            }
        }
        let (option, body) = match &sig.throws {
            Some(layout) => {
                let body = self.rethrowing(layout, &body)?;
                let tag = self.tags[&layout.path].clone();
                self.export_uses.insert(tag.class);
                self.export_uses.insert(tag.arm);
                (format!("tw, throws:{}", layout.path), body)
            }
            None => ("tw".to_string(), body),
        };
        let name = unique(&mut self.used, format!("__export_{app}"));
        let _ = writeln!(
            self.exports,
            "@export({}, {})\nexport function {name}({}): {result} {{\n{body}}}\n",
            zena_string(&brace_escape(&k.key)),
            zena_string(&option),
            raw_params.join(", ")
        );
        let _ = writeln!(
            self.funcs,
            "// export {}: the entry module's {name}, over the app's {shown}",
            k.key
        );
        Ok(())
    }

    /// Records the bindings' type names a surface type mentions, for the
    /// entry module's import.
    fn uses_surface(&mut self, surface: &str) {
        for w in surface.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
            if w.is_empty()
                || matches!(
                    w,
                    "String"
                        | "FixedArray"
                        | "boolean"
                        | "null"
                        | "void"
                        | "Option"
                        | "Some"
                        | "None"
                        | "Future"
                )
                || w.chars().next().is_some_and(|c| c.is_lowercase())
            {
                continue;
            }
            self.export_uses.insert(w.to_string());
        }
    }

    fn enums(&mut self) -> anyhow::Result<()> {
        for i in 0..self.decls.len() {
            let d = &self.decls[i];
            let canonical = location(&d.loc);
            let (layout, e) = match d.decl {
                TypeDecl::Class(_) => continue,
                TypeDecl::Enum(e) => {
                    let path = Path::new(d.loc.path.clone());
                    let cx = Context {
                        module: d.loc.module.as_deref(),
                        ..Context::default()
                    };
                    let layout = self.layouts.enum_of(&path, &cx, Flow::ToLang);
                    (layout.or_else(|e| skip(e.to_string())), e)
                }
                TypeDecl::Alias(_) | TypeDecl::Struct(_) => continue,
            };
            let name = self.names[&canonical].clone();
            let payload = matches!(&layout, Ok(l) if matches!(l.shape, Shape::Payload { .. }));
            let written = |g: &Self| [&g.types, &g.helpers, &g.externs, &g.funcs].map(|t| t.len());
            let before = written(self);
            let outer = std::mem::take(&mut self.enum_refs);
            let ty = layout.and_then(|layout| self.enum_type(&name, &layout, e));
            let mut refs = std::mem::replace(&mut self.enum_refs, outer);
            // What the declaration writes beside it, such as a box class,
            // is written whether or not it is, with what it names.
            if written(self) != before {
                self.enum_refs.extend(refs.drain());
            }
            let (text, refs) = match ty {
                Ok(t) => (t, payload.then_some(refs)),
                Err(Skip(why)) => {
                    self.skipped_enums.insert(canonical.clone());
                    (format!("// skipped enum {canonical}: {why}\n\n"), None)
                }
            };
            let at = self.types.len();
            self.enum_decls.push(EnumDecl {
                canonical,
                text,
                at,
                refs,
            });
        }
        Ok(())
    }

    /// Declares the IR's enums, at their place: a payload enum only where
    /// the bindings name it, so one taken by its arms alone has no sealed
    /// class, and a `type interface` as one is. A lib's are all declared,
    /// for the modules over it.
    fn declare_enums(&mut self) {
        let mut todo: Vec<&String> = self.enum_refs.iter().collect();
        let mut named = HashSet::new();
        while let Some(path) = todo.pop() {
            if !named.insert(path) {
                continue;
            }
            let decl = self.enum_decls.iter().find(|d| d.canonical == *path);
            todo.extend(decl.and_then(|d| d.refs.as_ref()).into_iter().flatten());
        }
        let keep = |d: &EnumDecl| self.lib || d.refs.is_none() || named.contains(&d.canonical);
        let kept: Vec<(usize, String)> = self
            .enum_decls
            .iter()
            .filter(|d| keep(d))
            .map(|d| (d.at, d.text.clone()))
            .collect();
        for (at, text) in kept.into_iter().rev() {
            self.types.insert_str(at, &text);
        }
    }

    fn enum_type(&mut self, name: &str, layout: &EnumLayout, e: &Enum) -> R<String> {
        let mut s = String::new();
        if let Some(tag) = deprecated(&e.meta) {
            push_doc(&mut s, "", &tag);
        }
        // An arm of a base is the base's, and deprecated there.
        let arm_doc = |s: &mut String, a: &ArmLayout| {
            let own = e.arms.iter().find(|arm| arm.name == a.name);
            if let Some(tag) = own.and_then(|arm| deprecated(&arm.meta)) {
                push_doc(s, "  ", &tag);
            }
        };
        match &layout.shape {
            Shape::Index => {
                self.int_enums.insert(name.to_string());
                let _ = writeln!(s, "export enum {name} {{");
                for (a, name) in layout.arms.iter().zip(arm_idents(&layout.arms)) {
                    arm_doc(&mut s, a);
                    let _ = writeln!(s, "  {name} = {},", a.index);
                }
                s.push_str("}\n\n");
            }
            Shape::Carrier(c) => {
                if !matches!(layout::carrier_of(*c), ValType::I32) {
                    let _ = writeln!(s, "export distinct type {name} = {};\n", scalar(*c));
                    return Ok(s);
                }
                self.int_enums.insert(name.to_string());
                let _ = writeln!(s, "export enum {name} {{");
                for (a, name) in layout.arms.iter().zip(arm_idents(&layout.arms)) {
                    arm_doc(&mut s, a);
                    let _ = writeln!(s, "  {name} = {},", a.index as i32);
                }
                s.push_str("}\n\n");
            }
            Shape::Payload { .. } => {
                let _ = writeln!(s, "export sealed class {name} {{");
                for a in &layout.arms {
                    let case = self.arm_class(name, a);
                    arm_doc(&mut s, a);
                    if a.payload.is_empty() {
                        let _ = writeln!(s, "  case {case}");
                        continue;
                    }
                    let mut fields = Vec::new();
                    for (i, p) in a.payload.iter().enumerate() {
                        let field = field_name(i, a.payload.len());
                        fields.push(format!("{field}: {}", self.surface(p)?));
                    }
                    let _ = writeln!(s, "  case {case}({})", fields.join(", "));
                }
                s.push_str("}\n\n");
            }
        }
        Ok(s)
    }

    /// The Zena type of an enum's values: its declaration's.
    fn enum_name(&mut self, layout: &EnumLayout) -> R<String> {
        if self.skipped_enums.contains(&layout.path) {
            return skip(format!("`{}` was skipped", layout.path));
        }
        if layout.lib.is_none() {
            self.enum_refs.insert(layout.path.clone());
        }
        self.name_of(&layout.path)
    }

    /// The variant class of an arm: `<Enum><Arm>`, since variants share
    /// the module's namespace.
    fn arm_class(&mut self, enum_name: &str, arm: &ArmLayout) -> String {
        let key = format!("arm:{enum_name}.{}", arm.index);
        if let Some(n) = self.names.get(&key) {
            return n.clone();
        }
        let n = unique(&mut self.used, format!("{enum_name}{}", ident(&arm.name)));
        self.names.insert(key, n.clone());
        n
    }

    fn classes(&mut self, members: &[Keyed<'a>]) -> anyhow::Result<()> {
        self.locals = self
            .names
            .iter()
            .map(|(c, n)| (n.clone(), c.clone()))
            .collect();
        // A bound element with no Zena type, such as a skipped enum, has
        // no class; a class with none is generic.
        let mut specs = std::mem::take(&mut self.specs);
        let mut order: Vec<_> = specs.iter_mut().collect();
        order.sort_by(|a, b| a.0.cmp(b.0));
        for (_, v) in order {
            v.retain(|s| {
                ts_gen_abi::text::parse_type(&s.arg)
                    .is_ok_and(|t| self.generic_surface(&t, &Context::default()).is_ok())
            });
        }
        specs.retain(|_, v| !v.is_empty());
        self.specs = specs;
        let mut parents = Vec::new();
        for i in 0..self.decls.len() {
            let (parent, upcasts) = match self.decls[i].decl {
                TypeDecl::Class(c) if !c.export && !c.type_level => {
                    let loc = self.decls[i].loc.clone();
                    let cx = class_cx(&loc).with_tparams(&c.tparams);
                    let parent = c.extends.first().and_then(|p| self.host_ref(p, &cx).ok());
                    let upcasts = self.upcasts(c, &cx, parent.is_some());
                    (parent, upcasts)
                }
                _ => (None, Vec::new()),
            };
            let wrapped = upcasts.iter().filter(|u| u.via == Via::Wrap);
            for p in parent.iter().chain(wrapped.map(|u| &u.to)) {
                let bare = p.split('<').next().unwrap().to_string();
                self.parents.insert(bare);
            }
            parents.push((parent, upcasts));
        }
        for c in self.specs.keys() {
            self.parents.insert(self.names[c].clone());
        }
        if let Some(result) = self.iterator_protocol() {
            // `step` views `next()`'s result as one.
            self.parents.insert(result.0.clone());
            self.iter_result = Some(result);
        }
        for (i, (parent, upcasts)) in parents.into_iter().enumerate() {
            let TypeDecl::Class(c) = self.decls[i].decl else {
                continue;
            };
            if c.export {
                for k in members {
                    if k.role == Role::Export && k.class().is_some_and(|o| std::ptr::eq(o, c)) {
                        if let Err(Skip(why)) = self.export(k) {
                            let _ = writeln!(self.funcs, "// skipped export {}: {why}", k.key);
                            self.skipped.push(Skipped {
                                key: k.key.clone(),
                                reason: why,
                            });
                        }
                    }
                }
                continue;
            }
            if c.type_level {
                self.type_level(i, c);
                continue;
            }
            self.owner = Some(location(&self.decls[i].loc));
            self.class(i, c, parent, &upcasts, members, None)?;
            let canonical = location(&self.decls[i].loc);
            let specs = self.specs.remove(&canonical).unwrap_or_default();
            for s in &specs {
                self.class(i, c, None, &[], members, Some(s))?;
            }
            self.specs.insert(canonical, specs);
            self.owner = None;
        }
        Ok(())
    }

    /// A `type interface`: no value is one, so it has no member, parent or
    /// `__wrap`. It is the class a type argument names as a map, which the
    /// compiler spells into the imports of that instantiation.
    fn type_level(&mut self, i: usize, c: &'a Class) {
        let loc = self.decls[i].loc.clone();
        let canonical = location(&loc);
        let name = self.names[&canonical].clone();
        let mut text = String::new();
        if let Some(doc) = doc_of(&c.meta) {
            push_doc(&mut text, "", &doc);
        }
        if name != canonical {
            let spelling = as_type(canonical.clone());
            let _ = writeln!(text, "@spelling({})", zena_string(&spelling));
        }
        let outer = std::mem::take(&mut self.enum_refs);
        let tparams = self.class_tparams(c, &loc);
        let refs = std::mem::replace(&mut self.enum_refs, outer);
        let _ = writeln!(
            text,
            "export extension class {name}{tparams} on externref {{\n}}\n"
        );
        let at = self.types.len();
        self.enum_decls.push(EnumDecl {
            canonical,
            text,
            at,
            refs: Some(refs),
        });
    }

    /// The interfaces `c`, written in `cx`, implements, each as the method
    /// that views it as one: Zena's one superclass is the class it
    /// extends. `inherits` is whether it has that superclass, whose own
    /// views it then has and doesn't declare again.
    fn upcasts(&mut self, c: &Class, cx: &Context<'_>, inherits: bool) -> Vec<Upcast> {
        let symbols = &self.layouts.keys.symbols;
        let id = |r: &TypeRef, cx: &Context<'_>| {
            let (loc, _) = symbols.resolve_decl(&r.path, cx)?;
            Some((symbols.lib_of(&r.path, cx), loc))
        };
        let mut seen = HashSet::new();
        let mut at = c
            .extends
            .first()
            .filter(|_| inherits)
            .map(|p| (p, cx.clone()));
        // A valid IR's classes reach a root.
        for _ in 0..64 {
            let Some((p, cx)) = at else { break };
            let (Some((_, TypeDecl::Class(parent))), Some(inside)) = (
                symbols.resolve_decl(&p.path, &cx),
                symbols.inside(&p.path, &cx),
            ) else {
                break;
            };
            let inside = inside.with_class(parent);
            seen.extend(parent.implements.iter().filter_map(|i| id(i, &inside)));
            at = parent.extends.first().map(|p| (p, inside));
        }
        let mut out = Vec::new();
        for i in &c.implements {
            if id(i, cx).is_some_and(|id| !seen.insert(id)) {
                continue;
            }
            let Ok(to) = self.host_ref(i, cx) else {
                continue;
            };
            // Zena takes no cast to a class at type parameters the value
            // doesn't have, so that goes through the interface's `__wrap`,
            // which a lib's bindings don't give it.
            let open = !i.args.is_empty() && !c.tparams.is_empty();
            let via = match symbols.lib_of(&i.path, cx) {
                _ if !open => Via::Cast,
                None => Via::Wrap,
                Some(_) => Via::Unbound,
            };
            out.push(Upcast { to, via });
        }
        out
    }

    /// The JS iterator protocol as std declares it: a global
    /// `Iterator<T>` whose `next()` returns an enum of the result types,
    /// `IteratorYieldResult<T>`, one of them, with a `value`, and
    /// `IteratorReturnResult<T>`, the one that is done. Returns the
    /// yielding class's Zena name and the done arm's index on the wire,
    /// which counts arms from 1.
    fn iterator_protocol(&self) -> Option<(String, usize)> {
        let class = |name: &str| {
            self.decls.iter().find_map(|d| match d.decl {
                TypeDecl::Class(c)
                    if d.loc.module.is_none() && d.loc.path == [name] && c.tparams.len() == 1 =>
                {
                    Some(c)
                }
                _ => None,
            })
        };
        let named = |m: &Member, name: &str| m.kind.name() == Some(name) && !m.is_static;
        let next = class("Iterator")?
            .members
            .iter()
            .find(|m| named(m, "next"))?;
        let rest = next.params.iter().all(|p| matches!(p.ty, Type::Array(_)));
        let result = class("IteratorYieldResult")?;
        let returned = class("IteratorReturnResult")?;
        let symbols = &self.layouts.keys.symbols;
        let cx = Context::default().with_tparams(&class("Iterator")?.tparams);
        let of = |a: &ts_gen_abi::ir::Arm, class: &Class| match &a.payload[..] {
            [Type::Named(r)] => matches!(
                symbols.resolve_decl(&r.path, &cx),
                Some((_, TypeDecl::Class(c))) if std::ptr::eq(c, class)
            ),
            _ => false,
        };
        let arms = match symbols.head(&next.result, &cx) {
            Type::Named(r) => match symbols.resolve_decl(&r.path, &cx) {
                Some((_, TypeDecl::Enum(e))) if e.extends.is_empty() => &e.arms,
                _ => return None,
            },
            _ => return None,
        };
        let yields = arms.iter().any(|a| of(a, result));
        let done = arms.iter().position(|a| of(a, returned))?;
        if !matches!(next.kind, MemberKind::Method(_)) || !yields || !rest {
            return None;
        }
        let getter = |name: &str| {
            result
                .members
                .iter()
                .find(|m| named(m, name) && matches!(m.kind, MemberKind::Get(_)))
        };
        let value = getter("value")?;
        let tparam = Type::named([result.tparams[0].name.as_str()]);
        if value.result != tparam {
            return None;
        }
        Some((self.names.get("IteratorYieldResult").cloned()?, done + 1))
    }

    /// A generic class's type parameters, each with its default where Zena
    /// can spell it, so a mention without arguments instantiates at it.
    fn class_tparams(&mut self, c: &'a Class, loc: &Location) -> String {
        if c.tparams.iter().all(|p| p.default.is_none()) {
            return tparam_list(&c.tparams);
        }
        let cx = class_cx(loc).with_class(c);
        let ps: Vec<String> = c
            .tparams
            .iter()
            .map(|p| {
                let name = ident(&p.name);
                let default = p
                    .default
                    .as_ref()
                    .map(|d| self.with_spelled(true, |g| g.generic_surface(d, &cx)));
                match default {
                    Some(Ok(d)) => format!("{name} = {d}"),
                    _ => name,
                }
            })
            .collect();
        format!("<{}>", ps.join(", "))
    }

    fn class(
        &mut self,
        i: usize,
        c: &'a Class,
        parent: Option<String>,
        upcasts: &[Upcast],
        members: &[Keyed<'a>],
        spec: Option<&Spec>,
    ) -> anyhow::Result<()> {
        let loc = self.decls[i].loc.clone();
        let canonical = location(&loc);
        let base = self.names[&canonical].clone();
        let mut head = String::new();
        if let Some(doc) = doc_of(&c.meta) {
            push_doc(&mut head, "", &doc);
        }
        let (name, tparams, parent, row) = match spec {
            Some(s) => {
                let arg = ts_gen_abi::text::parse_type(&s.arg)
                    .map_err(|e| anyhow::anyhow!("`{}`: {e}", s.arg))?;
                let zarg = self
                    .with_spelled(true, |g| g.generic_surface(&arg, &Context::default()))
                    .map_err(|Skip(why)| anyhow::anyhow!("`{}`: {why}", s.arg))?;
                let spelling = format!("{}<{}>", as_type(canonical.clone()), s.arg);
                let _ = writeln!(head, "@spelling({})", zena_string(&spelling));
                (
                    s.name.clone(),
                    String::new(),
                    Some(format!("{base}<{zarg}>")),
                    vec![arg],
                )
            }
            None => {
                if base != canonical {
                    let spelling = as_type(canonical.clone());
                    let _ = writeln!(head, "@spelling({})", zena_string(&spelling));
                }
                (base, self.class_tparams(c, &loc), parent, Vec::new())
            }
        };
        let specialized = self.specs.contains_key(&canonical);
        let class_tparams: Vec<String> = match spec {
            Some(_) => Vec::new(),
            None => c.tparams.iter().map(|p| ident(&p.name)).collect(),
        };
        let id = match spec {
            Some(_) => name.clone(),
            None => canonical.clone(),
        };
        self.declared.push(overloads::Class {
            id: id.clone(),
            parent: parent
                .as_ref()
                .map(|p| self.overload_ty(p, &class_tparams, &[])),
            tparams: class_tparams.clone(),
            methods: Vec::new(),
        });
        // A subclass's constructors reach the value through its parent's
        // `__wrap`, since `super(...)` calls the parent's constructor.
        let init = if parent.is_some() {
            "super.__wrap"
        } else {
            "super"
        };
        let _ = match &parent {
            Some(p) => writeln!(
                head,
                "export extension class {name}{tparams} extends {p} {{"
            ),
            _ => writeln!(
                head,
                "export extension class {name}{tparams} on externref {{"
            ),
        };
        let mut body = String::new();
        if self.parents.contains(&name) {
            let _ = writeln!(body, "  new __wrap(value: externref) : {init}(value);");
        }
        let own: Vec<&Keyed> = members
            .iter()
            .filter(|k| k.class().is_some_and(|o| std::ptr::eq(o, c)))
            .collect();
        // By staticness and name: a static and an instance accessor can
        // share a name.
        let mut accessors: BTreeMap<(bool, String), Accessor> = BTreeMap::new();
        let mut methods = String::new();
        // Overloads Zena can't tell apart, such as `f64[]` and `arr<f64>`
        // (both `FixedArray<f64>`), take numbered names.
        let mut sigs: HashSet<String> = HashSet::new();
        let reserved: HashSet<String> = own
            .iter()
            .filter_map(|k| match &k.member.kind {
                MemberKind::Method(n) => Some(ident(n)),
                _ => None,
            })
            .collect();
        let own = match spec {
            None => self.with_arms(&own),
            _ => own.into_iter().map(|k| (k, None)).collect(),
        };
        let ctor_names = self.ctor_names(&own);
        // A constant is a static field, which shares the class's namespace
        // with its methods and named constructors. An instantiation reads
        // its class's.
        let mut statics: HashSet<String> = HashSet::new();
        if spec.is_none() {
            let mut taken = reserved.clone();
            taken.extend(ctor_names.values().map(|n| ident(n)));
            let of = |k: &&Constant| matches!(k.owner, Some(Owner::Class(o)) if std::ptr::eq(o, c));
            for k in self.consts.iter().filter(of) {
                let zname = unique(&mut taken, ident(k.name));
                emit_const(&mut body, "  ", "static", &zname, k);
                statics.insert(zname);
            }
        }
        let alone = left_to_arms(&own);
        for (k, arm) in own {
            self.arm = arm;
            if k.role == Role::Export {
                continue;
            }
            // A specialized class's members are its rows': a generic Zena
            // class over an enum can't import per instantiation, since Zena
            // shares the instantiation with the enum's backing type. One
            // with type parameters of its own stays generic in those.
            let own_tparams = !k.member.tparams.is_empty();
            let key = match (spec, &self.arm) {
                (Some(s), _) => instance_key(k, &[s.arg.as_str()]),
                (None, Some((key, _))) => key.clone(),
                (None, None) => k.key.clone(),
            };
            if let Some(why) = self.refused.get(&(id.clone(), key.clone())) {
                let _ = writeln!(body, "  // skipped {key}: {why}");
                self.skipped.push(Skipped {
                    key,
                    reason: why.clone(),
                });
                continue;
            }
            let call = match spec {
                Some(_) if own_tparams => self.generic_call_at(k, c, &row),
                Some(_) => self.call(k, &row),
                None if specialized => continue,
                None if !c.tparams.is_empty() || own_tparams => self.generic_call(k),
                None => self.call(k, &[]),
            };
            let generic = own_tparams || (row.is_empty() && !c.tparams.is_empty());
            let call = match call {
                Ok(call) => call,
                Err(Skip(why)) => {
                    if alone.contains(k.key.as_str()) {
                        self.unbound.insert(k.key.clone());
                    }
                    let _ = writeln!(body, "  // skipped {key}: {why}");
                    self.skipped.push(Skipped { key, reason: why });
                    continue;
                }
            };
            let templated = generic;
            let raw = self.external(k, &call, templated, spec.map(|s| s.arg.as_str()));
            let m = k.member;
            let targs = match (templated, spec) {
                (true, Some(_)) => raw_targs_member(m),
                (true, None) => raw_targs(c, m),
                (false, _) => String::new(),
            };
            let invoke = format!("{raw}{targs}({})", call.args.join(", "));
            let doc = doc_of(&m.meta);
            let doc = doc.as_deref();
            match &m.kind {
                MemberKind::New(_) => {
                    let variant = self.arm.as_ref().map_or(&k.key, |(key, _)| key);
                    let label = match &ctor_names[variant] {
                        n if n == "new" => String::new(),
                        n => format!(" {}", ident(n)),
                    };
                    if !generic {
                        let named = label.trim_start();
                        let ctor = if named.is_empty() {
                            name.clone()
                        } else {
                            format!("{name}.{named}")
                        };
                        let expr = format!("new {ctor}({})", arg_names(&call.params));
                        self.probe(None, &call.params, &name, &expr);
                    }
                    if let Some(d) = doc {
                        push_doc(&mut methods, "  ", d);
                    }
                    let params = param_list(&call.params);
                    let pre: String = call.pre.iter().map(|p| format!(" {p}")).collect();
                    if pre.is_empty() {
                        let _ = writeln!(methods, "  new{label}({params}) : {init}({invoke});");
                    } else {
                        // An initializer list takes one expression, so the
                        // conversions go through a helper.
                        let ctparams: &[TypeParam] = if generic { &c.tparams } else { &[] };
                        let helper = self.ctor_helper(&name, ctparams, &call, &invoke);
                        let names: Vec<&str> =
                            call.params.iter().map(|(n, _)| n.as_str()).collect();
                        let _ = writeln!(
                            methods,
                            "  new{label}({params}) : {init}({helper}{}({}));",
                            tparam_list(ctparams),
                            names.join(", ")
                        );
                    }
                }
                MemberKind::Get(n) | MemberKind::Set(n) => {
                    let entry = accessors.entry((m.is_static, n.clone())).or_default();
                    entry.is_static = m.is_static;
                    let body_text = wrapper_body(&call, &invoke, "    ");
                    if matches!(m.kind, MemberKind::Get(_)) {
                        entry.get = Some((call.result.clone(), body_text, doc.map(Into::into)));
                    } else {
                        let (pn, pt) = call.params.first().cloned().unwrap_or_default();
                        entry.sets.push((pn, pt, body_text, call.params.is_empty()));
                    }
                }
                MemberKind::Method(n) => {
                    let mname = overload_name(
                        &mut sigs,
                        &reserved,
                        &self.int_enums,
                        m.is_static,
                        &ident(n),
                        &call.params,
                    );
                    // A static's are all its own, the class's among them.
                    let own: Vec<String> = match m.is_static {
                        true => c.tparams.iter().chain(&m.tparams),
                        false => [].iter().chain(&m.tparams),
                    }
                    .map(|p| ident(&p.name))
                    .collect();
                    let of_class: &[String] = if m.is_static { &[] } else { &class_tparams };
                    let method = overloads::Method {
                        key,
                        is_static: m.is_static,
                        name: mname.clone(),
                        params: call
                            .params
                            .iter()
                            .map(|(_, t)| self.overload_ty(t, of_class, &own))
                            .collect(),
                        result: self.overload_ty(&call.result, of_class, &own),
                    };
                    self.declared.last_mut().unwrap().methods.push(method);
                    if let Some(d) = doc {
                        push_doc(&mut methods, "  ", d);
                    }
                    if !generic {
                        let (recv, on) = if m.is_static {
                            (None, name.as_str())
                        } else {
                            (Some(name.as_str()), "__self")
                        };
                        let expr = format!("{on}.{mname}({})", arg_names(&call.params));
                        self.probe(recv, &call.params, &call.result, &expr);
                    }
                    let stat = if m.is_static { "static " } else { "" };
                    let mt = if m.is_static {
                        tparam_list(
                            &c.tparams
                                .iter()
                                .chain(&m.tparams)
                                .cloned()
                                .collect::<Vec<_>>(),
                        )
                    } else {
                        tparam_list(&m.tparams)
                    };
                    let _ = writeln!(
                        methods,
                        "  {stat}{mname}{mt}({}): {} {{\n{}  }}",
                        param_list(&call.params),
                        call.result,
                        wrapper_body(&call, &invoke, "    ")
                    );
                    // The enum's arms are objects, so its value is one slot:
                    // the result, whichever arm the bridge read it as.
                    if let (Some((result, done)), "Iterator", "next", [_, _]) = (
                        &self.iter_result,
                        canonical.as_str(),
                        n.as_str(),
                        &call.raw_results[..],
                    ) {
                        let t = ident(&c.tparams[0].name);
                        let mut step = String::new();
                        for (p, ty) in &call.params {
                            let _ = writeln!(step, "    let {p}: {ty} = [];");
                        }
                        for p in &call.pre {
                            let _ = writeln!(step, "    {p}");
                        }
                        let _ = writeln!(
                            methods,
                            "  /** The next value, or `(false, _)` once the iterator is done: `next()` through the iterator protocol. */\n  step(): inline (true, {t}) | inline (false, _) {{\n{step}    let (arm, value) = {invoke};\n    if (arm == {done}) {{\n      return (false, _);\n    }}\n    let result = new {result}<{t}>.__wrap(value as externref);\n    return (true, result.value);\n  }}"
                        );
                    }
                }
                MemberKind::Const(..) => unreachable!("a constant has no key"),
            }
        }
        self.arm = None;
        let mut taken = reserved.clone();
        taken.extend(accessors.keys().map(|(_, n)| ident(n)));
        for u in upcasts {
            let bare = u.to.split('<').next().unwrap();
            let value = match u.via {
                Via::Cast => format!("this as {}", u.to),
                Via::Wrap => format!("new {}.__wrap(this as externref)", u.to),
                Via::Unbound => {
                    let _ = writeln!(
                        methods,
                        "  // no as{}(): a cast can't name the type arguments of {}, and a lib's class has no __wrap",
                        upper_first(bare),
                        u.to
                    );
                    continue;
                }
            };
            let mname = unique(&mut taken, format!("as{}", upper_first(bare)));
            push_doc(
                &mut methods,
                "  ",
                &format!("This value as the `{bare}` it implements."),
            );
            let _ = writeln!(
                methods,
                "  {mname}(): {} {{\n    return {value};\n  }}",
                u.to
            );
        }
        // Names that are one identifier in Zena (`$_`, `$+`) take numbered ones.
        let mut accessor_names = [HashSet::new(), statics];
        for ((_, n), a) in accessors {
            let is_static = a.is_static;
            let zname = unique(&mut accessor_names[usize::from(is_static)], ident(&n));
            for (params, result, access) in
                emit_accessor(&mut body, &zname, a, &mut sigs, &reserved, &self.int_enums)
            {
                if c.tparams.is_empty() || spec.is_some() {
                    let (recv, on) = if is_static {
                        (None, name.as_str())
                    } else {
                        (Some(name.as_str()), "__self")
                    };
                    self.probe(recv, &params, &result, &format!("{on}{access}"));
                }
            }
        }
        body.push_str(&methods);
        self.types.push_str(&head);
        self.types.push_str(&body);
        self.types.push_str("}\n\n");
        Ok(())
    }

    /// A type of the bindings as [`overloads`] reads it: a declaration by
    /// its canonical location, a class's type parameter by name and a
    /// method's by position.
    fn overload_ty(&self, t: &str, of_class: &[String], of_method: &[String]) -> overloads::Ty {
        overloads::Ty::parse(t, &|name| {
            if let Some(i) = of_method.iter().position(|p| p == name) {
                return Some(overloads::Ty::Param(format!("#{i}")));
            }
            if of_class.iter().any(|p| p == name) {
                return Some(overloads::Ty::Param(name.into()));
            }
            let id = self.locals.get(name)?;
            Some(overloads::Ty::Named(id.clone(), Vec::new()))
        })
    }

    /// Each member, then the arm variants of its enum parameters, which no
    /// member's key, nor an earlier member's variant, already is: two
    /// overloads whose enums share an arm derive it once. A function's
    /// and a method's overload its
    /// name, and a constructor's are named ([`Gen::ctor_names`]). A member
    /// is left to its variants where a parameter's enum needn't be taken
    /// whole ([`Gen::takes_whole`]), and so is each variant taking it
    /// whole.
    fn with_arms<'k>(&self, members: &[&'k Keyed<'a>]) -> Vec<(&'k Keyed<'a>, Option<Arm>)> {
        let keys = &self.layouts.keys;
        let mut out = Vec::new();
        let mut derived: HashSet<String> = HashSet::new();
        for &k in members {
            if !k.member.tparams.is_empty() || k.role == Role::Export {
                out.push((k, None));
                continue;
            }
            let params = &k.member.params;
            let whole: Vec<bool> = params
                .iter()
                .map(|p| {
                    !ts_gen_abi::union::expands(keys, &p.ty, &k.cx)
                        || self.takes_whole(&p.ty, &k.cx)
                })
                .collect();
            let named = |tys: &[Type]| {
                params
                    .iter()
                    .zip(tys)
                    .zip(&whole)
                    .all(|((p, t), whole)| *whole || *t != p.ty)
            };
            let arms: Vec<Arm> = ts_gen_abi::union::variants(keys, k)
                .into_iter()
                .filter(|(key, tys)| !members.iter().any(|m| m.key == *key) && named(tys))
                .filter(|(key, _)| derived.insert(key.clone()))
                .collect();
            if arms.is_empty() || whole.iter().all(|w| *w) || self.whole.contains(&k.key) {
                out.push((k, None));
            }
            out.extend(arms.into_iter().map(|arm| (k, Some(arm))));
        }
        out
    }

    /// The enums the program can hold a value of with an arm it doesn't
    /// name: one read from JS, as a result or a callback's argument, one in
    /// an element or a type argument, a parent's, a type parameter's
    /// default or row, and an arm of one it holds. A parameter with a
    /// variant per arm holds only its arms' enums: the caller names the
    /// arm.
    fn held(&self, members: &[Keyed<'a>]) -> HashSet<String> {
        let keys = &self.layouts.keys;
        let symbols = &keys.symbols;
        let found: RefCell<Vec<std::rc::Rc<EnumLayout>>> = RefCell::default();
        fn reprs(r: &Repr, found: &mut Vec<std::rc::Rc<EnumLayout>>) {
            match &r.kind {
                Kind::Enum { layout, .. } => found.push(layout.clone()),
                Kind::Array { elem, .. } => reprs(elem, found),
                Kind::Tuple { elems, .. } => elems.iter().for_each(|e| reprs(e, found)),
                Kind::Fn { sig, .. } => {
                    sig.params.iter().for_each(|p| reprs(p, found));
                    reprs(&sig.result, found);
                }
                _ => {}
            }
        }
        // A named type is walked as laid out too, which sees through an
        // alias.
        let walk = |t: &Type, cx: &Context<'_>| {
            t.map(&|t| {
                if let Type::Named(_) = t {
                    if let Ok(r) = self.repr(t, cx, Flow::ToLang) {
                        reprs(&r, &mut found.borrow_mut());
                    }
                }
                None
            });
        };
        let tparams = |ps: &[TypeParam], cx: &Context<'_>| {
            for p in ps {
                let bound = match &p.bound {
                    Some(Bound::In(rows)) => rows.iter().collect(),
                    Some(Bound::Subtype(t)) => vec![t],
                    _ => Vec::new(),
                };
                for t in bound.into_iter().chain(&p.default) {
                    walk(t, cx);
                }
            }
        };
        for d in &self.decls {
            let TypeDecl::Class(c) = d.decl else {
                continue;
            };
            let cx = class_cx(&d.loc).with_tparams(&c.tparams);
            tparams(&c.tparams, &cx);
            for p in c.extends.iter().chain(&c.implements) {
                walk(&Type::Named(p.clone()), &cx);
            }
            for (_, t) in c.assoc.iter().flat_map(|a| &a.rows) {
                walk(t, &cx);
            }
        }
        for k in members {
            tparams(&k.member.tparams, &k.cx);
            walk(&k.member.result, &k.cx);
            for p in &k.member.params {
                let import = matches!(k.role, Role::Import(_));
                if !import || !ts_gen_abi::union::expands(keys, &p.ty, &k.cx) {
                    walk(&p.ty, &k.cx);
                    continue;
                }
                let arms = ts_gen_abi::union::with_flat(symbols, &p.ty, &k.cx, |flat| {
                    ts_gen_abi::union::payloads(symbols, flat)
                });
                for a in arms.flatten().into_iter().flatten() {
                    walk(&a, &k.cx);
                }
            }
        }
        let mut held = HashSet::new();
        loop {
            let Some(layout) = found.borrow_mut().pop() else {
                break;
            };
            if !held.insert(layout.id()) {
                continue;
            }
            // A lib's enum is taken whole, and none of its arms is ours.
            let (Origin::Decl(loc), None) = (&layout.origin, layout.lib) else {
                continue;
            };
            let cx = Context {
                module: loc.module.as_deref(),
                ..Context::default()
            };
            let t = Type::Named(TypeRef {
                path: Path::new(loc.path.clone()),
                args: Vec::new(),
            });
            let arms = ts_gen_abi::union::with_flat(symbols, &t, &cx, |flat| {
                ts_gen_abi::union::payloads(symbols, flat)
            });
            for a in arms.flatten().into_iter().flatten() {
                walk(&a, &cx);
            }
        }
        held
    }

    /// Whether a parameter of the enum `t`, which has a variant per arm,
    /// is also taken whole: where the program can hold one
    /// ([`Gen::held`]), where an arm is a literal, which has no variant,
    /// and where a lib declares it, since a module over the lib can read
    /// one that the lib's own members never do.
    fn takes_whole(&self, t: &Type, cx: &Context<'_>) -> bool {
        let Ok(Repr {
            kind: Kind::Enum { layout, .. },
            ..
        }) = self.repr(t, cx, Flow::ToJs)
        else {
            return true;
        };
        self.lib
            || layout.lib.is_some()
            || self.held.contains(&layout.id())
            || layout
                .arms
                .iter()
                .any(|a| a.payload.is_empty() && !a.fallback)
    }

    /// Names for a class's constructors and their arm variants, by key:
    /// Zena has one constructor per name. Of those declared with a name,
    /// or unnamed (`new`), the first takes it, and the others are named
    /// for how they differ from it.
    fn ctor_names(&self, own: &[(&Keyed<'_>, Option<Arm>)]) -> HashMap<String, String> {
        let symbols = &self.layouts.keys.symbols;
        // Each constructor's name, key and slots.
        let mut ctors: Vec<(&str, &str, Vec<Slot>)> = Vec::new();
        for (k, arm) in own {
            let MemberKind::New(name) = &k.member.kind else {
                continue;
            };
            if k.role == Role::Export {
                continue;
            }
            let (key, tys): (&str, Vec<&Type>) = match arm {
                Some((key, tys)) => (key, tys.iter().collect()),
                None => (&k.key, k.member.params.iter().map(|p| &p.ty).collect()),
            };
            let slots = k.member.params.iter().zip(tys);
            let slots = slots.map(|(p, ty)| Slot::Param {
                name: &p.name,
                ty,
                rest: false,
                dictionary: ts_gen_abi::naming::is_dictionary(symbols, ty, &k.cx),
            });
            ctors.push((name.as_deref().unwrap_or("new"), key, slots.collect()));
        }
        let mut bases: Vec<&str> = Vec::new();
        for (base, ..) in &ctors {
            if !bases.contains(base) {
                bases.push(base);
            }
        }
        // A declared name is its constructor's before any variant's.
        bases.sort_by_key(|base| *base == "new");
        let mut used = HashSet::new();
        let mut names = HashMap::new();
        for base in bases {
            let (keys, slots): (Vec<&str>, Vec<Vec<Slot>>) = ctors
                .iter()
                .filter(|(b, ..)| *b == base)
                .map(|(_, key, slots)| (*key, slots.clone()))
                .unzip();
            let variants = ts_gen_abi::naming::variant_names(base, &slots);
            for (key, name) in keys.into_iter().zip(variants) {
                names.insert(key.to_string(), unique(&mut used, name));
            }
        }
        names
    }

    /// A constructor's conversions, as a function its initializer calls.
    fn ctor_helper(
        &mut self,
        class: &str,
        tparams: &[TypeParam],
        call: &Call,
        invoke: &str,
    ) -> String {
        let name = unique(&mut self.used, format!("__{class}_new"));
        let _ = writeln!(
            self.helpers,
            "export function {name}{}({}): externref {{\n{}}}\n",
            tparam_list(tparams),
            param_list(&call.params),
            wrapper_body(call, invoke, "  ")
        );
        name
    }

    /// `Parent<Args>` for a host parent with a Zena declaration.
    fn host_ref(&mut self, r: &TypeRef, cx: &Context<'_>) -> R<String> {
        let Some((loc, TypeDecl::Class(c))) = self.layouts.keys.symbols.resolve_decl(&r.path, cx)
        else {
            return skip("not a class");
        };
        if c.export {
            return skip("an exported class (T6)");
        }
        let canonical = location(&loc);
        let name = self.class_name(&canonical)?;
        if r.args.is_empty() {
            return Ok(name);
        }
        if let Some(s) = self.spec_of(&canonical, &r.args, cx) {
            return Ok(s);
        }
        // A class's own instantiation at a box of its type parameters has
        // no end (`List<T>#pairs(): List<Tuple<T, f64>>`): the box stays
        // the JS value there.
        let own = self.owner.as_deref() == Some(canonical.as_str());
        let outer = self.opaque_boxes;
        self.opaque_boxes |= own;
        let args: R<Vec<String>> = r.args.iter().map(|a| self.targ_surface(a, cx)).collect();
        self.opaque_boxes = outer;
        Ok(format!("{name}<{}>", args?.join(", ")))
    }

    /// A function's overloads take variant names, as its arm variants
    /// don't ([`Gen::functions`]).
    fn fn_names<'k>(&self, members: &'k [Keyed<'_>]) -> HashMap<&'k str, String> {
        let symbols = &self.layouts.keys.symbols;
        let mut groups: Vec<(Vec<&str>, &str, Vec<&Keyed>)> = Vec::new();
        for k in members {
            if k.class().is_some() || k.role == Role::Export {
                continue;
            }
            let ns: Vec<&str> = k.cx.namespace.iter().map(|s| s.as_ref()).collect();
            let name = k.member.kind.name().unwrap_or("new");
            match groups.iter_mut().find(|(n, m, _)| *n == ns && *m == name) {
                Some((_, _, g)) => g.push(k),
                None => groups.push((ns, name, vec![k])),
            }
        }
        let mut names = HashMap::new();
        for (ns, name, group) in groups {
            let slots: Vec<Vec<Slot>> = group
                .iter()
                .map(|k| {
                    k.member
                        .params
                        .iter()
                        .map(|p| Slot::Param {
                            name: &p.name,
                            ty: &p.ty,
                            rest: false,
                            dictionary: ts_gen_abi::naming::is_dictionary(symbols, &p.ty, &k.cx),
                        })
                        .collect()
                })
                .collect();
            let variants = ts_gen_abi::naming::variant_names(name, &slots);
            for (k, v) in group.iter().zip(variants) {
                let mut path: Vec<&str> = ns.clone();
                path.push(&v);
                names.insert(k.key.as_str(), ident(&path.join("_")));
            }
        }
        names
    }

    /// The constants no class of the bindings holds, each a `let`: those
    /// of the top level, and under its name those of a namespace or an
    /// enum, which are no Zena scopes, and of an exported class, which is
    /// the app's. They are named after the functions, which keep theirs.
    fn constants(&mut self) {
        for k in std::mem::take(&mut self.consts) {
            let owner = match k.owner {
                Some(Owner::Class(c)) if !c.export => continue,
                owner => owner.map(|o| o.name()),
            };
            let scope = k.cx.namespace.iter().map(|s| s.as_ref());
            let path: Vec<&str> = scope.chain(owner).chain([k.name]).collect();
            let name = unique(&mut self.used, ident(&path.join("_")));
            emit_const(&mut self.funcs, "", "export let", &name, &k);
            self.funcs.push('\n');
        }
    }

    fn functions(&mut self, members: &[Keyed<'a>]) -> anyhow::Result<()> {
        let fn_names = self.fn_names(members);
        let top: Vec<&Keyed<'a>> = members.iter().filter(|k| k.class().is_none()).collect();
        // A function's arm variants overload its name, and those Zena types
        // alike take numbered ones, which no function's name is.
        let mut names: HashMap<&str, String> = HashMap::new();
        for k in &top {
            if k.role != Role::Export {
                let n = unique(&mut self.used, fn_names[k.key.as_str()].clone());
                names.insert(&k.key, n);
            }
        }
        let mut sigs: HashSet<String> = HashSet::new();
        let entries = self.with_arms(&top);
        let alone = left_to_arms(&entries);
        for (k, arm) in entries {
            self.arm = arm;
            if k.role == Role::Export {
                if let Err(Skip(why)) = self.export(k) {
                    let _ = writeln!(self.funcs, "// skipped export {}: {why}", k.key);
                    self.skipped.push(Skipped {
                        key: k.key.clone(),
                        reason: why,
                    });
                }
                continue;
            }
            let key = self.arm.as_ref().map_or(&k.key, |(key, _)| key).clone();
            let generic = !k.member.tparams.is_empty();
            let call = if generic {
                self.generic_call(k)
            } else {
                self.call(k, &[])
            };
            let call = match call {
                Ok(c) => c,
                Err(Skip(why)) => {
                    if alone.contains(k.key.as_str()) {
                        self.unbound.insert(k.key.clone());
                    }
                    let _ = writeln!(self.funcs, "// skipped {key}: {why}");
                    self.skipped.push(Skipped { key, reason: why });
                    continue;
                }
            };
            let raw = self.external(k, &call, generic, None);
            let m = k.member;
            let base = names[k.key.as_str()].clone();
            let fname = overload_name(
                &mut sigs,
                &self.used,
                &self.int_enums,
                false,
                &base,
                &call.params,
            );
            self.used.insert(fname.clone());
            let targs = if generic {
                raw_targs_member(m)
            } else {
                String::new()
            };
            let invoke = format!("{raw}{targs}({})", call.args.join(", "));
            if !generic {
                let expr = format!("{fname}({})", arg_names(&call.params));
                self.probe(None, &call.params, &call.result, &expr);
            }
            if let Some(d) = doc_of(&m.meta) {
                push_doc(&mut self.funcs, "", &d);
            }
            let _ = writeln!(
                self.funcs,
                "export function {fname}{}({}): {} {{\n{}}}\n",
                tparam_list(&m.tparams),
                param_list(&call.params),
                call.result,
                wrapper_body(&call, &invoke, "  ")
            );
        }
        self.arm = None;
        Ok(())
    }

    /// The `@external` declaration of a member, and its name.
    fn external(&mut self, k: &Keyed<'_>, call: &Call, generic: bool, arg: Option<&str>) -> String {
        let m = k.member;
        let owner: Vec<String> = match k.class() {
            Some(c) => vec![c.name.clone()],
            None => k.cx.namespace.iter().map(|s| s.to_string()).collect(),
        };
        let mname = m.kind.name().unwrap_or("new");
        let mut base = owner.join("_");
        if !base.is_empty() {
            base.push('_');
        }
        base.push_str(mname);
        self.raw_count += 1;
        let raw = unique(&mut self.used, format!("__{}", ident(&base)));
        let Role::Import(module) = &k.role else {
            unreachable!("exports are skipped")
        };
        let (name, tparams) = match arg {
            Some(a) if generic => (partial_key(k, a, &self.member_keys), raw_targs_member(m)),
            Some(a) => (brace_escape(&instance_key(k, &[a])), String::new()),
            None if generic => (
                templated_key(
                    k,
                    self.arm.as_ref().map_or(&k.key, |(key, _)| key),
                    &self.member_keys,
                ),
                raw_tparams(k),
            ),
            None => (
                brace_escape(self.arm.as_ref().map_or(&k.key, |(key, _)| key)),
                String::new(),
            ),
        };
        let results = match call.raw_results.len() {
            0 if call.result == "never" => "never".to_string(),
            0 => "void".to_string(),
            1 => call.raw_results[0].clone(),
            _ => format!("inline ({})", call.raw_results.join(", ")),
        };
        let params: Vec<String> = call
            .raw_params
            .iter()
            .enumerate()
            .map(|(i, t)| format!("p{i}: {t}"))
            .collect();
        let option = match &m.throws {
            Some(path) => self.throws_option(path, &k.cx),
            None => "tw".into(),
        };
        let _ = writeln!(
            self.externs,
            "@external({}, {}, {})\ndeclare function {raw}{tparams}({}): {results};\n",
            zena_string(module),
            zena_string(&name),
            zena_string(&option),
            params.join(", ")
        );
        raw
    }

    /// The `tw` option of a member that throws `path`: `throws:` its tag,
    /// whose class is declared. Without one, the error unwinds through.
    fn throws_option(&mut self, path: &ts_gen_abi::ir::Path, cx: &Context<'_>) -> String {
        match self.layouts.enum_of(path, cx, Flow::ToLang) {
            Ok(layout) => match self.tag_class(&layout) {
                Ok(_) => format!("tw, throws:{}", layout.path),
                Err(_) => "tw".into(),
            },
            Err(_) => "tw".into(),
        }
    }

    /// The class a `throws` enum's tag carries (§15): its arm, an enum of
    /// the arms' indices, and its message. Every arm is `(Str)`.
    fn tag_class(&mut self, layout: &EnumLayout) -> R<String> {
        if let Some(t) = self.tags.get(&layout.path) {
            self.note_lib(&t.class);
            self.note_lib(&t.arm);
            return Ok(t.class.clone());
        }
        let base = match layout.origin {
            Origin::Err => "Err".to_string(),
            _ => self.name_of(&layout.path)?,
        };
        let (class, arm) = match layout.origin {
            Origin::Err => ("ErrException".to_string(), "ErrArm".to_string()),
            _ => (
                unique(&mut self.used, format!("{base}Exception")),
                unique(&mut self.used, format!("{base}Arm")),
            ),
        };
        let mut t = String::new();
        let _ = writeln!(
            t,
            "/** The arms of `{}`, as its tag carries them. */",
            layout.path
        );
        let _ = writeln!(t, "export enum {arm} {{");
        let names = arm_idents(&layout.arms);
        for (a, name) in layout.arms.iter().zip(&names) {
            let _ = writeln!(t, "  {name} = {},", a.index);
        }
        let _ = writeln!(t, "}}\n");
        let _ = writeln!(
            t,
            "/** `{}` thrown: its arm and message. The bridge throws and catches it as the tag `(\"tw:tag\", {})`. */",
            layout.path,
            zena_string(&layout.path)
        );
        let _ = writeln!(
            t,
            "@external(\"tw:tag\", {}, \"tw\")\nexport class {class} extends Error {{\n  arm: {arm};\n  new(arm: {arm}, message: String) : arm = arm, super(message) {{}}\n}}\n",
            zena_string(&layout.path)
        );
        self.types.push_str(&t);
        let fallback = layout.arms.iter().position(|a| a.fallback);
        let fallback = names[fallback.unwrap_or(0)].clone();
        self.tags.insert(
            layout.path.clone(),
            Tag {
                class: class.clone(),
                arm,
                fallback,
            },
        );
        Ok(class)
    }

    /// `ErrArm.Error`: the fallback arm of a tag class.
    fn tag_fallback(&self, layout: &EnumLayout) -> String {
        let t = &self.tags[&layout.path];
        format!("{}.{}", t.arm, t.fallback)
    }

    /// A lib's tag classes, declared whether or not it throws them: `err`
    /// and its own `throws` enums (§15: a fallback, and `(Str)` arms).
    fn lib_tags(&mut self) {
        if !self.lib {
            return;
        }
        let mut layouts = Vec::new();
        if !self.runtime {
            layouts.extend(self.layouts.enum_of(
                &ts_gen_abi::ir::Path::err(),
                &Context::default(),
                Flow::ToLang,
            ));
        }
        for d in &self.decls {
            let TypeDecl::Enum(e) = d.decl else { continue };
            let path = Path::new([e.name.as_str()]);
            layouts.extend(self.layouts.enum_of(&path, &class_cx(&d.loc), Flow::ToLang));
        }
        for layout in layouts {
            let thrown = layout.arms.iter().any(|a| a.fallback)
                && layout.arms.iter().all(|a| {
                    a.payload.len() == 1 && matches!(a.payload[0].ty.as_str(), "str" | "Str")
                });
            if thrown {
                let _ = self.tag_class(&layout);
            }
        }
    }

    /// Wraps an entry point's body so an error leaving it is its `throws`
    /// enum's class: another `Error` becomes the fallback arm.
    fn rethrowing(&mut self, layout: &EnumLayout, body: &str) -> R<String> {
        let class = self.tag_class(layout)?;
        let fallback = self.tag_fallback(layout);
        let inner: String = body.lines().map(|l| format!("  {l}\n")).collect();
        Ok(format!(
            "  try {{\n{inner}  }} catch (e) {{\n    if (e is {class}) {{\n      throw e;\n    }}\n    throw new {class}({fallback}, e.message);\n  }}\n"
        ))
    }

    /// An exported function calling one wrapper, so a compiled module
    /// keeps the wrapper and its import.
    fn probe(&mut self, recv: Option<&str>, params: &[(String, String)], result: &str, expr: &str) {
        if !self.opts.probe {
            return;
        }
        self.probe_count += 1;
        let mut ps = Vec::new();
        if let Some(t) = recv {
            ps.push(format!("__self: {t}"));
        }
        ps.extend(params.iter().map(|(n, t)| format!("{n}: {t}")));
        // A `never` call is a statement: Zena has no value of it.
        let stmt = if result == "void" || result == "never" {
            format!("{expr};")
        } else {
            format!("return {expr};")
        };
        let _ = writeln!(
            self.probes,
            "export function __probe_{}({}): {result} {{\n  {stmt}\n}}\n",
            self.probe_count,
            ps.join(", ")
        );
    }

    /// A member's call from its layout, at the type arguments `targs` of
    /// a generic one.
    fn call(&mut self, k: &Keyed<'_>, targs: &[Type]) -> R<Call> {
        let over = self.arm.as_ref().map(|(_, tys)| tys.as_slice());
        let sig = match self.layouts.member_as(k, targs, over) {
            Ok(s) => s,
            Err(e) => return skip(e.to_string()),
        };
        let mut call = Call {
            params: Vec::new(),
            raw_params: Vec::new(),
            pre: Vec::new(),
            args: Vec::new(),
            raw_results: Vec::new(),
            result: "void".into(),
            decode: String::new(),
        };
        let mut used: HashSet<String> = HashSet::new();
        for p in &sig.params {
            match p.role {
                Pos::This => {
                    call.raw_params.push("externref".into());
                    call.args.push("(this as externref)".into());
                }
                Pos::Param(i) => {
                    let pname = unique(&mut used, ident(&k.member.params[i].name));
                    let surface = self.surface(&p.repr)?;
                    call.raw_params.extend(self.raw(&p.repr)?);
                    let mut pre = Vec::new();
                    let args = self.encode(&p.repr, &pname, &mut pre)?;
                    call.pre.extend(pre);
                    call.args.extend(args);
                    call.params.push((pname, surface));
                }
                _ => return skip(format!("{:?} positions", p.role)),
            }
        }
        if let MemberKind::New(_) = k.member.kind {
            // The constructed value is the extension class's `externref`.
            call.result = "externref".into();
            call.raw_results = vec!["externref".into()];
            call.decode = "r0".into();
        } else if let Some(p) = sig.results.first() {
            call.result = self.surface(&p.repr)?;
            call.raw_results = self.raw(&p.repr)?;
            let raws: Vec<String> = (0..call.raw_results.len())
                .map(|i| format!("r{i}"))
                .collect();
            call.decode = self.decode(&p.repr, &raws)?;
        }
        Ok(call)
    }

    /// [`Self::generic_call`] for a member of the class `c` at its
    /// argument `row`, generic in the member's own type parameters.
    fn generic_call_at(&mut self, k: &Keyed<'_>, c: &Class, row: &[Type]) -> R<Call> {
        let subst: HashMap<&str, &Type> =
            c.tparams.iter().map(|p| p.name.as_str()).zip(row).collect();
        let at = |r: &TypeRef| match &r.path.segments[..] {
            [name] if r.args.is_empty() => subst.get(name.as_str()).map(|t| (*t).clone()),
            _ => None,
        };
        let mut member = k.member.clone();
        for p in &mut member.params {
            p.ty = p.ty.map_named(&at);
        }
        member.result = member.result.map_named(&at);
        let mut cx = k.cx.clone();
        cx.tparams.retain(|t| !subst.contains_key(t));
        let keyed = Keyed {
            role: k.role.clone(),
            trust: k.trust,
            key: k.key.clone(),
            member: &member,
            owner: k.owner,
            cx,
        };
        self.generic_call(&keyed)
    }

    /// A generic member's call. A type parameter crosses only as a whole
    /// position or as a host type argument: anywhere else its lowering
    /// depends on the instantiation in a way a Zena declaration can't say.
    fn generic_call(&mut self, k: &Keyed<'_>) -> R<Call> {
        let m = k.member;
        let mut call = Call {
            params: Vec::new(),
            raw_params: Vec::new(),
            pre: Vec::new(),
            args: Vec::new(),
            raw_results: Vec::new(),
            result: "void".into(),
            decode: String::new(),
        };
        let instance = k.class().is_some() && !m.is_static && !matches!(m.kind, MemberKind::New(_));
        if instance {
            call.raw_params.push("externref".into());
            call.args.push("(this as externref)".into());
        }
        let mut used: HashSet<String> = HashSet::new();
        // An arm variant's parameters are of its types.
        let over = self.arm.as_ref().map(|(_, tys)| tys.clone());
        for (i, p) in m.params.iter().enumerate() {
            let p = &Param {
                ty: over.as_ref().map_or(&p.ty, |o| &o[i]).clone(),
                ..p.clone()
            };
            let pname = unique(&mut used, ident(&p.name));
            if let (Type::Tuple(elems), true) = (&p.ty, mentions_tparam(&p.ty, &k.cx)) {
                let tv = self.fresh();
                call.pre.push(format!("let {tv} = {pname};"));
                let mut surfaces = Vec::new();
                for (i, e) in elems.iter().enumerate() {
                    let ev = self.fresh();
                    call.pre
                        .push(format!("let {ev} = {};", tuple_at(&tv, i, elems.len())));
                    if mentions_tparam(e, &k.cx) {
                        let t = self.generic_surface(e, &k.cx)?;
                        if t.contains("Future<") {
                            return skip("a future inside a generic type");
                        }
                        call.raw_params.push(t.clone());
                        call.args.push(ev);
                        surfaces.push(t);
                    } else {
                        let repr = self.repr(e, &k.cx, Flow::ToJs)?;
                        surfaces.push(self.surface(&repr)?);
                        call.raw_params.extend(self.raw(&repr)?);
                        let mut pre = Vec::new();
                        let args = self.encode(&repr, &ev, &mut pre)?;
                        call.pre.extend(pre);
                        call.args.extend(args);
                    }
                }
                call.params.push((pname, tuple_type(&surfaces)));
            } else if let (Some((fun, nullable)), true) =
                (fn_of(&p.ty), mentions_tparam(&p.ty, &k.cx))
            {
                // JS calls the function through the trampoline at each
                // instantiation, which a closure never called names.
                let t = self.generic_trampoline(fun, &k.cx)?;
                call.pre.push(t.keep.clone());
                if nullable {
                    call.raw_params.push("anyref | null".into());
                    call.args.push(format!(
                        "(if ({pname} == null) null else ({pname} as anyref))"
                    ));
                    call.params.push((pname, format!("({}) | null", t.surface)));
                } else {
                    call.raw_params.push("anyref".into());
                    call.args.push(format!("({pname} as anyref)"));
                    call.params.push((pname, t.surface));
                }
            } else if let (Type::Future(v, e), true) = (&p.ty, mentions_tparam(&p.ty, &k.cx)) {
                let t = self.generic_surface(&p.ty, &k.cx)?;
                let inner = self.generic_surface(v, &k.cx)?;
                let error = self.error_of(e, &k.cx, Flow::ToJs)?;
                let null = self.null_only(v, &k.cx, Flow::ToJs)?;
                call.raw_params.push("externref".into());
                call.args.push(self.promised(&error, &inner, null, &pname)?);
                call.params.push((pname, t));
            } else if mentions_tparam(&p.ty, &k.cx) {
                let t = self.generic_surface(&p.ty, &k.cx)?;
                if t.contains("Future<") {
                    return skip("a future inside a generic type");
                }
                call.raw_params.push(t.clone());
                call.args.push(pname.clone());
                call.params.push((pname, t));
            } else {
                let repr = self.repr(&p.ty, &k.cx, Flow::ToJs)?;
                let surface = self.surface(&repr)?;
                call.raw_params.extend(self.raw(&repr)?);
                let mut pre = Vec::new();
                let args = self.encode(&repr, &pname, &mut pre)?;
                call.pre.extend(pre);
                call.args.extend(args);
                call.params.push((pname, surface));
            }
        }
        if let MemberKind::New(_) = m.kind {
            call.result = "externref".into();
            call.raw_results = vec!["externref".into()];
            call.decode = "r0".into();
            return Ok(call);
        }
        if m.result == Type::Unit {
            return Ok(call);
        }
        if let (Type::Tuple(elems), true) = (&m.result, mentions_tparam(&m.result, &k.cx)) {
            // A tuple flattens on the wire, each element crossing as it
            // would alone.
            let mut surfaces = Vec::new();
            let mut parts = Vec::new();
            for e in elems {
                let at = call.raw_results.len();
                if mentions_tparam(e, &k.cx) {
                    let t = self.generic_surface(e, &k.cx)?;
                    if t.contains("Future<") {
                        return skip("a future inside a generic type");
                    }
                    call.raw_results.push(t.clone());
                    parts.push(format!("r{at}"));
                    surfaces.push(t);
                } else {
                    let repr = self.repr(e, &k.cx, Flow::ToLang)?;
                    surfaces.push(self.surface(&repr)?);
                    let raw = self.raw(&repr)?;
                    let raws: Vec<String> = (at..at + raw.len()).map(|i| format!("r{i}")).collect();
                    call.raw_results.extend(raw);
                    parts.push(self.decode(&repr, &raws)?);
                }
            }
            call.result = tuple_type(&surfaces);
            call.decode = tuple_type(&parts);
        } else if let (Type::Future(v, e), true) = (&m.result, mentions_tparam(&m.result, &k.cx)) {
            call.result = self.generic_surface(&m.result, &k.cx)?;
            let inner = self.generic_surface(v, &k.cx)?;
            let error = self.error_of(e, &k.cx, Flow::ToLang)?;
            call.raw_results = vec!["externref".into()];
            let null = self.null_only(v, &k.cx, Flow::ToLang)?;
            call.decode = self.awaited(&error, &inner, null, "r0")?;
        } else if mentions_tparam(&m.result, &k.cx) {
            let t = self.generic_surface(&m.result, &k.cx)?;
            if t.contains("Future<") {
                return skip("a future inside a generic type");
            }
            call.result = t.clone();
            call.raw_results = vec![t];
            call.decode = "r0".into();
        } else {
            let repr = self.repr(&m.result, &k.cx, Flow::ToLang)?;
            call.result = self.surface(&repr)?;
            call.raw_results = self.raw(&repr)?;
            let raws: Vec<String> = (0..call.raw_results.len())
                .map(|i| format!("r{i}"))
                .collect();
            call.decode = self.decode(&repr, &raws)?;
        }
        Ok(call)
    }

    fn repr(&self, t: &Type, cx: &Context<'_>, flow: Flow) -> R<Repr> {
        self.layouts
            .repr(t, cx, flow)
            .or_else(|e| skip(e.to_string()))
    }

    /// The Zena type of a type that mentions type parameters: the
    /// parameter itself, or a host type around it.
    fn generic_surface(&mut self, t: &Type, cx: &Context<'_>) -> R<String> {
        match t {
            Type::Named(r) if r.args.is_empty() && is_tparam(&r.path, cx) => {
                Ok(ident(&r.path.segments[0]))
            }
            t if !mentions_tparam(t, cx) => {
                let repr = self.repr(t, cx, Flow::ToLang)?;
                self.surface(&repr)
            }
            Type::Named(r) => match self.layouts.keys.symbols.resolve_decl(&r.path, cx) {
                Some((_, TypeDecl::Class(_))) => self.host_ref(r, cx),
                _ => skip("a type parameter inside an enum"),
            },
            Type::Future(v, e) if plain_future(e) => {
                self.uses_async();
                Ok(format!("Future<{}>", self.generic_surface(v, cx)?))
            }
            Type::Array(e) => {
                let elem = match &**e {
                    // A tw import copies an element tuple into the
                    // instantiation's wire struct.
                    Type::Tuple(es) => {
                        let es: R<Vec<String>> =
                            es.iter().map(|e| self.generic_surface(e, cx)).collect();
                        tuple_type(&es?)
                    }
                    e => self.generic_surface(e, cx)?,
                };
                Ok(format!("FixedArray<{elem}>"))
            }
            Type::Nullable(inner, _) => match &**inner {
                // A tw import lays `Option<T>` out as the IR's `T?` per
                // instantiation.
                Type::Named(r) if is_tparam(&r.path, cx) => {
                    Ok(format!("Option<{}>", ident(&r.path.segments[0])))
                }
                inner => Ok(format!("{} | null", self.generic_surface(inner, cx)?)),
            },
            Type::Fn(_) => skip("callbacks (T6)"),
            // A box is opaque, whatever it holds.
            Type::TupleBox(_) | Type::ArrBox(_) | Type::VecBox(_) => Ok("externref".into()),
            Type::Tuple(_) => skip("a tuple over a type parameter outside an array"),
            _ => skip("a type parameter inside a vec or enum has no per-instantiation lowering"),
        }
    }

    /// The Zena type a value is presented as. In a type the compiler
    /// spells into a name, a `T!` is the class that spells it.
    fn surface(&mut self, r: &Repr) -> R<String> {
        if self.spelled && self.names_struct(&r.ty) {
            return skip(UNSPELLED_STRUCT);
        }
        if !(self.spelled && r.js_null) {
            return self.nullable_surface(r);
        }
        let Ok(t) = ts_gen_abi::text::parse_type(&r.ty) else {
            return skip(format!("`{}` doesn't parse", r.ty));
        };
        let cx = Context::default();
        let (inner, ..) = self.layouts.keys.symbols.empties(&t, &cx);
        self.empty_class(&inner, true, &cx)
    }

    /// [`Self::surface`] with a `T!` as its `T | null` or `Option<T>`
    /// wherever it is, as a future's value is: its operations are named at
    /// the `T` ([`Self::awaited`]).
    fn nullable_surface(&mut self, r: &Repr) -> R<String> {
        Ok(match &r.kind {
            // A Zena function type can't name itself.
            Kind::Rec { .. } => return skip("a recursive function type"),
            Kind::Lit(_) => return skip("a literal type"),
            Kind::Unit => "void".into(),
            // Zena's bottom type: a call to it ends control flow, and the
            // bridge throws if one returns.
            Kind::Never => "never".into(),
            Kind::Scalar(s) => scalar(*s).into(),
            Kind::NullScalar(s, _) => format!("Option<{}>", scalar(*s)),
            Kind::Str { nullable, .. } => nullable_str(*nullable),
            Kind::Vec { bigint: true, .. } => return skip("`bigint`, which Zena has no type for"),
            // With no memory a view is the array itself, which the bridge
            // copies out and, for `*mut T[]`, back (§11).
            Kind::Vec { elem, nullable, .. }
            | Kind::View {
                elem,
                nullable,
                lend: Lend::Gc | Lend::Host,
                ..
            } => nullable_ty(format!("FixedArray<{}>", vec_elem(*elem)), *nullable),
            Kind::Array { elem, nullable, .. } => {
                nullable_ty(format!("FixedArray<{}>", self.surface(elem)?), *nullable)
            }
            Kind::Tuple {
                elems, nullable, ..
            } => {
                let es: R<Vec<String>> = elems.iter().map(|e| self.surface(e)).collect();
                let es = es?;
                if es.len() == 1 && *nullable && non_empty(&elems[0].ty) != elems[0].ty {
                    return skip("a nullable 1-tuple of a nullable value");
                }
                nullable_ty(tuple_type(&es), *nullable)
            }
            Kind::Enum { layout, nullable } => match layout.origin {
                // `T?!`: `none` is its `null`, and `some(null)` its
                // `undefined`.
                Origin::Nested => {
                    let inner = &layout.arms[1].payload[0];
                    format!("Option<{}>", self.surface(inner)?)
                }
                Origin::Err => return skip("`err` values"),
                Origin::Decl(_) => {
                    let name = self.enum_name(layout)?;
                    match (&layout.shape, nullable) {
                        (Shape::Payload { .. }, true) => format!("{name} | null"),
                        (_, true) => format!("Option<{name}>"),
                        _ => name,
                    }
                }
            },
            Kind::Host { of, nullable } => {
                let t = match of {
                    // Erased, a type parameter the class is given is `Any`.
                    Host::Class { path, .. } => {
                        self.class_surface(path, r.erased.as_deref().unwrap_or(&r.ty))?
                    }
                    // In a direct position a box stays opaque, an
                    // `externref` the bindings only pass back; as a type
                    // argument it is typed (`targ_surface`).
                    Host::Any | Host::Box(_) => "externref".into(),
                    Host::Future { value, error } => {
                        self.future_fns(error)?;
                        format!("Future<{}>", self.future_value(value)?)
                    }
                };
                // `Any` holds `null` itself, a `ref.null`.
                nullable_ty(t, *nullable || (*of == Host::Any && !self.spelled))
            }
            // The app's class, which only the entry module names.
            Kind::Handle {
                class, nullable, ..
            } => {
                if !self.in_export {
                    return skip("an exported class's instance outside the entry module");
                }
                let name = ident(class.rsplit('.').next().unwrap_or(class));
                self.app_uses.insert(name.clone());
                nullable_ty(name, *nullable)
            }
            Kind::Fn { sig, nullable, .. } => {
                let t = self.fn_surface(sig)?;
                if *nullable {
                    format!("({t}) | null")
                } else {
                    t
                }
            }
            Kind::Erased { .. } => return skip("an erased type parameter"),
            Kind::View { .. } => return skip("`*T[]` over a linear memory"),
        })
    }

    /// A host class's Zena type: its name, with the type arguments its
    /// canonical spelling carries.
    fn class_surface(&mut self, path: &str, ty: &str) -> R<String> {
        let name = self.class_name(path)?;
        let ty = non_empty(ty);
        if !ty.ends_with('>') {
            return Ok(name);
        }
        let Ok(Type::Named(r)) = ts_gen_abi::text::parse_type(ty) else {
            return skip(format!("`{ty}` doesn't parse"));
        };
        let cx = Context::default();
        if let Some(s) = self.spec_of(path, &r.args, &cx) {
            return Ok(s);
        }
        let args: R<Vec<String>> = r.args.iter().map(|a| self.targ_surface(a, &cx)).collect();
        Ok(format!("{name}<{}>", args?.join(", ")))
    }

    /// A type argument's Zena type. A box (§13) is a value the bridge
    /// hasn't converted, so each is typed for the conversion it takes: a
    /// `Str` or scalar box is the instantiation at its unboxed type, which
    /// reads the same JS value, and a tuple, array or typed array box, an
    /// enum or a future is a handle class with an `unbox`.
    fn targ_surface(&mut self, t: &Type, cx: &Context<'_>) -> R<String> {
        self.with_spelled(true, |g| g.targ(t, cx))
    }

    /// `f` with [`Gen::spelled`] as `spelled`.
    fn with_spelled<T>(&mut self, spelled: bool, f: impl FnOnce(&mut Self) -> T) -> T {
        let outer = std::mem::replace(&mut self.spelled, spelled);
        let t = f(self);
        self.spelled = outer;
        t
    }

    /// Whether the canonical spelling `ty` names a struct.
    fn names_struct(&self, ty: &str) -> bool {
        let parsed = ts_gen_abi::text::parse_type(ty);
        parsed.is_ok_and(|t| self.holds_struct(&t, &Context::default()))
    }

    /// Whether `t` names a struct, in itself or in a type inside it.
    fn holds_struct(&self, t: &Type, cx: &Context<'_>) -> bool {
        let symbols = &self.layouts.keys.symbols;
        let mut found = false;
        t.walk(&mut |t| {
            if let Type::Named(r) = t {
                let decl = symbols.resolve_decl(&r.path, cx);
                found |= matches!(decl, Some((_, TypeDecl::Struct(_))));
            }
        });
        found
    }

    fn targ(&mut self, t: &Type, cx: &Context<'_>) -> R<String> {
        if self.holds_struct(t, cx) {
            return skip(UNSPELLED_STRUCT);
        }
        let (inner, undefined, null) = self.layouts.keys.symbols.empties(t, cx);
        if null && !undefined {
            return self.empty_class(&inner, true, cx);
        }
        // An `Option` of a `String | null` is a struct, where one of its
        // class is the IR's `str?`, as a member reading `T?` needs.
        if undefined && !null && matches!(inner, Type::Str | Type::StrBox) {
            return self.empty_class(&inner, false, cx);
        }
        match t {
            Type::StrBox => Ok("String".into()),
            Type::ScalarBox(s) => Ok(scalar(*s).into()),
            t if self.opaque_boxes && mentions_tparam(t, cx) && self.handle_arg(t, cx) => {
                self.generic_surface(t, cx)
            }
            Type::Nullable(inner, _) if self.handle_arg(inner, cx) => {
                Ok(format!("{} | null", self.targ_surface(inner, cx)?))
            }
            Type::TupleBox(_) | Type::ArrBox(_) | Type::VecBox(_) => {
                let class = if mentions_tparam(t, cx) {
                    self.generic_box(t, cx)
                } else {
                    self.box_class(t, cx)
                };
                Ok(class.unwrap_or_else(|_| "externref".into()))
            }
            // An enum's Zena class is no host type: its JS value crosses.
            Type::Named(_) if self.handle_arg(t, cx) => {
                Ok(self.box_class(t, cx).unwrap_or_else(|_| "externref".into()))
            }
            Type::Future(v, e)
                if plain_future(e)
                    && !matches!(**v, Type::Array(_) | Type::Vec(_) | Type::Tuple(_)) =>
            {
                let value = self.targ_surface(v, cx)?;
                // `unbox` awaits at the class's `T`, which reads no none.
                if option_arg(&value).is_some() {
                    return skip("a future of an optional as a type argument");
                }
                Ok(format!("{}<{value}>", self.future_box()))
            }
            t => self.generic_surface(t, cx),
        }
    }

    /// Whether a type argument is a handle class ([`Self::targ_surface`]),
    /// whose none is `null`.
    fn handle_arg(&self, t: &Type, cx: &Context<'_>) -> bool {
        match t {
            Type::TupleBox(_) | Type::ArrBox(_) | Type::VecBox(_) => true,
            Type::Future(_, e) => plain_future(e),
            Type::Named(r) => match self.layouts.keys.symbols.resolve_decl(&r.path, cx) {
                Some((_, TypeDecl::Enum(_))) => r.args.is_empty(),
                _ => false,
            },
            _ => false,
        }
    }

    /// The class of a `T!` in a type the compiler spells into a name, for
    /// the `t` under the `!`: an extension class on the Zena type of a `T`
    /// or `null`, spelled `T!` where that type spells `T?`. Its `value` is
    /// that type's. A string is its handle there, which an `Option` of the
    /// class lays out as the IR's `str?`: so a `Str?` has its class too
    /// (`null` unset), spelled `str?`.
    fn empty_class(&mut self, t: &Type, null: bool, cx: &Context<'_>) -> R<String> {
        if mentions_tparam(t, cx) {
            return skip("a `T!` over a type parameter as a type argument, which Zena spells `T?`");
        }
        let empty = if null { '!' } else { '?' };
        let spelling = format!("{}{empty}", self.targ_spelling(t, cx)?);
        let (on, value, wrap, read) = match t {
            Type::Str | Type::StrBox => (
                "externref".to_string(),
                "String".to_string(),
                "(if (value == null) null else value.handle)",
                "(if (this == null) null else String.fromHandle(this as externref))",
            ),
            Type::Scalar(_) | Type::ScalarBox(_) => {
                return skip("a scalar's `T!` as a type argument, which no Zena type lays out")
            }
            _ => {
                let on = self.targ_surface(t, cx)?;
                (on.clone(), on, "value", "this")
            }
        };
        let key = (spelling, on);
        if let Some(name) = self.nulls.get(&key) {
            return Ok(name.clone());
        }
        let (spelling, on) = &key;
        let ir = self
            .layouts
            .keys
            .ty(&Type::Nullable(Box::new(t.clone()), null), cx);
        let name = ir.clone();
        let name = unique(&mut self.used, type_ident(&upper_camel(&name)));
        let why = match null {
            true => format!("whose `{value} | null` alone would spell a `T?`"),
            false => format!("whose `{value} | null` alone an `Option` lays out as a struct"),
        };
        let _ = writeln!(
            self.types,
            "/** The type argument `{ir}`, {why}. */\n@spelling({})\nexport extension class {name} on ({on} | null) {{\n  new(value: {value} | null) : super({wrap});\n  value: {value} | null {{\n    get {{\n      return {read};\n    }}\n  }}\n}}\n",
            zena_string(spelling)
        );
        self.nulls.insert(key, name.clone());
        Ok(name)
    }

    /// The spelling the compiler gives the Zena type of a closed type
    /// argument ([`Self::targ`]): the IR's, but that a box spells as what
    /// it holds and an enum as `Any`, the types those instantiate at.
    fn targ_spelling(&self, t: &Type, cx: &Context<'_>) -> R<String> {
        let symbols = &self.layouts.keys.symbols;
        let (inner, undefined, null) = symbols.empties(t, cx);
        let unspelled = || {
            skip(format!(
                "`{}` under a `T!` type argument, which no class spells",
                self.layouts.keys.ty(t, cx)
            ))
        };
        match (undefined, null) {
            (false, false) => {}
            (true, true) => return unspelled(),
            (_, null) => {
                let empty = if null { '!' } else { '?' };
                return Ok(format!("{}{empty}", self.targ_spelling(&inner, cx)?));
            }
        }
        Ok(match t {
            Type::Str | Type::StrBox => "str".into(),
            Type::Any => "Any".into(),
            // These are Zena's `i64`, `u64` and `f32`, which spell as those.
            Type::Scalar(Scalar::I53 | Scalar::U53 | Scalar::F16)
            | Type::ScalarBox(Scalar::I53 | Scalar::U53 | Scalar::F16) => return unspelled(),
            Type::Scalar(s) | Type::ScalarBox(s) => s.name().into(),
            Type::Named(r) => match symbols.resolve_decl(&r.path, cx) {
                Some((_, TypeDecl::Enum(_))) if r.args.is_empty() => "Any".into(),
                // Without its arguments, Zena instantiates a class at its
                // defaults. An exported class is the app's, no host type,
                // and a class per element of a bound spells that element.
                Some((loc, TypeDecl::Class(c)))
                    if r.args.len() == c.tparams.len()
                        && !c.export
                        && self.specs.get(&location(&loc)).is_none_or(Vec::is_empty) =>
                {
                    let args: R<Vec<String>> =
                        r.args.iter().map(|a| self.targ_spelling(a, cx)).collect();
                    let name = as_type(location(&loc));
                    match args?.as_slice() {
                        [] => name,
                        args => format!("{name}<{}>", args.join(",")),
                    }
                }
                _ => return unspelled(),
            },
            Type::Future(v, e) if plain_future(e) => {
                format!("future<{}>", self.targ_spelling(v, cx)?)
            }
            _ => return unspelled(),
        })
    }

    /// The handle class of a future as a type argument: the JS promise,
    /// spelled `future<T>`, whose `unbox` is the Zena future over it.
    fn future_box(&mut self) -> String {
        if let Some(name) = self.boxes.get("future") {
            return name.clone();
        }
        self.uses_async();
        let name = unique(&mut self.used, "FutureBox".into());
        let _ = writeln!(
            self.types,
            "/** The box `future<T>`: the JS promise, which `unbox` awaits. */\n@spelling(\"future\")\nexport extension class {name}<T> on externref {{\n  unbox(): Future<T> {{\n    return __tw_await<T>((this as externref));\n  }}\n}}\n"
        );
        self.boxes.insert("future".into(), name.clone());
        name
    }

    /// The handle class of a tuple or array box over type parameters,
    /// generic in its elements: `Tuple2<K, V>` spells `Tuple<K,V>`, and its
    /// `unbox` is `("tw:unbox", "(K,V)")` at each instantiation.
    fn generic_box(&mut self, t: &Type, cx: &Context<'_>) -> R<String> {
        let (elems, key) = match t {
            Type::TupleBox(es) => (es.as_slice(), format!("Tuple{}", es.len())),
            Type::ArrBox(e) => (std::slice::from_ref(&**e), "Arr".to_string()),
            _ => return skip("a typed array box over a type parameter"),
        };
        // An element crosses in the box's wire, so it is a value whose Zena
        // type lowers to it: a scalar, a string, a host reference or a type
        // parameter.
        let args: R<Vec<String>> = elems
            .iter()
            .map(|e| match e {
                Type::Scalar(s) => Ok(scalar(*s).to_string()),
                Type::Str => Ok("String".to_string()),
                Type::Named(r) if r.args.is_empty() && is_tparam(&r.path, cx) => {
                    Ok(ident(&r.path.segments[0]))
                }
                Type::Named(r) => self.host_ref(r, cx),
                _ => skip("a box element that is converted"),
            })
            .collect();
        let args = args?.join(", ");
        if let Some(name) = self.boxes.get(&key) {
            return Ok(format!("{name}<{args}>"));
        }
        let tparams: Vec<String> = (0..elems.len()).map(|i| format!("T{i}")).collect();
        let list = tparams.join(", ");
        let (base, spelling, external, result) = match t {
            Type::TupleBox(_) => {
                let holes: Vec<String> = tparams.iter().map(|p| format!("{{{p}}}")).collect();
                (
                    key.clone(),
                    "Tuple",
                    format!("({})", holes.join(",")),
                    (format!("inline ({list})"), tuple_type(&tparams)),
                )
            }
            _ => (
                "ArrBox".to_string(),
                "Arr",
                "arr<{T0}>".to_string(),
                ("FixedArray<T0>".to_string(), "FixedArray<T0>".to_string()),
            ),
        };
        let name = unique(&mut self.used, base);
        let unbox = unique(&mut self.used, format!("__tw_unbox_{name}"));
        let _ = writeln!(
            self.externs,
            "@external(\"tw:unbox\", {}, \"tw\")\ndeclare function {unbox}<{list}>(p0: externref): {};\n",
            zena_string(&external),
            result.0
        );
        let _ = writeln!(
            self.types,
            "/** The box `{spelling}<{list}>`: the JS value, which `unbox` converts. */\n@spelling({})\nexport extension class {name}<{list}> on externref {{\n  unbox(): {} {{\n    return {unbox}<{list}>((this as externref));\n  }}\n}}\n",
            zena_string(spelling),
            result.1
        );
        self.boxes.insert(key, name.clone());
        Ok(format!("{name}<{args}>"))
    }

    /// The handle class of a concrete box: an extension class on the JS
    /// value, spelled as the box, whose `unbox` is `("tw:unbox", T)`.
    fn box_class(&mut self, t: &Type, cx: &Context<'_>) -> R<String> {
        let spelled = self.layouts.keys.ty(t, cx);
        if let Some(name) = self.boxes.get(&spelled) {
            return Ok(name.clone());
        }
        let inner = match t {
            Type::TupleBox(es) => Type::Tuple(es.clone()),
            Type::ArrBox(e) => Type::Array(e.clone()),
            Type::VecBox(e) => Type::Vec(e.clone()),
            Type::Named(_) => t.clone(),
            _ => return skip("not a box with a handle class"),
        };
        let sig = match self.layouts.unbox(&inner, cx) {
            Ok(s) => s,
            Err(e) => return skip(e.to_string()),
        };
        let repr = &sig.results[0].repr;
        // What `unbox` returns is no type argument.
        let (surface, raws, names, decode) = self.with_spelled(false, |g| {
            let surface = g.surface(repr)?;
            let raws = g.raw(repr)?;
            let names: Vec<String> = (0..raws.len()).map(|i| format!("r{i}")).collect();
            let decode = g.decode(repr, &names)?;
            Ok::<_, Skip>((surface, raws, names, decode))
        })?;
        let name = upper_camel(&spelled);
        let name = match t {
            Type::Named(_) => format!("{name}Box"),
            _ => name,
        };
        let name = unique(&mut self.used, type_ident(&name));
        let unbox = unique(&mut self.used, format!("__tw_unbox_{name}"));
        let result = match raws.len() {
            1 => raws[0].clone(),
            _ => format!("inline ({})", raws.join(", ")),
        };
        let _ = writeln!(
            self.externs,
            "@external(\"tw:unbox\", {}, \"tw\")\ndeclare function {unbox}(p0: externref): {result};\n",
            zena_string(&brace_escape(&self.layouts.keys.ty(&inner, cx)))
        );
        let body = match raws.len() {
            1 if decode == "r0" => format!("    return {unbox}((this as externref));\n"),
            1 => format!("    let r0 = {unbox}((this as externref));\n    return {decode};\n"),
            _ => format!(
                "    let ({}) = {unbox}((this as externref));\n    return {decode};\n",
                names.join(", ")
            ),
        };
        let _ = writeln!(
            self.types,
            "/** The box `{spelled}`: the JS value, which `unbox` converts. */\n@spelling({})\nexport extension class {name} on externref {{\n  unbox(): {surface} {{\n{body}  }}\n}}\n",
            // An enum argument would lay the member out as the enum itself:
            // it instantiates as `Any`, the JS value.
            zena_string(match t {
                Type::Named(_) => "Any",
                _ => &spelled,
            })
        );
        self.boxes.insert(spelled, name.clone());
        Ok(name)
    }

    /// The import's Zena types for a value, one per wire value. Where the
    /// surface type lowers to the wire itself it is used as is.
    fn raw(&mut self, r: &Repr) -> R<Vec<String>> {
        Ok(match &r.kind {
            Kind::Unit | Kind::Never => vec![],
            Kind::NullScalar(s, ScalarNull::Niche(_)) => vec![niche_carrier(*s).into()],
            Kind::NullScalar(s, ScalarNull::Present) => vec!["i32".into(), scalar(*s).into()],
            Kind::Array { elem, nullable, .. } if !self.transparent(elem) => {
                vec![nullable_ty(
                    format!("array<var {}>", self.elem_raw(elem)?),
                    *nullable,
                )]
            }
            Kind::Tuple {
                elems, nullable, ..
            } => {
                let mut out = Vec::new();
                if *nullable {
                    out.push("i32".into());
                }
                for e in elems {
                    out.extend(self.raw(e)?);
                }
                out
            }
            Kind::Enum { layout, nullable } => match &layout.shape {
                Shape::Index if !nullable => vec![self.surface(r)?],
                Shape::Index => vec!["i32".into()],
                Shape::Carrier(_) if !nullable => vec![self.enum_name(layout)?],
                Shape::Carrier(_) => vec!["i32".into(), self.enum_name(layout)?],
                Shape::Payload { slots } => {
                    let mut out = vec!["i32".to_string()];
                    for s in slots {
                        out.push(wire_type(s)?);
                    }
                    out
                }
            },
            Kind::Fn {
                provided, nullable, ..
            } => {
                let t = if provided.is_some() {
                    "anyref"
                } else {
                    "externref"
                };
                vec![nullable_ty(t.into(), *nullable)]
            }
            Kind::Handle { nullable, .. } => vec![nullable_ty("anyref".into(), *nullable)],
            Kind::Host {
                of: Host::Future { .. },
                nullable,
            } => vec![nullable_ty("externref".into(), *nullable)],
            _ => vec![self.surface(r)?],
        })
    }

    /// Whether an `arr<T>` element's Zena type is stored as its GC element.
    fn transparent(&self, elem: &Repr) -> bool {
        match &elem.kind {
            // Stored as the Zena scalar's own array would be (§11).
            Kind::Scalar(s) => !matches!(s, Scalar::Bool | Scalar::F16),
            Kind::Host {
                of: Host::Future { .. },
                ..
            } => false,
            Kind::Host { .. } | Kind::Vec { .. } => true,
            Kind::Enum { layout, nullable } => matches!(layout.shape, Shape::Index) && !nullable,
            Kind::Array { elem, .. } => self.transparent(elem),
            _ => false,
        }
    }

    /// The raw Zena element type of a converted `arr<T>`.
    fn elem_raw(&mut self, elem: &Repr) -> R<String> {
        match &elem.kind {
            Kind::Scalar(Scalar::Bool) => Ok("u8".into()),
            Kind::Scalar(Scalar::F16) => skip("`f16` elements of an `arr<T>`, held as their bits"),
            Kind::Scalar(_) => unreachable!("a transparent element"),
            Kind::Str { .. } => Ok("externref | null".into()),
            Kind::Enum {
                layout,
                nullable: false,
            } if i32_enum(layout) => Ok("i32".into()),
            // A struct of the arm and slots.
            Kind::Enum {
                layout,
                nullable: false,
            } => match &layout.shape {
                Shape::Payload { slots } => {
                    let mut fields = vec!["i32".to_string()];
                    for s in slots {
                        fields.push(wire_type(s)?);
                    }
                    Ok(format!("({}) | null", fields.join(", ")))
                }
                _ => skip(format!("`{}` elements of an `arr<T>`", elem.ty)),
            },
            // A struct of the elements' values, its reference nullable.
            Kind::Tuple {
                elems,
                nullable: false,
                ..
            } if elems.len() > 1 => {
                let mut fields = Vec::new();
                for e in elems {
                    fields.push(match &e.kind {
                        Kind::Str { .. } | Kind::Host { of: Host::Any, .. } => {
                            "externref | null".to_string()
                        }
                        Kind::Scalar(s) => scalar(*s).to_string(),
                        _ => return skip(format!("`{}` elements of an `arr<T>`", elem.ty)),
                    });
                }
                Ok(format!("({}) | null", fields.join(", ")))
            }
            _ => skip(format!("`{}` elements of an `arr<T>`", elem.ty)),
        }
    }

    /// The value a fresh `FixedArray` of `elem`s starts out filled with.
    fn elem_zero(&mut self, elem: &Repr) -> R<String> {
        Ok(match &elem.kind {
            Kind::Str {
                nullable: false, ..
            } => "''".into(),
            Kind::Scalar(s) => zero(*s).into(),
            Kind::Enum { layout, .. } => format!("(0 as {})", self.enum_name(layout)?),
            Kind::Tuple { elems, .. } => {
                let zs: R<Vec<String>> = elems.iter().map(|e| self.elem_zero(e)).collect();
                format!("({})", zs?.join(", "))
            }
            _ => "null".into(),
        })
    }

    /// The import arguments for `v`, a name of the surface type.
    fn encode(&mut self, r: &Repr, v: &str, pre: &mut Vec<String>) -> R<Vec<String>> {
        Ok(match &r.kind {
            Kind::Unit | Kind::Never => vec![],
            Kind::NullScalar(s, ScalarNull::Niche(n)) => {
                let inner = match s {
                    Scalar::Bool => format!("(if ({v}.value) 1 else 0)"),
                    _ => format!("({v}.value as {})", niche_carrier(*s)),
                };
                vec![format!(
                    "(if ({v} is Some<{}>) {inner} else {})",
                    scalar(*s),
                    niche_literal(*s, *n)
                )]
            }
            Kind::NullScalar(s, ScalarNull::Present) => vec![
                format!("(if ({v} is Some<{}>) 1 else 0)", scalar(*s)),
                format!(
                    "(if ({v} is Some<{}>) {v}.value else {})",
                    scalar(*s),
                    zero(*s)
                ),
            ],
            Kind::Array { elem, nullable, .. } if !self.transparent(elem) => {
                let f = self.array_out(elem)?;
                if *nullable {
                    vec![format!("(if ({v} == null) null else {f}({v}))")]
                } else {
                    vec![format!("{f}({v})")]
                }
            }
            Kind::Tuple {
                elems, nullable, ..
            } => {
                let mut out = Vec::new();
                let t = self.fresh();
                pre.push(format!("let {t} = {v};"));
                if *nullable {
                    out.push(format!("(if ({t} == null) 0 else 1)"));
                    if elems.iter().any(|e| !self.direct(e)) {
                        return skip("a nullable tuple of converted elements");
                    }
                }
                for (i, e) in elems.iter().enumerate() {
                    let ev = self.fresh();
                    if *nullable {
                        let surface = self.surface(e)?;
                        let zeros = self.zeros(e)?;
                        pre.push(format!(
                            "let {ev}: {surface} = if ({t} == null) {} else {};",
                            zeros,
                            tuple_at(&t, i, elems.len())
                        ));
                    } else {
                        pre.push(format!("let {ev} = {};", tuple_at(&t, i, elems.len())));
                    }
                    out.extend(self.encode(e, &ev, pre)?);
                }
                out
            }
            Kind::Enum { layout, nullable } => match &layout.shape {
                Shape::Index | Shape::Carrier(_) if !nullable => vec![v.into()],
                Shape::Index => {
                    let name = self.enum_name(layout)?;
                    vec![format!(
                        "(if ({v} is Some<{name}>) ({v}.value as i32) else 0)"
                    )]
                }
                Shape::Carrier(_) => {
                    let name = self.enum_name(layout)?;
                    vec![
                        format!("(if ({v} is Some<{name}>) 1 else 0)"),
                        format!("(if ({v} is Some<{name}>) {v}.value else (0 as {name}))"),
                    ]
                }
                Shape::Payload { slots } => {
                    let f = self.enum_encoder(layout)?;
                    let mut names = Vec::new();
                    for _ in 0..=slots.len() {
                        names.push(self.fresh());
                    }
                    pre.push(format!("let ({}) = {f}({v});", names.join(", ")));
                    names
                }
            },
            // The language provides the function as its handle, which JS
            // calls through the trampoline.
            Kind::Fn {
                provided: Some(_),
                nullable,
                ..
            } => {
                self.trampoline(r)?;
                if *nullable {
                    vec![format!("(if ({v} == null) null else ({v} as anyref))")]
                } else {
                    vec![format!("({v} as anyref)")]
                }
            }
            Kind::Fn { provided: None, .. } => {
                return skip("a JS function the language passes back")
            }
            // An exported class's instance is its handle (§14).
            Kind::Handle { nullable: true, .. } => {
                vec![format!("(if ({v} == null) null else ({v} as anyref))")]
            }
            Kind::Handle { .. } => vec![format!("({v} as anyref)")],
            Kind::Host {
                of: Host::Future { value, error },
                nullable,
            } => {
                let promise = self.future_out(value, error, v)?;
                if *nullable {
                    vec![format!("(if ({v} == null) null else {promise})")]
                } else {
                    vec![promise]
                }
            }
            _ => vec![v.into()],
        })
    }

    /// Whether a value crosses as itself.
    fn direct(&mut self, r: &Repr) -> bool {
        match &r.kind {
            Kind::Scalar(_)
            | Kind::Str { .. }
            | Kind::Vec { .. }
            | Kind::Host { .. }
            | Kind::View {
                lend: Lend::Gc | Lend::Host,
                ..
            } => true,
            Kind::Array { elem, .. } => self.transparent(elem),
            Kind::Enum { layout, nullable } => {
                matches!(layout.shape, Shape::Index | Shape::Carrier(_)) && !nullable
            }
            _ => false,
        }
    }

    /// A value of `r`'s surface type for an absent tuple's elements.
    fn zeros(&mut self, r: &Repr) -> R<String> {
        Ok(match &r.kind {
            Kind::Scalar(s) => zero(*s).into(),
            Kind::Str { nullable: true, .. }
            | Kind::Host { nullable: true, .. }
            | Kind::Host { of: Host::Any, .. } => "null".into(),
            _ => return skip("a nullable tuple of non-nullable references"),
        })
    }

    /// The surface value over the import's results `raws`.
    fn decode(&mut self, r: &Repr, raws: &[String]) -> R<String> {
        Ok(match &r.kind {
            Kind::Unit | Kind::Never => String::new(),
            Kind::NullScalar(s, ScalarNull::Niche(n)) => {
                let x = &raws[0];
                let value = match s {
                    Scalar::Bool => format!("{x} != 0"),
                    _ => format!("{x} as {}", scalar(*s)),
                };
                format!(
                    "(if ({x} == {}) none else some<{}>({value}))",
                    niche_literal(*s, *n),
                    scalar(*s)
                )
            }
            Kind::NullScalar(s, ScalarNull::Present) => format!(
                "(if ({} != 0) some<{}>({}) else none)",
                raws[0],
                scalar(*s),
                raws[1]
            ),
            Kind::Array { elem, nullable, .. } if !self.transparent(elem) => {
                let f = self.array_in(elem)?;
                let x = &raws[0];
                if *nullable {
                    format!(
                        "(if ({x} == null) null else {f}({x} as array<var {}>))",
                        self.elem_raw(elem)?
                    )
                } else {
                    format!("{f}({x})")
                }
            }
            Kind::Tuple {
                elems, nullable, ..
            } => {
                let mut at = 0;
                let mut parts = Vec::new();
                let start = usize::from(*nullable);
                at += start;
                for e in elems {
                    let n = self.raw(e)?.len();
                    parts.push(self.decode(e, &raws[at..at + n])?);
                    at += n;
                }
                let t = tuple_type(&parts);
                if *nullable {
                    format!("(if ({} == 0) null else {t})", raws[0])
                } else {
                    t
                }
            }
            Kind::Enum { layout, nullable } => match &layout.shape {
                Shape::Index | Shape::Carrier(_) if !nullable => raws[0].clone(),
                Shape::Index => {
                    let name = self.enum_name(layout)?;
                    format!(
                        "(if ({x} == 0) none else some<{name}>({x} as {name}))",
                        x = raws[0]
                    )
                }
                Shape::Carrier(_) => {
                    let name = self.enum_name(layout)?;
                    format!(
                        "(if ({} != 0) some<{name}>({}) else none)",
                        raws[0], raws[1]
                    )
                }
                Shape::Payload { .. } => {
                    let f = self.enum_decoder(layout)?;
                    let call = format!("{f}({})", raws.join(", "));
                    match layout.origin {
                        Origin::Nested => call,
                        _ if *nullable => call,
                        _ => format!("({call} as {})", self.enum_name(layout)?),
                    }
                }
            },
            // A JS function, which the language calls through
            // `("tw:call", F)`.
            Kind::Fn {
                provided: None,
                nullable,
                ..
            } => {
                let wrap = self.fn_wrapper(r)?;
                let x = &raws[0];
                if *nullable {
                    format!("(if ({x} == null) null else {wrap}({x} as externref))")
                } else {
                    format!("{wrap}({x})")
                }
            }
            Kind::Fn { .. } => return skip("a language function JS passes back"),
            Kind::Host {
                of: Host::Future { value, error },
                nullable,
            } => self.future_in(value, error, &raws[0], *nullable)?,
            Kind::Handle { nullable, .. } => {
                let t = self.surface(r)?;
                let x = &raws[0];
                if *nullable {
                    let t = t.trim_end_matches(" | null");
                    format!("(if ({x} == null) null else ({x} as {t}))")
                } else {
                    format!("({x} as {t})")
                }
            }
            _ => raws[0].clone(),
        })
    }

    fn uses_async(&mut self) {
        self.uses_promise = true;
        for n in [
            "__tw_await",
            "__tw_await_option",
            "__tw_await_null",
            "__tw_await_null_ref",
            "__tw_promise",
            "__tw_promise_null",
            "__tw_any_in",
            "__tw_any_out",
        ] {
            self.used.insert(n.into());
        }
    }

    /// The Zena type of a future's value, which `get<T>` and `resolve<T>`
    /// carry as itself.
    fn future_value(&mut self, value: &Repr) -> R<String> {
        // A `future<never>` never resolves (the bridge rejects it), so it
        // waits as a `Future<void>`, through `get<unit>`.
        if value.kind == Kind::Never {
            return Ok("void".into());
        }
        if self.names_struct(&value.ty) {
            return skip(UNSPELLED_STRUCT);
        }
        let as_itself = match &value.kind {
            Kind::Array { .. } | Kind::Vec { .. } => false,
            Kind::Unit | Kind::NullScalar(..) | Kind::Str { .. } | Kind::Host { .. } => true,
            _ => self.direct(value) || payload_enum(value).is_some(),
        };
        if !as_itself {
            return skip(format!("a future of `{}`, which is converted", value.ty));
        }
        self.nullable_surface(value)
    }

    /// The Zena future of a payload enum over a JS future: `get` at the
    /// enum's spelling gives its arm and slots, which its decoder reads.
    fn enum_await(&mut self, value: &Repr, layout: &EnumLayout, error: &EnumLayout) -> R<String> {
        let Origin::Err = error.origin else {
            return skip(format!(
                "a future of `{}`, which is converted, rejecting with `{}`",
                value.ty, error.path
            ));
        };
        self.uses_async();
        let name = self.enum_name(layout)?;
        let wait = format!("__tw_await_enum_{name}");
        if self.helper_done.contains(&wait) {
            return Ok(wait);
        }
        let decode = self.enum_decoder(layout)?;
        let Shape::Payload { slots } = &layout.shape else {
            unreachable!()
        };
        let mut wires = String::new();
        let mut vals = String::new();
        for (i, s) in slots.iter().enumerate() {
            let _ = write!(wires, ", {}", wire_type(s)?);
            let _ = write!(vals, ", s{i}");
        }
        let ty = value.erased.as_deref().unwrap_or(&value.ty);
        let get = ts_gen_abi::protocol::future_get(ty, ERR);
        let _ = writeln!(
            self.helpers,
            "@external({}, {}, \"tw, throws:err\")\ndeclare function __tw_future_get_enum_{name}(future: externref): inline (i32, i32{wires});\n\n\
             function __tw_enum_{name}_get(future: externref, completer: Completer<{name}>): boolean {{\n  let (present, arm{vals}) = __tw_future_get_enum_{name}(future);\n  if (present == 0) {{\n    return false;\n  }}\n  completer.complete(({decode}(arm{vals}) as {name}));\n  return true;\n}}\n\n\
             export function {wait}(future: externref): Future<{name}> {{\n  return __tw_await_with<{name}>(\n      future, (f: externref, c: Completer<{name}>): boolean => __tw_enum_{name}_get(f, c), __tw_err_fail);\n}}\n",
            zena_string(&get.module),
            zena_string(&brace_escape(&get.name)),
        );
        self.helper_done.insert(wait.clone());
        Ok(wait)
    }

    /// A future's value as the type argument `get<{T}>` and `resolve<{T}>`
    /// spell.
    fn future_arg(&mut self, value: &Repr) -> R<String> {
        self.with_spelled(true, |g| g.future_value(value))
    }

    /// The Zena future over a JS future `x`.
    fn future_in(
        &mut self,
        value: &Repr,
        error: &EnumLayout,
        x: &str,
        nullable: bool,
    ) -> R<String> {
        let mut future = match payload_enum(value) {
            Some(layout) => format!(
                "{}({x} as externref)",
                self.enum_await(value, layout, error)?
            ),
            None => {
                let t = self.future_arg(value)?;
                self.awaited(error, &t, value.js_null, &format!("{x} as externref"))?
            }
        };
        if bare_any(value) {
            future = format!("__tw_any_in({future})");
        }
        Ok(if nullable {
            format!("(if ({x} == null) null else {future})")
        } else {
            future
        })
    }

    /// The JS future over a Zena future `v`.
    fn future_out(&mut self, value: &Repr, error: &EnumLayout, v: &str) -> R<String> {
        if payload_enum(value).is_some() {
            return skip(format!(
                "a future of `{}`, which is converted, to JS",
                value.ty
            ));
        }
        let t = self.future_arg(value)?;
        let v = if bare_any(value) {
            format!("__tw_any_out({v})")
        } else {
            v.to_string()
        };
        self.promised(error, &t, value.js_null, &v)
    }

    /// Whether `t` is a `T!`, as its [`Repr`] says.
    fn null_only(&self, t: &Type, cx: &Context<'_>, flow: Flow) -> R<bool> {
        Ok(self.repr(t, cx, flow)?.js_null)
    }

    /// The Zena future of a `t` over the JS future `x`. `null` is whether
    /// the value is a `T!` ([`Repr::js_null`]): `t` spells `T?` all the
    /// same, so the future is read at the `T` under it.
    fn awaited(&mut self, error: &EnumLayout, t: &str, null: bool, x: &str) -> R<String> {
        Ok(match (option_arg(t), null) {
            (Some(inner), _) => format!("{}<{inner}>({x})", self.future_option_fn(error, null)?),
            (None, true) => {
                let inner = null_arg(t)?;
                format!("{}<{t}, {inner}>({x})", self.future_null_fns(error)?.0)
            }
            (None, false) => format!("{}<{t}>({x})", self.future_fns(error)?.0),
        })
    }

    /// The JS future over the Zena future `v` of a `t`, with `null` as
    /// [`Self::awaited`] takes it: a `T!`'s none resolves it with `null`.
    fn promised(&mut self, error: &EnumLayout, t: &str, null: bool, v: &str) -> R<String> {
        Ok(if null {
            let inner = null_arg(t)?;
            format!("{}<{t}, {inner}>({v})", self.future_null_fns(error)?.1)
        } else {
            format!("{}<{t}>({v})", self.future_fns(error)?.1)
        })
    }

    /// The layout of a future's rejection enum.
    fn error_of(
        &self,
        error: &ts_gen_abi::ir::Path,
        cx: &Context<'_>,
        flow: Flow,
    ) -> R<std::rc::Rc<EnumLayout>> {
        self.layouts
            .rejection(error, cx, flow)
            .or_else(|e| skip(e.to_string()))
    }

    /// The functions over a future rejecting with `error`: the Zena future
    /// over a JS one, and the JS future over a Zena one. A specific error
    /// enum fails a Zena future with its tag class (§15).
    fn future_fns(&mut self, error: &EnumLayout) -> R<(String, String)> {
        self.uses_async();
        if let Origin::Err = error.origin {
            return Ok(("__tw_await".into(), "__tw_promise".into()));
        }
        let key = format!("futurefns {}", error.path);
        if let Some(n) = self.names.get(&key) {
            let mut n = n.split(' ');
            return Ok((n.next().unwrap().into(), n.next().unwrap().into()));
        }
        if !error
            .arms
            .iter()
            .all(|a| a.payload.len() == 1 && matches!(a.payload[0].ty.as_str(), "str" | "Str"))
        {
            return skip(format!(
                "a future rejecting with `{}`, whose arms aren't `(str)`",
                error.path
            ));
        }
        let class = self.tag_class(error)?;
        let fallback = self.tag_fallback(error);
        let arm = self.tags[&error.path].arm.clone();
        let id = type_ident(&error.path);
        let get_fn = unique(&mut self.used, format!("__tw_future_get_{id}"));
        let error_fn = unique(&mut self.used, format!("__tw_future_error_{id}"));
        let reject_fn = unique(&mut self.used, format!("__tw_future_reject_{id}"));
        let get = unique(&mut self.used, format!("__tw_{id}_get"));
        let fail = unique(&mut self.used, format!("__tw_{id}_fail"));
        let reject = unique(&mut self.used, format!("__tw_{id}_reject"));
        let wait = unique(&mut self.used, format!("__tw_await_{id}"));
        let promise = unique(&mut self.used, format!("__tw_promise_{id}"));
        // `get` throws the tag a member that `throws` the enum does.
        let g = zena_string(&format!("get<{{T}},{}>", error.path));
        let throws = zena_string(&format!("tw, throws:{}", error.path));
        let e = zena_string(&format!("error<{}>", error.path));
        let r = zena_string(&format!("reject<{}>", error.path));
        let _ = writeln!(
            self.helpers,
            "@external(\"tw:future\", {g}, {throws})\ndeclare function {get_fn}<T>(future: externref): inline (i32, T);\n\n\
             @external(\"tw:future\", {e}, \"tw\")\ndeclare function {error_fn}(future: externref): inline (i32, String);\n\n\
             @external(\"tw:future\", {r}, \"tw\")\ndeclare function {reject_fn}(resolver: externref, arm: i32, message: String): void;\n\n\
             function {get}<T>(future: externref, completer: Completer<T>): boolean {{\n  let (present, value) = {get_fn}<T>(future);\n  if (present == 0) {{\n    return false;\n  }}\n  completer.complete(value);\n  return true;\n}}\n\n\
             function {fail}(future: externref): Error {{\n  let (arm, message) = {error_fn}(future);\n  return new {class}(arm as {arm}, message);\n}}\n\n\
             function {reject}(resolver: externref, e: Error): void {{\n  if (e is {class}) {{\n    {reject_fn}(resolver, e.arm as i32, e.message);\n  }} else {{\n    {reject_fn}(resolver, {fallback} as i32, e.message);\n  }}\n}}\n\n\
             export function {wait}<T>(future: externref): Future<T> {{\n  return __tw_await_with<T>(\n      future, (f: externref, c: Completer<T>): boolean => {get}<T>(f, c), {fail});\n}}\n\n\
             export function {promise}<T>(future: Future<T>): externref {{\n  return __tw_promise_with<T>(future, {reject});\n}}\n"
        );
        self.names
            .insert(key, format!("{wait} {promise} {get_fn} {fail} {reject}"));
        Ok((wait, promise))
    }

    /// The functions over a `future<T!, E>` whose operations name the `T!`
    /// (the runtime's `__tw_await_null_ref` and `__tw_promise_null`): the
    /// Zena future over a JS one of a reference, and the JS future over a
    /// Zena one.
    fn future_null_fns(&mut self, error: &EnumLayout) -> R<(String, String)> {
        let (wait, promise) = self.future_fns(error)?;
        if let Origin::Err = error.origin {
            return Ok(("__tw_await_null_ref".into(), "__tw_promise_null".into()));
        }
        let key = format!("futurenullref {}", error.path);
        if let Some(n) = self.names.get(&key) {
            let mut n = n.split(' ');
            return Ok((n.next().unwrap().into(), n.next().unwrap().into()));
        }
        let fns = self.names[&format!("futurefns {}", error.path)].clone();
        let mut fns = fns.split(' ').skip(3);
        let (fail, reject) = (fns.next().unwrap(), fns.next().unwrap());
        let id = type_ident(&error.path);
        let get_fn = unique(&mut self.used, format!("__tw_future_get_null_ref_{id}"));
        let get = unique(&mut self.used, format!("__tw_{id}_get_null_ref"));
        let wait = unique(&mut self.used, format!("{wait}_null_ref"));
        let promise = unique(&mut self.used, format!("{promise}_null"));
        let g = zena_string(&format!("get<{{T}}!,{}>", error.path));
        let throws = zena_string(&format!("tw, throws:{}", error.path));
        let _ = writeln!(
            self.helpers,
            "@external(\"tw:future\", {g}, {throws})\ndeclare function {get_fn}<V, T>(future: externref): inline (i32, V);\n\n\
             function {get}<V, T>(future: externref, completer: Completer<V>): boolean {{\n  let (present, value) = {get_fn}<V, T>(future);\n  if (present == 0) {{\n    return false;\n  }}\n  completer.complete(value);\n  return true;\n}}\n\n\
             export function {wait}<V, T>(future: externref): Future<V> {{\n  return __tw_await_with<V>(\n      future, (f: externref, c: Completer<V>): boolean => {get}<V, T>(f, c), {fail});\n}}\n\n\
             export function {promise}<V, T>(future: Future<V>): externref {{\n  return __tw_promise_null_with<V, T>(future, {reject});\n}}\n"
        );
        self.names.insert(key, format!("{wait} {promise}"));
        Ok((wait, promise))
    }

    /// The Zena future over a JS `future<T?, E>` or, with `null`,
    /// `future<T!, E>`, which reads its none apart from its value (the
    /// runtime's `__tw_await_option` and `__tw_await_null`).
    fn future_option_fn(&mut self, error: &EnumLayout, null: bool) -> R<String> {
        let (wait, _) = self.future_fns(error)?;
        let (probe, suffix, any) = if null {
            ("null", "null", "Any!")
        } else {
            ("any", "option", "Any?")
        };
        if let Origin::Err = error.origin {
            return Ok(format!("__tw_await_{suffix}"));
        }
        let key = format!("future{suffix} {}", error.path);
        if let Some(n) = self.names.get(&key) {
            return Ok(n.clone());
        }
        let fns = self.names[&format!("futurefns {}", error.path)].clone();
        let mut fns = fns.split(' ').skip(2);
        let (get_fn, fail) = (fns.next().unwrap(), fns.next().unwrap());
        let id = type_ident(&error.path);
        let get_any = unique(&mut self.used, format!("__tw_future_get_{probe}_{id}"));
        let get = unique(&mut self.used, format!("__tw_{id}_get_{suffix}"));
        let wait = unique(&mut self.used, format!("{wait}_{suffix}"));
        let g = zena_string(&format!("get<{any},{}>", error.path));
        let throws = zena_string(&format!("tw, throws:{}", error.path));
        let _ = writeln!(
            self.helpers,
            "@external(\"tw:future\", {g}, {throws})\ndeclare function {get_any}(future: externref): inline (i32, externref | null);\n\n\
             function {get}<T>(future: externref, completer: Completer<Option<T>>): boolean {{\n  let (present, any) = {get_any}(future);\n  if (present == 0) {{\n    return false;\n  }}\n  if (any == null) {{\n    completer.complete(none);\n  }} else {{\n    let (_, value) = {get_fn}<T>(future);\n    completer.complete(some<T>(value));\n  }}\n  return true;\n}}\n\n\
             export function {wait}<T>(future: externref): Future<Option<T>> {{\n  return __tw_await_with<Option<T>>(\n      future, (f: externref, c: Completer<Option<T>>): boolean => {get}<T>(f, c), {fail});\n}}\n"
        );
        self.names.insert(key, wait.clone());
        Ok(wait)
    }

    /// A function type's Zena type.
    fn fn_surface(&mut self, sig: &FnLayout) -> R<String> {
        let mut ps = Vec::new();
        for (i, p) in sig.params.iter().enumerate() {
            ps.push(format!("a{i}: {}", self.surface(p)?));
        }
        let r = self.surface(&sig.result)?;
        Ok(format!("({}) => {r}", ps.join(", ")))
    }

    /// The name protocol operations give a function type: its spelling,
    /// less any nullability.
    fn fn_name(r: &Repr) -> String {
        r.fn_name().to_string()
    }

    /// The trampoline of a function type over type parameters, generic in
    /// those it mentions: its export name is templated, so it exports at
    /// each instantiation (`tw:call:fn(Str)->{U}`). A parameter or result
    /// is a type parameter itself or mentions none.
    fn generic_trampoline(&mut self, fun: &FnType, cx: &Context<'_>) -> R<GenericTrampoline> {
        if fun.rest {
            return skip("a generic callback with a rest parameter");
        }
        let whole = Type::Fn(Box::new(fun.clone()));
        let tps: Vec<&str> = cx
            .tparams
            .iter()
            .copied()
            .filter(|t| {
                let mut found = false;
                whole.walk(&mut |x| {
                    found |= matches!(x, Type::Named(r) if r.args.is_empty() && r.path.segments.len() == 1 && r.path.segments[0] == *t);
                });
                found
            })
            .collect();
        let hole = |t: &str| format!("__tw_hole_{t}");
        let holed = whole.map_named(&|r: &TypeRef| match &r.path.segments[..] {
            [n] if r.args.is_empty() && tps.contains(&n.as_str()) => Some(Type::Named(TypeRef {
                path: Path::new(vec![hole(n)]),
                args: Vec::new(),
            })),
            _ => None,
        });
        let mut key = brace_escape(&self.layouts.keys.ty(&holed, cx));
        for t in &tps {
            key = key.replace(&hole(t), &format!("{{{t}}}"));
        }
        if let Some(t) = self.generic_trampolines.get(&key) {
            return Ok(t.clone());
        }
        let bare = |t: &Type| match t {
            Type::Named(r) if r.args.is_empty() && is_tparam(&r.path, cx) => {
                Some(ident(&r.path.segments[0]))
            }
            _ => None,
        };
        let mut params = vec!["env: anyref".to_string()];
        let mut names = vec!["env".to_string()];
        let mut surfaces = Vec::new();
        let mut body = String::new();
        let mut args = Vec::new();
        for (i, p) in fun.params.iter().enumerate() {
            if let Some(t) = bare(p) {
                params.push(format!("p{i}_0: {t}"));
                names.push(format!("p{i}_0"));
                let _ = writeln!(body, "  let a{i}: {t} = p{i}_0;");
                surfaces.push(format!("a{i}: {t}"));
            } else if mentions_tparam(p, cx) {
                // A host type over type parameters crosses as itself.
                let t = self.generic_surface(p, cx)?;
                if t.contains("Future<") {
                    return skip("a future inside a generic callback's parameter");
                }
                params.push(format!("p{i}_0: {t}"));
                names.push(format!("p{i}_0"));
                let _ = writeln!(body, "  let a{i}: {t} = p{i}_0;");
                surfaces.push(format!("a{i}: {t}"));
            } else {
                let repr = self.repr(p, cx, Flow::ToLang)?;
                let raw = self.raw(&repr)?;
                let raws: Vec<String> = (0..raw.len()).map(|j| format!("p{i}_{j}")).collect();
                for (n, t) in raws.iter().zip(&raw) {
                    params.push(format!("{n}: {t}"));
                    names.push(n.clone());
                }
                let surface = self.surface(&repr)?;
                let _ = writeln!(
                    body,
                    "  let a{i}: {surface} = {};",
                    self.decode(&repr, &raws)?
                );
                surfaces.push(format!("a{i}: {surface}"));
            }
            args.push(format!("a{i}"));
        }
        let call = format!("f({})", args.join(", "));
        let (result, result_surface) = if fun.result == Type::Unit {
            let _ = writeln!(body, "  {call};\n  __tw_entered();");
            ("void".to_string(), "void".to_string())
        } else if let Some(t) = bare(&fun.result) {
            let _ = writeln!(
                body,
                "  let result: {t} = {call};\n  __tw_entered();\n  return result;"
            );
            (t.clone(), t)
        } else if let (Type::Future(v, e), true) = (&fun.result, mentions_tparam(&fun.result, cx)) {
            // A future of a type parameter settles a JS promise at the
            // instantiation.
            let inner = self.generic_surface(v, cx)?;
            if inner.contains("Future<") {
                return skip("a future inside a generic callback's result");
            }
            let t = self.generic_surface(&fun.result, cx)?;
            let error = self.error_of(e, cx, Flow::ToJs)?;
            let null = self.null_only(v, cx, Flow::ToJs)?;
            let promise = self.promised(&error, &inner, null, "result")?;
            let _ = writeln!(
                body,
                "  let result: {t} = {call};\n  let promise = {promise};\n  __tw_entered();\n  return promise;"
            );
            ("externref".to_string(), t)
        } else if mentions_tparam(&fun.result, cx) {
            let t = self.generic_surface(&fun.result, cx)?;
            if t.contains("Future<") {
                return skip("a future inside a generic callback's result");
            }
            let _ = writeln!(
                body,
                "  let result: {t} = {call};\n  __tw_entered();\n  return result;"
            );
            (t.clone(), t)
        } else {
            let repr = self.repr(&fun.result, cx, Flow::ToJs)?;
            let raw = self.raw(&repr)?;
            let surface = self.surface(&repr)?;
            let _ = writeln!(body, "  let result: {surface} = {call};\n  __tw_entered();");
            let mut pre = Vec::new();
            let enc = self.encode(&repr, "result", &mut pre)?;
            for st in pre {
                let _ = writeln!(body, "  {st}");
            }
            let _ = match &enc[..] {
                [one] => writeln!(body, "  return {one};"),
                _ => writeln!(body, "  return ({});", enc.join(", ")),
            };
            let raw = match &raw[..] {
                [one] => one.clone(),
                _ => format!("inline ({})", raw.join(", ")),
            };
            (raw, surface)
        };
        let ft = format!("({}) => {result_surface}", surfaces.join(", "));
        let body = format!("  let f = env as {ft};\n{body}");
        let (option, body) = match &fun.throws {
            Some(path) => {
                let layout = self
                    .layouts
                    .enum_of(path, cx, Flow::ToJs)
                    .or_else(|e| skip(e.to_string()))?;
                (
                    format!("tw, throws:{}", layout.path),
                    self.rethrowing(&layout, &body)?,
                )
            }
            None => ("tw".to_string(), body),
        };
        let name = unique(&mut self.used, "__tw_trampoline".into());
        self.helper_done.insert(format!("tramp {key}"));
        let targs: Vec<String> = tps.iter().map(|t| ident(t)).collect();
        let targs = format!("<{}>", targs.join(", "));
        let _ = writeln!(
            self.helpers,
            "@export({}, {})\nexport function {name}{targs}({}): {result} {{\n{body}}}\n",
            zena_string(&ts_gen_abi::protocol::call_export(&key)),
            zena_string(&option),
            params.join(", ")
        );
        let t = GenericTrampoline {
            surface: ft,
            keep: format!(
                "if (false) {{ let keep = ({}): {result} => {name}{targs}({}); }}",
                params.join(", "),
                names.join(", ")
            ),
        };
        self.generic_trampolines.insert(key, t.clone());
        Ok(t)
    }

    /// The export `tw:call:F` JS calls a language function of type `F`
    /// through, its handle the function itself (§18).
    fn trampoline(&mut self, r: &Repr) -> R<()> {
        let key = format!("tramp {}", Self::fn_name(r));
        // Marked first, so a callback type that names itself ends.
        if !self.helper_done.insert(key.clone()) {
            return Ok(());
        }
        let built = self.build_trampoline(r);
        if built.is_err() {
            // No export was written, so each member taking the type skips.
            self.helper_done.remove(&key);
        }
        built
    }

    fn build_trampoline(&mut self, r: &Repr) -> R<()> {
        let f = Self::fn_name(r);
        let Kind::Fn { sig: layout, .. } = &r.kind else {
            unreachable!()
        };
        let ft = self.fn_surface(layout)?;
        let sig = self.layouts.fn_op(r).map_err(|e| Skip(e.to_string()))?;
        let mut params = vec!["env: anyref".to_string()];
        let mut body = format!(
            "  let f = env as {ft};
"
        );
        let mut args = Vec::new();
        for p in &sig.params {
            let Pos::Param(i) = p.role else { continue };
            let raw = self.raw(&p.repr)?;
            let raws: Vec<String> = (0..raw.len()).map(|j| format!("p{i}_{j}")).collect();
            for (n, t) in raws.iter().zip(&raw) {
                params.push(format!("{n}: {t}"));
            }
            let surface = self.surface(&p.repr)?;
            let _ = writeln!(
                body,
                "  let a{i}: {surface} = {};",
                self.decode(&p.repr, &raws)?
            );
            args.push(format!("a{i}"));
        }
        let call = format!("f({})", args.join(", "));
        let result = match sig.results.first() {
            None => {
                let _ = writeln!(body, "  {call};\n  __tw_entered();");
                "void".to_string()
            }
            Some(p) if matches!(p.repr.kind, Kind::Never) => {
                let _ = writeln!(body, "  {call};");
                "never".to_string()
            }
            Some(p) => {
                let raw = self.raw(&p.repr)?;
                let surface = self.surface(&p.repr)?;
                let _ = writeln!(body, "  let result: {surface} = {call};\n  __tw_entered();");
                let mut pre = Vec::new();
                let enc = self.encode(&p.repr, "result", &mut pre)?;
                for st in pre {
                    let _ = writeln!(body, "  {st}");
                }
                let _ = match &enc[..] {
                    [one] => writeln!(body, "  return {one};"),
                    _ => writeln!(body, "  return ({});", enc.join(", ")),
                };
                match &raw[..] {
                    [one] => one.clone(),
                    _ => format!("inline ({})", raw.join(", ")),
                }
            }
        };
        let (option, body) = match &sig.throws {
            Some(layout) => (
                format!("tw, throws:{}", layout.path),
                self.rethrowing(layout, &body)?,
            ),
            None => ("tw".to_string(), body),
        };
        let name = unique(&mut self.used, "__tw_trampoline".into());
        let _ = writeln!(
            self.helpers,
            "@export({}, {})\nexport function {name}({}): {result} {{\n{body}}}\n",
            zena_string(&brace_escape(&ts_gen_abi::protocol::call_export(&f))),
            zena_string(&option),
            params.join(", ")
        );
        Ok(())
    }

    /// A function wrapping a JS function of type `F` as a Zena function,
    /// which calls it through `("tw:call", F)` (§18).
    fn fn_wrapper(&mut self, r: &Repr) -> R<String> {
        let f = Self::fn_name(r);
        let key = format!("fnwrap {f}");
        if let Some(n) = self.names.get(&key) {
            return Ok(n.clone());
        }
        let Kind::Fn { sig: layout, .. } = &r.kind else {
            unreachable!()
        };
        let ft = self.fn_surface(layout)?;
        let sig = self.layouts.fn_op(r).map_err(|e| Skip(e.to_string()))?;
        let mut raw_params = vec!["p0: externref".to_string()];
        let mut params = Vec::new();
        let mut pre = Vec::new();
        let mut args = vec!["f".to_string()];
        for p in &sig.params {
            let Pos::Param(i) = p.role else { continue };
            for t in self.raw(&p.repr)? {
                raw_params.push(format!("p{}: {t}", raw_params.len()));
            }
            params.push(format!("a{i}: {}", self.surface(&p.repr)?));
            args.extend(self.encode(&p.repr, &format!("a{i}"), &mut pre)?);
        }
        let (raw_result, result, decode) = match sig.results.first() {
            None => ("void".to_string(), "void".to_string(), None),
            Some(p) => {
                let raw = self.raw(&p.repr)?;
                let raws: Vec<String> = (0..raw.len()).map(|i| format!("r{i}")).collect();
                let raw_result = match &raw[..] {
                    [one] => one.clone(),
                    _ => format!("inline ({})", raw.join(", ")),
                };
                (
                    raw_result,
                    self.surface(&p.repr)?,
                    Some((raws.clone(), self.decode(&p.repr, &raws)?)),
                )
            }
        };
        let option = match &sig.throws {
            Some(layout) => {
                self.tag_class(layout)?;
                format!("tw, throws:{}", layout.path)
            }
            None => "tw".to_string(),
        };
        let import = unique(&mut self.used, "__tw_call".into());
        let _ = writeln!(
            self.externs,
            "@external(\"tw:call\", {}, {})\ndeclare function {import}({}): {raw_result};\n",
            zena_string(&brace_escape(&f)),
            zena_string(&option),
            raw_params.join(", ")
        );
        let name = unique(&mut self.used, "__tw_fn".into());
        self.names.insert(key, name.clone());
        let invoke = format!("{import}({})", args.join(", "));
        let mut body = String::new();
        for st in pre {
            let _ = writeln!(body, "    {st}");
        }
        match decode {
            None => {
                let _ = writeln!(body, "    {invoke};");
            }
            Some((raws, d)) => {
                if raws.len() == 1 {
                    let _ = writeln!(body, "    let r0 = {invoke};");
                } else {
                    let _ = writeln!(body, "    let ({}) = {invoke};", raws.join(", "));
                }
                let _ = writeln!(body, "    return {d};");
            }
        }
        let _ = writeln!(
            self.helpers,
            "export function {name}(f: externref): {ft} {{\n  return ({}): {result} => {{\n{body}  }};\n}}\n",
            params.join(", "),
        );
        Ok(name)
    }

    /// The surface value of one payload value over its slot values, which
    /// are typed by their slot's wire type rather than the value's own.
    fn slot_value(&mut self, p: &Repr, vals: &[String]) -> R<String> {
        Ok(match &p.kind {
            Kind::Tuple {
                elems,
                nullable: false,
                ..
            } => {
                let mut parts = Vec::new();
                let mut at = 0;
                for e in elems {
                    let n = self.layouts.wire(e).map_err(|e| Skip(e.to_string()))?.len();
                    parts.push(self.slot_value(e, &vals[at..at + n])?);
                    at += n;
                }
                tuple_type(&parts)
            }
            Kind::Scalar(Scalar::Bool) => format!("{} != 0", vals[0]),
            Kind::Scalar(s) => {
                if matches!(layout::carrier_of(*s), ValType::I32) && *s != Scalar::I32 {
                    format!("{} as {}", vals[0], scalar(*s))
                } else {
                    vals[0].clone()
                }
            }
            Kind::Str {
                nullable: false, ..
            } => format!("String.fromHandle({} as externref)", vals[0]),
            Kind::Str { nullable: true, .. } => format!(
                "(if ({x} == null) null else String.fromHandle({x} as externref))",
                x = vals[0]
            ),
            Kind::Host {
                of: Host::Future { value, error },
                nullable,
            } => self.future_in(value, error, &vals[0], *nullable)?,
            // A JS function, called through `("tw:call", F)`.
            Kind::Fn {
                provided: None,
                nullable,
                ..
            } => {
                let wrap = self.fn_wrapper(p)?;
                let x = &vals[0];
                if *nullable {
                    format!("(if ({x} == null) null else {wrap}({x} as externref))")
                } else {
                    format!("{wrap}({x} as externref)")
                }
            }
            Kind::Host { of: Host::Any, .. } => vals[0].clone(),
            Kind::Host { nullable, .. } => {
                let t = self.surface(&Repr {
                    ty: p.ty.clone(),
                    erased: p.erased.clone(),
                    kind: match &p.kind {
                        Kind::Host { of, .. } => Kind::Host {
                            of: of.clone(),
                            nullable: false,
                        },
                        _ => unreachable!(),
                    },
                    js_null: false,
                })?;
                if *nullable {
                    format!("(if ({x} == null) null else {x} as {t})", x = vals[0])
                } else {
                    format!("({} as {t})", vals[0])
                }
            }
            Kind::Vec { elem, nullable, .. } => {
                let t = format!("FixedArray<{}>", vec_elem(*elem));
                if *nullable {
                    format!("({} as {t} | null)", vals[0])
                } else {
                    format!("({} as {t})", vals[0])
                }
            }
            Kind::Array { elem, nullable, .. } if !self.transparent(elem) => {
                let f = self.array_in(elem)?;
                let t = format!("array<var {}>", self.elem_raw(elem)?);
                if *nullable {
                    format!("(if ({x} == null) null else {f}({x} as {t}))", x = vals[0])
                } else {
                    format!("{f}({} as {t})", vals[0])
                }
            }
            Kind::Enum { layout, nullable } if matches!(layout.shape, Shape::Index) => {
                let name = self.enum_name(layout)?;
                if *nullable {
                    format!(
                        "(if ({x} == 0) none else some<{name}>({x} as {name}))",
                        x = vals[0]
                    )
                } else {
                    format!("({} as {name})", vals[0])
                }
            }
            Kind::Enum { layout, nullable } if matches!(layout.shape, Shape::Payload { .. }) => {
                let f = self.enum_decoder(layout)?;
                let name = self.enum_name(layout)?;
                let decoded = format!("{f}({})", vals.join(", "));
                if *nullable {
                    decoded
                } else {
                    format!("({decoded} as {name})")
                }
            }
            _ => return skip(format!("`{}` payloads", p.ty)),
        })
    }

    /// The slot values of one payload value `v`, after the statements it
    /// pushes to `pre`.
    fn slot_values(&mut self, p: &Repr, v: &str, pre: &mut Vec<String>) -> R<Vec<String>> {
        Ok(match &p.kind {
            Kind::Scalar(Scalar::Bool) => vec![format!("(if ({v}) 1 else 0)")],
            Kind::Scalar(s) => {
                if matches!(layout::carrier_of(*s), ValType::I32) && *s != Scalar::I32 {
                    vec![format!("({v} as i32)")]
                } else {
                    vec![v.into()]
                }
            }
            Kind::Str {
                nullable: false, ..
            } => vec![format!("{v}.handle")],
            Kind::Str { nullable: true, .. } => {
                vec![format!("(if ({v} == null) null else {v}.handle)")]
            }
            Kind::Host {
                of: Host::Future { value, error },
                nullable,
            } => {
                let promise = self.future_out(value, error, v)?;
                if *nullable {
                    vec![format!("(if ({v} == null) null else {promise})")]
                } else {
                    vec![promise]
                }
            }
            // A function the language provides is its handle (§18).
            Kind::Fn {
                provided: Some(_),
                nullable,
                ..
            } => {
                self.trampoline(p)?;
                if *nullable {
                    vec![format!("(if ({v} == null) null else ({v} as anyref))")]
                } else {
                    vec![format!("({v} as anyref)")]
                }
            }
            Kind::Host { of: Host::Any, .. } => vec![v.into()],
            Kind::Host { .. } => vec![format!("({v} as externref)")],
            Kind::Vec { elem, .. }
            | Kind::View {
                elem,
                lend: Lend::Gc | Lend::Host,
                ..
            } => vec![format!("({v} as array<var {}>)", vec_elem(*elem))],
            // A tuple's slots are its elements'.
            Kind::Tuple {
                elems,
                nullable: false,
                ..
            } => {
                let mut out = Vec::new();
                for (i, e) in elems.iter().enumerate() {
                    out.extend(self.slot_values(e, &tuple_at(v, i, elems.len()), pre)?);
                }
                out
            }
            Kind::Array { elem, nullable, .. } if !self.transparent(elem) => {
                let f = self.array_out(elem)?;
                if *nullable {
                    vec![format!("(if ({v} == null) null else {f}({v}))")]
                } else {
                    vec![format!("{f}({v})")]
                }
            }
            Kind::Enum { layout, nullable } if matches!(layout.shape, Shape::Index) => {
                let name = self.enum_name(layout)?;
                if *nullable {
                    vec![format!(
                        "(if ({v} is Some<{name}>) ({v}.value as i32) else 0)"
                    )]
                } else {
                    vec![format!("({v} as i32)")]
                }
            }
            // A payload enum's slots are its arm and its own slots.
            Kind::Enum { layout, .. } if matches!(layout.shape, Shape::Payload { .. }) => {
                let f = self.enum_encoder(layout)?;
                let Shape::Payload { slots } = &layout.shape else {
                    unreachable!()
                };
                let names: Vec<String> = (0..=slots.len()).map(|_| self.fresh()).collect();
                pre.push(format!("let ({}) = {f}({v});", names.join(", ")));
                names
            }
            _ => return skip(format!("`{}` payloads", p.ty)),
        })
    }

    /// `__<Enum>_decode(arm, slots…)`: the enum value over its wire, null
    /// for arm 0.
    fn enum_decoder(&mut self, layout: &EnumLayout) -> R<String> {
        let (fname, surface) = match layout.origin {
            Origin::Nested => {
                let inner = self.surface(&layout.arms[1].payload[0])?;
                (
                    format!("__nested_{}_decode", type_ident(&layout.path)),
                    format!("Option<{inner}>"),
                )
            }
            Origin::Err => return skip("`err` values"),
            Origin::Decl(_) => {
                let name = self.enum_name(layout)?;
                (format!("__{name}_decode"), format!("{name} | null"))
            }
        };
        if self.helper_done.contains(&fname) {
            return Ok(fname);
        }
        let Shape::Payload { slots } = &layout.shape else {
            unreachable!()
        };
        let mut params = vec!["arm: i32".to_string()];
        for (i, s) in slots.iter().enumerate() {
            params.push(format!("s{i}: {}", wire_type(s)?));
        }
        let mut body = String::new();
        let enum_name = match layout.origin {
            Origin::Decl(_) => Some(self.enum_name(layout)?),
            _ => None,
        };
        let mut fallback = None;
        for a in &layout.arms {
            let mut vals = Vec::new();
            let mut at = 0;
            for p in &a.payload {
                let n = self.layouts.wire(p).map_err(|e| Skip(e.to_string()))?.len();
                let pv: Vec<String> = a.slots[at..at + n]
                    .iter()
                    .map(|s| format!("s{s}"))
                    .collect();
                vals.push(self.slot_value(p, &pv)?);
                at += n;
            }
            let value = match &enum_name {
                None if a.payload.is_empty() => "none".to_string(),
                None => format!("some<{}>({})", self.surface(&a.payload[0])?, vals[0]),
                Some(e) => {
                    let case = self.arm_class(e, a);
                    format!("new {case}({})", vals.join(", "))
                }
            };
            if a.fallback {
                fallback = Some(value);
                continue;
            }
            let _ = writeln!(body, "  if (arm == {}) {{ return {value}; }}", a.index);
        }
        let last = match (fallback, &layout.origin) {
            (Some(v), _) => v,
            (None, Origin::Nested) => "none".into(),
            (None, _) => "null".into(),
        };
        let _ = writeln!(body, "  return {last};");
        self.helper_done.insert(fname.clone());
        let _ = writeln!(
            self.helpers,
            "export function {fname}({}): {surface} {{\n{body}}}\n",
            params.join(", ")
        );
        Ok(fname)
    }

    /// `__<Enum>_encode(v)`: the arm and slots of an enum value, arm 0 for
    /// null.
    fn enum_encoder(&mut self, layout: &EnumLayout) -> R<String> {
        let Shape::Payload { slots } = &layout.shape else {
            unreachable!()
        };
        let (fname, surface) = match layout.origin {
            Origin::Nested => {
                let inner = self.surface(&layout.arms[1].payload[0])?;
                (
                    format!("__nested_{}_encode", type_ident(&layout.path)),
                    format!("Option<{inner}>"),
                )
            }
            Origin::Err => return skip("`err` values"),
            Origin::Decl(_) => {
                let name = self.enum_name(layout)?;
                (format!("__{name}_encode"), format!("{name} | null"))
            }
        };
        if self.helper_done.contains(&fname) {
            return Ok(fname);
        }
        let mut wires = vec!["i32".to_string()];
        for s in slots {
            wires.push(wire_type(s)?);
        }
        let zeros: Vec<&str> = slots.iter().map(slot_zero).collect();
        let tuple = |arm: i64, vals: &[(usize, String)]| {
            let mut all: Vec<String> = zeros.iter().map(|z| z.to_string()).collect();
            for (s, v) in vals {
                all[*s] = v.clone();
            }
            format!("({}, {})", arm, all.join(", "))
        };
        let mut body = String::new();
        let enum_name = match layout.origin {
            Origin::Decl(_) => Some(self.enum_name(layout)?),
            _ => None,
        };
        if enum_name.is_some() {
            let _ = writeln!(body, "  if (v == null) {{ return {}; }}", tuple(0, &[]));
        }
        for a in &layout.arms {
            let mut vals = Vec::new();
            let mut pre = Vec::new();
            let mut at = 0;
            let (test, bind) = match &enum_name {
                None if a.payload.is_empty() => ("v is None".to_string(), None),
                None => {
                    let inner = self.surface(&a.payload[0])?;
                    (format!("v is Some<{inner}>"), Some("v.value".to_string()))
                }
                Some(e) => {
                    let case = self.arm_class(e, a);
                    (format!("v is {case}"), Some(format!("(v as {case})")))
                }
            };
            for (i, p) in a.payload.iter().enumerate() {
                let n = self.layouts.wire(p).map_err(|e| Skip(e.to_string()))?.len();
                let pv = match (&enum_name, &bind) {
                    (None, Some(b)) => b.clone(),
                    (Some(_), Some(b)) => format!("{b}.{}", field_name(i, a.payload.len())),
                    _ => unreachable!(),
                };
                let encoded = self.slot_values(p, &pv, &mut pre)?;
                for (j, e) in encoded.into_iter().enumerate() {
                    vals.push((a.slots[at + j], e));
                }
                at += n;
            }
            let pre: String = pre.iter().map(|p| format!(" {p}")).collect();
            let _ = writeln!(
                body,
                "  if ({test}) {{{pre} return {}; }}",
                tuple(a.index, &vals)
            );
        }
        let _ = writeln!(body, "  return {};", tuple(0, &[]));
        self.helper_done.insert(fname.clone());
        let _ = writeln!(
            self.helpers,
            "export function {fname}(v: {surface}): inline ({}) {{\n{body}}}\n",
            wires.join(", ")
        );
        Ok(fname)
    }

    /// `arr<str>` and narrow-scalar `arr<T>` out of the bridge: an element-wise
    /// copy.
    fn array_in(&mut self, elem: &Repr) -> R<String> {
        let raw = self.elem_raw(elem)?;
        let surface = self.surface(elem)?;
        let fname = format!("__{}_array_in", type_ident(&elem.ty));
        // A payload enum has no value to fill a fresh array with, so its
        // elements map into one.
        if let Kind::Enum { layout, .. } = &elem.kind {
            if !i32_enum(layout) && !self.helper_done.contains(&fname) {
                let f = self.enum_decoder(layout)?;
                let fields = raw.strip_suffix(" | null").unwrap_or(&raw).to_string();
                let Shape::Payload { slots } = &layout.shape else {
                    unreachable!()
                };
                let n = slots.len() + 1;
                let vs: Vec<String> = (0..n).map(|i| format!("t[{i}]")).collect();
                self.helper_done.insert(fname.clone());
                let _ = writeln!(
                    self.helpers,
                    "export function {fname}(a: array<var {raw}>): FixedArray<{surface}> {{\n  \
                     return (a as FixedArray<{raw}>).map<{surface}>((e: {raw}, i: i32, s: FixedArray<{raw}>): {surface} => {{\n    \
                     let t = e as {fields};\n    \
                     return {f}({}) as {surface};\n  }});\n}}\n",
                    vs.join(", ")
                );
            }
            if !i32_enum(layout) {
                return Ok(fname);
            }
        }
        if !self.helper_done.contains(&fname) {
            // The value's statements, if any, and the value.
            let (init, pre, conv) = match &elem.kind {
                Kind::Str {
                    nullable: false, ..
                } => (
                    "''".to_string(),
                    String::new(),
                    "String.fromHandle(e as externref)".to_string(),
                ),
                Kind::Str { nullable: true, .. } => (
                    "null".to_string(),
                    String::new(),
                    "if (e == null) null else String.fromHandle(e as externref)".to_string(),
                ),
                Kind::Scalar(Scalar::Bool) => ("false".into(), String::new(), "e != 0".into()),
                Kind::Scalar(s) => (
                    zero(*s).into(),
                    String::new(),
                    format!("e as {}", scalar(*s)),
                ),
                Kind::Enum { layout, .. } => {
                    let name = self.enum_name(layout)?;
                    (
                        format!("(0 as {name})"),
                        String::new(),
                        format!("e as {name}"),
                    )
                }
                Kind::Tuple { elems, .. } => {
                    let fields = raw.strip_suffix(" | null").unwrap_or(&raw).to_string();
                    let mut parts = Vec::new();
                    for (i, e) in elems.iter().enumerate() {
                        parts.push(self.slot_value(e, &[format!("t[{i}]")])?);
                    }
                    (
                        self.elem_zero(elem)?,
                        format!("let t = e as {fields};\n    "),
                        format!("({})", parts.join(", ")),
                    )
                }
                _ => return skip(format!("`{}` elements of an `arr<T>`", elem.ty)),
            };
            self.helper_done.insert(fname.clone());
            let _ = writeln!(
                self.helpers,
                "export function {fname}(a: array<var {raw}>): FixedArray<{surface}> {{\n  \
                 let out = new FixedArray<{surface}>(a.length, {init});\n  \
                 for (var i = 0; i < a.length; i += 1) {{\n    let e = a[i];\n    {pre}out[i] = {conv};\n  }}\n  \
                 return out;\n}}\n"
            );
        }
        Ok(fname)
    }

    fn array_out(&mut self, elem: &Repr) -> R<String> {
        let raw = self.elem_raw(elem)?;
        let surface = self.surface(elem)?;
        let fname = format!("__{}_array_out", type_ident(&elem.ty));
        if !self.helper_done.contains(&fname) {
            // The value's statements, if any, and the value.
            let (init, pre, conv) = match &elem.kind {
                Kind::Str {
                    nullable: false, ..
                } => ("null".to_string(), String::new(), "e.handle".to_string()),
                Kind::Str { nullable: true, .. } => (
                    "null".to_string(),
                    String::new(),
                    "if (e == null) null else e.handle".to_string(),
                ),
                Kind::Scalar(Scalar::Bool) => ("0".into(), String::new(), "if (e) 1 else 0".into()),
                Kind::Enum { layout, .. } if !i32_enum(layout) => {
                    let f = self.enum_encoder(layout)?;
                    let Shape::Payload { slots } = &layout.shape else {
                        unreachable!()
                    };
                    let vs: Vec<String> = (0..=slots.len()).map(|i| format!("s{i}")).collect();
                    (
                        "null".into(),
                        format!("let ({}) = {f}(e);\n    ", vs.join(", ")),
                        format!("({})", vs.join(", ")),
                    )
                }
                Kind::Scalar(_) | Kind::Enum { .. } => {
                    ("0".into(), String::new(), "e as i32".into())
                }
                Kind::Tuple { elems, .. } => {
                    let mut parts = Vec::new();
                    let mut lets = String::new();
                    for (i, e) in elems.iter().enumerate() {
                        if let Kind::Host { of: Host::Any, .. } = e.kind {
                            parts.push(format!("e[{i}]"));
                            continue;
                        }
                        // A null test narrows a local, and not an element.
                        let nullable = matches!(e.kind, Kind::Str { nullable: true, .. });
                        let at = match nullable {
                            true => {
                                let _ = write!(lets, "let e{i} = e[{i}];\n    ");
                                format!("e{i}")
                            }
                            false => format!("e[{i}]"),
                        };
                        let mut pre = Vec::new();
                        let ([v], true) =
                            (&self.slot_values(e, &at, &mut pre)?[..], pre.is_empty())
                        else {
                            return skip(format!("`{}` elements of an `arr<T>`", elem.ty));
                        };
                        parts.push(v.clone());
                    }
                    ("null".into(), lets, format!("({})", parts.join(", ")))
                }
                _ => return skip(format!("`{}` elements of an `arr<T>`", elem.ty)),
            };
            self.helper_done.insert(fname.clone());
            let _ = writeln!(
                self.helpers,
                "export function {fname}(a: FixedArray<{surface}>): array<var {raw}> {{\n  \
                 let out = new FixedArray<{raw}>(a.length, {init});\n  \
                 for (var i = 0; i < a.length; i += 1) {{\n    let e = a[i];\n    {pre}out[i] = {conv};\n  }}\n  \
                 return out as array<var {raw}>;\n}}\n"
            );
        }
        Ok(fname)
    }
}

mod layout {
    pub use ts_gen_abi::layout::carrier as carrier_of;
}

#[derive(Default)]
struct Accessor {
    is_static: bool,
    get: Option<(String, String, Option<String>)>,
    /// Parameter name and type, body, and whether it takes no value (a
    /// constant-argument setter like `set signalWithNull()`).
    sets: Vec<(String, String, String, bool)>,
}

/// A constant (IR.md §6) as `head name: T = value;`: a `let`, or a class's
/// static field. Its value is a literal of its type, a float's written out
/// in full, since Zena reads no exponent.
fn emit_const(out: &mut String, pad: &str, head: &str, name: &str, k: &Constant<'_>) {
    let float = |s| matches!(s, Scalar::F16 | Scalar::F32 | Scalar::F64);
    let value = match (k.ty, k.value) {
        (Type::Scalar(Scalar::Bool), _) => None,
        (Type::Scalar(s), Literal::Int(n)) if float(*s) => Some(format!("{n}.0")),
        (Type::Scalar(_), Literal::Int(n)) => Some(n.to_string()),
        (Type::Scalar(s), Literal::Float(f)) if float(*s) => {
            let digits = f.0.to_string();
            let point = if digits.contains('.') { "" } else { ".0" };
            Some(digits + point)
        }
        _ => None,
    };
    let (Type::Scalar(s), Some(value)) = (k.ty, value) else {
        let _ = writeln!(
            out,
            "{pad}// skipped const {}: no number of a number type",
            k.name
        );
        return;
    };
    if let Some(d) = doc_of(&k.member.meta) {
        push_doc(out, pad, &d);
    }
    let _ = writeln!(out, "{pad}{head} {name}: {} = {value};", scalar(*s));
}

/// A way to reach an accessor: its parameters, result and access.
type Reach = (Vec<(String, String)>, String, String);

/// Emits an accessor and its unpaired setters, and returns how to reach
/// each: its parameters, result and access (`.name`, `.name = v`,
/// `.setName(v)`).
/// `name` is the accessor's Zena name.
fn emit_accessor(
    out: &mut String,
    name: &str,
    a: Accessor,
    sigs: &mut HashSet<String>,
    reserved: &HashSet<String>,
    ints: &HashSet<String>,
) -> Vec<Reach> {
    let mut reach = Vec::new();
    let stat = if a.is_static { "static " } else { "" };
    let mut sets = a.sets;
    let mut paired = None;
    let get = a.get;
    if let Some((ty, _, _)) = &get {
        if let Some(i) = sets.iter().position(|s| !s.3 && &s.1 == ty) {
            paired = Some(sets.remove(i));
        }
    }
    if let Some((ty, get, doc)) = get {
        reach.push((Vec::new(), ty.clone(), format!(".{name}")));
        if let Some((pn, pt, _, _)) = &paired {
            reach.push((
                vec![(pn.clone(), pt.clone())],
                "void".into(),
                format!(".{name} = {pn}"),
            ));
        }
        if let Some(d) = doc {
            push_doc(out, "  ", &d);
        }
        let _ = writeln!(
            out,
            "  {stat}{name}: {ty} {{\n    get {{\n{}    }}",
            indent(&get)
        );
        if let Some((pn, _, body, _)) = paired {
            let _ = writeln!(out, "    set({pn}) {{\n{}    }}", indent(&body));
        }
        out.push_str("  }\n");
    }
    // A setter whose type differs from the getter's, or with no getter, is
    // a method: an accessor has one type.
    for (pn, pt, body, none) in sets {
        let params = if none { vec![] } else { vec![(pn, pt)] };
        let m = overload_name(
            sigs,
            reserved,
            ints,
            a.is_static,
            &ident(&format!("set{}", upper_first(name))),
            &params,
        );
        let _ = writeln!(
            out,
            "  {stat}{m}({}): void {{\n{body}  }}",
            param_list(&params)
        );
        reach.push((
            params.clone(),
            "void".into(),
            format!(".{m}({})", arg_names(&params)),
        ));
    }
    reach
}

/// The keys of the members `entries` leaves to their arm variants.
fn left_to_arms<'k>(entries: &[(&'k Keyed<'_>, Option<Arm>)]) -> HashSet<&'k str> {
    let whole: HashSet<&str> = entries
        .iter()
        .filter(|(_, arm)| arm.is_none())
        .map(|(k, _)| k.key.as_str())
        .collect();
    let keys = entries.iter().map(|(k, _)| k.key.as_str());
    keys.filter(|k| !whole.contains(k)).collect()
}

/// `base`, or where an overload of it already has `params`' types, the
/// first numbered name that hasn't and isn't `reserved`. Zena tells no two
/// of its `enum`s (`ints`) apart in an overload, so they are one type
/// there, and an overload taken apart by them alone is named for them
/// first (`toPrimitiveHintString`).
fn overload_name(
    sigs: &mut HashSet<String>,
    reserved: &HashSet<String>,
    ints: &HashSet<String>,
    is_static: bool,
    base: &str,
    params: &[(String, String)],
) -> String {
    let types: Vec<&str> = params
        .iter()
        .map(|(_, t)| match ints.contains(t) {
            true => "enum",
            false => t.as_str(),
        })
        .collect();
    let enums: String = params
        .iter()
        .filter(|(_, t)| ints.contains(t))
        .map(|(_, t)| upper_first(t))
        .collect();
    let mut taken = |name: &str| {
        name != base && reserved.contains(name)
            || !sigs.insert(format!("{is_static}|{name}|{}", types.join(",")))
    };
    if !taken(base) {
        return base.to_string();
    }
    let named = format!("{base}{enums}");
    if !enums.is_empty() && !taken(&named) {
        return named;
    }
    let mut n = 2;
    loop {
        let name = format!("{base}{n}");
        if !taken(&name) {
            return name;
        }
        n += 1;
    }
}

fn indent(s: &str) -> String {
    s.lines().map(|l| format!("  {l}\n")).collect()
}

/// A canonical spelling as one `UpperCamel` word: `Tuple<str,f64>` is
/// `TupleStrF64`.
fn upper_camel(s: &str) -> String {
    s.split(|c: char| !(c.is_alphanumeric() || matches!(c, '?' | '!' | '[')))
        .map(|w| {
            upper_first(
                &w.replace("[", "Array")
                    .replace('!', "Null")
                    .replace('?', "Opt"),
            )
        })
        .collect()
}

fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// The statements of a wrapper: its conversions, the call, and the
/// conversion of the result.
fn wrapper_body(call: &Call, invoke: &str, pad: &str) -> String {
    let mut s = String::new();
    for p in &call.pre {
        let _ = writeln!(s, "{pad}{p}");
    }
    match call.raw_results.len() {
        0 => {
            let _ = writeln!(s, "{pad}{invoke};");
        }
        1 if call.decode == "r0" => {
            let _ = writeln!(s, "{pad}return {invoke};");
        }
        1 => {
            let _ = writeln!(s, "{pad}let r0 = {invoke};");
            let _ = writeln!(s, "{pad}return {};", call.decode);
        }
        n => {
            let names: Vec<String> = (0..n).map(|i| format!("r{i}")).collect();
            let _ = writeln!(s, "{pad}let ({}) = {invoke};", names.join(", "));
            let _ = writeln!(s, "{pad}return {};", call.decode);
        }
    }
    s
}

/// The `@deprecated` tag of a doc comment, with the note.
fn deprecated(meta: &Meta) -> Option<String> {
    let d = meta.attrs.deprecated.as_ref()?;
    Some(match &d.note {
        Some(note) => format!("@deprecated {note}"),
        None => "@deprecated".into(),
    })
}

/// What a declaration's doc comment holds: its doc, then its
/// `@deprecated` tag. A doc that has the tag keeps its own.
fn doc_of(meta: &Meta) -> Option<String> {
    let doc = meta.doc.as_deref();
    let tagged = |d: &str| d.lines().any(|l| l.trim_start().starts_with("@deprecated"));
    match deprecated(meta).filter(|_| !doc.is_some_and(tagged)) {
        Some(tag) => Some(doc.map_or(tag.clone(), |d| format!("{d}\n\n{tag}"))),
        None => doc.map(Into::into),
    }
}

fn push_doc(out: &mut String, pad: &str, doc: &str) {
    let _ = writeln!(out, "{pad}/**");
    for l in doc.lines() {
        if l.is_empty() {
            let _ = writeln!(out, "{pad} *");
        } else {
            let _ = writeln!(out, "{pad} * {}", l.replace("*/", "*\\/"));
        }
    }
    let _ = writeln!(out, "{pad} */");
}

fn field_name(i: usize, n: usize) -> String {
    if n == 1 {
        "value".into()
    } else {
        format!("value{i}")
    }
}

/// Whether a value is an `Any` with no empty, whose `null` is a value.
/// The layout of a declared enum with payloads, where it has
/// no none: a value its encoder and decoder convert.
fn payload_enum(r: &Repr) -> Option<&EnumLayout> {
    match &r.kind {
        Kind::Enum {
            layout,
            nullable: false,
        } if matches!(layout.shape, Shape::Payload { .. })
            && matches!(layout.origin, Origin::Decl(_)) =>
        {
            Some(layout)
        }
        _ => None,
    }
}

fn bare_any(r: &Repr) -> bool {
    matches!(
        r.kind,
        Kind::Host {
            of: Host::Any,
            nullable: false
        }
    )
}

fn nullable_str(n: bool) -> String {
    if n {
        "String | null".into()
    } else {
        "String".into()
    }
}

fn nullable_ty(t: String, yes: bool) -> String {
    if yes {
        format!("{t} | null")
    } else {
        t
    }
}

/// The wire integer type of a scalar with a niche: its carrier, which has
/// room for the niche.
fn niche_carrier(s: Scalar) -> &'static str {
    match layout::carrier_of(s) {
        ValType::I64 => "i64",
        _ => "i32",
    }
}

fn niche_literal(s: Scalar, n: i64) -> String {
    match layout::carrier_of(s) {
        ValType::I64 => format!("({n} as i64)"),
        _ => format!("({n})"),
    }
}

/// A canonical spelling as an identifier fragment.
fn type_ident(t: &str) -> String {
    ident(
        &t.replace("[]", "_array")
            .replace('!', "_null")
            .replace('?', "_opt"),
    )
}

/// A canonical spelling less its empties: the `T` of `T?`, `T!` and `T?!`.
fn non_empty(ty: &str) -> &str {
    let ty = ty.strip_suffix('!').unwrap_or(ty);
    ty.strip_suffix('?').unwrap_or(ty)
}

fn zena_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn arg_names(ps: &[(String, String)]) -> String {
    let ns: Vec<&str> = ps.iter().map(|(n, _)| n.as_str()).collect();
    ns.join(", ")
}

fn param_list(ps: &[(String, String)]) -> String {
    let ps: Vec<String> = ps.iter().map(|(n, t)| format!("{n}: {t}")).collect();
    ps.join(", ")
}

fn tparam_list(ps: &[TypeParam]) -> String {
    if ps.is_empty() {
        return String::new();
    }
    let ps: Vec<String> = ps.iter().map(|p| ident(&p.name)).collect();
    format!("<{}>", ps.join(", "))
}

/// The `T` of the surface type `Option<T>`.
fn option_arg(t: &str) -> Option<&str> {
    t.strip_prefix("Option<")?.strip_suffix('>')
}

/// The `T` of the surface type of a `T!`, `Option<T>` or `T | null`.
fn null_arg(t: &str) -> R<&str> {
    match option_arg(t).or_else(|| t.strip_suffix(" | null")) {
        Some(inner) => Ok(inner),
        None => skip(format!(
            "a future of a `T!` that is a `{t}`, which has no none"
        )),
    }
}

/// A tuple type or value of `parts`. Zena has no 1-tuples, and the IR's
/// wire is a 1-tuple's element (§11), so a 1-tuple is its element.
fn tuple_type(parts: &[String]) -> String {
    if parts.len() == 1 {
        parts[0].clone()
    } else {
        format!("({})", parts.join(", "))
    }
}

/// Element `i` of a tuple `v` of `len` elements, as [`tuple_type`] has it.
fn tuple_at(v: &str, i: usize, len: usize) -> String {
    if len == 1 {
        v.to_string()
    } else {
        format!("{v}[{i}]")
    }
}

fn raw_targs(c: &Class, m: &Member) -> String {
    let all: Vec<TypeParam> = c.tparams.iter().chain(&m.tparams).cloned().collect();
    tparam_list(&all)
}

fn raw_targs_member(m: &Member) -> String {
    tparam_list(&m.tparams)
}

/// The type arguments a class member passes its templated import: the
/// class's, then the member's.
fn raw_tparams(k: &Keyed<'_>) -> String {
    let all: Vec<TypeParam> = k
        .class()
        .iter()
        .flat_map(|c| c.tparams.iter())
        .chain(&k.member.tparams)
        .cloned()
        .collect();
    tparam_list(&all)
}

/// `s` with its braces doubled, which an `@external` name reads as
/// literal braces rather than placeholders.
fn brace_escape(s: &str) -> String {
    s.replace('{', "{{").replace('}', "}}")
}

/// A generic member's import name: its key with a placeholder per type
/// parameter, which the Zena compiler fills in per instantiation.
fn templated_key(k: &Keyed<'_>, key: &str, keys: &HashMap<String, Vec<(String, bool)>>) -> String {
    let mut all: Vec<String> = k
        .class()
        .iter()
        .flat_map(|c| c.tparams.iter())
        .map(|p| format!("{{{}}}", p.name))
        .collect();
    all.extend(member_targs(k, keys));
    let (head, tail) = split_params(key);
    format!(
        "{}<{}>{}",
        brace_escape(head),
        all.join(","),
        brace_escape(tail)
    )
}

/// A function type, and whether it's nullable.
fn fn_of(t: &Type) -> Option<(&FnType, bool)> {
    match t {
        Type::Fn(f) => Some((f, false)),
        Type::Nullable(inner, _) => match &**inner {
            Type::Fn(f) => Some((f, true)),
            _ => None,
        },
        _ => None,
    }
}

/// A placeholder per type parameter of the member's own, and `str` for a
/// key, which stays a value (IR.md §13).
fn member_targs(k: &Keyed<'_>, keys: &HashMap<String, Vec<(String, bool)>>) -> Vec<String> {
    match keys.get(&k.key) {
        Some(declared) => declared
            .iter()
            .map(|(name, key)| match key {
                true => "str".into(),
                false => format!("{{{name}}}"),
            })
            .collect(),
        None => k
            .member
            .tparams
            .iter()
            .map(|p| format!("{{{}}}", p.name))
            .collect(),
    }
}

/// A specialized class's generic member's import name: its key at the
/// class's argument `arg`, with a placeholder per type parameter of its own.
fn partial_key(k: &Keyed<'_>, arg: &str, keys: &HashMap<String, Vec<(String, bool)>>) -> String {
    let mut all = vec![brace_escape(arg)];
    all.extend(member_targs(k, keys));
    let (head, tail) = split_params(&k.key);
    format!(
        "{}<{}>{}",
        brace_escape(head),
        all.join(","),
        brace_escape(tail)
    )
}

/// A generic member's key at type arguments `args`.
fn instance_key(k: &Keyed<'_>, args: &[&str]) -> String {
    let (head, tail) = split_params(&k.key);
    format!("{head}<{}>{tail}", args.join(","))
}

/// A key before and from its parameter list, the last parenthesized
/// group at depth 0.
fn split_params(key: &str) -> (&str, &str) {
    let params_at = key.rfind('(').map_or(key.len(), |i| {
        let bytes = key.as_bytes();
        let mut depth = 0;
        let mut at = i;
        for (j, b) in bytes.iter().enumerate().rev() {
            match b {
                b')' => depth += 1,
                b'(' => {
                    depth -= 1;
                    if depth == 0 {
                        at = j;
                        break;
                    }
                }
                _ => {}
            }
        }
        at
    });
    key.split_at(params_at)
}

/// Whether a future of this `E` fails with a plain error, as `future<T>`
/// does: one that never rejects is a `future<T>` to the bridge (§16).
fn plain_future(e: &Path) -> bool {
    e.is_err() || e.is_never()
}

fn is_tparam(p: &Path, cx: &Context<'_>) -> bool {
    p.segments.len() == 1 && cx.tparams.contains(&p.segments[0].as_str())
}

fn mentions_tparam(t: &Type, cx: &Context<'_>) -> bool {
    match t {
        Type::Named(r) => is_tparam(&r.path, cx) || r.args.iter().any(|a| mentions_tparam(a, cx)),
        Type::Vec(t)
        | Type::VecBox(t)
        | Type::Array(t)
        | Type::ArrBox(t)
        | Type::Nullable(t, _)
        | Type::Future(t, _) => mentions_tparam(t, cx),
        Type::View { elem, .. } => mentions_tparam(elem, cx),
        Type::Tuple(ts) | Type::TupleBox(ts) => ts.iter().any(|t| mentions_tparam(t, cx)),
        Type::Fn(f) => {
            f.params.iter().any(|t| mentions_tparam(t, cx)) || mentions_tparam(&f.result, cx)
        }
        _ => false,
    }
}
