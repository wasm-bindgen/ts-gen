//! The reach matrix (LOWERING.md, "Reach"): a generic `Store<T>` keyed
//! over `T`, named at a plain interface `Settings`, with one more member
//! that has a value of `T` cross a declared API, or doesn't.
//!
//! ```ts
//! interface Ev { type: string }
//! interface Settings { depth: number; label: string }
//! declare class Store<T extends Record<string, unknown>> {
//!   get<K extends keyof T>(key: K): T[K];
//!   getState(): T;
//! }
//! declare const s: Store<Settings>;
//! ```
//!
//! A case is one choice of each of five: the [`HOLDERS`], how `Store` is
//! declared and where the member is written; the [`BOUNDS`] of `T`; the
//! [`INSTS`], how `Store<Settings>` is named by what exists at runtime;
//! the [`BASES`], the member that keys `T`; and the [`MEMBERS`], each
//! with what it has `Settings` be ([`Expect`]). Its id is their names,
//! `cls.rec.const.get.getState`. The first member, `ctl`, is empty: the
//! control of its context, which says whether `Settings` is a map there
//! with nothing else written.
//!
//! The members are what libraries declare of such a generic: state
//! stores, forms, query builders, event emitters, schemas and the
//! handlers of workers-types, then each position a type parameter is
//! written in, and the ones the lowering reads as less than is written.

use crate::source::Source;

/// What a member has `Settings` be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expect {
    /// A value of `T` crosses a declared API, so `Settings` is whole.
    V,
    /// `T` is only a map there, so `Settings` may be a `type interface`.
    M,
    /// Derived from `T`, by a utility type or an alias: either reading
    /// holds.
    D,
}

use Expect::{D, M, V};

/// One more member of the holder.
#[derive(Debug)]
pub struct Member {
    pub name: &'static str,
    pub text: &'static str,
    pub expect: Expect,
    /// The declarations its text names.
    pub extra: &'static str,
    /// It is written in a class body alone.
    pub class: bool,
}

const fn m(name: &'static str, text: &'static str, expect: Expect) -> Member {
    with(name, text, expect, "")
}

const fn with(
    name: &'static str,
    text: &'static str,
    expect: Expect,
    extra: &'static str,
) -> Member {
    Member {
        name,
        text,
        expect,
        extra,
        class: false,
    }
}

const fn class(name: &'static str, text: &'static str, expect: Expect) -> Member {
    Member {
        name,
        text,
        expect,
        extra: "",
        class: true,
    }
}

pub const MEMBERS: &[Member] = &[
    m("ctl", "", M),
    m("ctl_destroy", "destroy(): void;", M),
    // state stores
    m("getState", "getState(): T;", V),
    m("setState", "setState(next: T): void;", V),
    m("setState_partial_fn", "setState(partial: Partial<T> | ((s: T) => Partial<T>)): void;", V),
    m("setState_zustand", "setState(partial: T | Partial<T> | ((state: T) => T | Partial<T>), replace?: boolean): void;", V),
    m("setState_fn_only", "setState(fn: (s: T) => Partial<T>): void;", V),
    m("subscribe", "subscribe(listener: (state: T, prev: T) => void): () => void;", V),
    m("select", "select<U>(sel: (s: T) => U): U;", V),
    m("use_sel", "use<U>(selector: (state: T) => U, equals?: (a: U, b: U) => boolean): U;", V),
    m("getInitialState_prop", "getInitialState: () => T;", V),
    m("dispatch_reducer", "replaceReducer(next: (state: T | undefined, action: Ev) => T): void;", V),
    m("patch_pinia", "$patch(fn: (state: T) => void): void;", V),
    m("state_pinia", "$state: T;", V),
    // forms
    m("register", "register<K extends keyof T>(name: K): void;", M),
    m("handleSubmit", "handleSubmit(cb: (data: T) => void): (e: Ev) => void;", V),
    m("handleSubmit_async", "handleSubmit(cb: (data: T, e?: Ev) => unknown | Promise<unknown>): (e?: Ev) => Promise<void>;", V),
    m("reset_partial", "reset(values?: Partial<T>): void;", D),
    m("watch", "watch(): T;", V),
    m("watch_k", "watch<K extends keyof T>(name: K): T[K];", M),
    m("watch_overload", "watch(): T;\n  watch<K extends keyof T>(name: K): T[K];", V),
    m("watch_overload_rev", "watch<K extends keyof T>(name: K): T[K];\n  watch(): T;", V),
    m("watch_cb_overload", "watch<K extends keyof T>(name: K): T[K];\n  watch(cb: (value: T, info: { name?: keyof T }) => void): void;", V),
    m("setValue", "setValue<K extends keyof T>(name: K, value: T[K]): void;", M),
    m("getValues", "getValues(): T;", V),
    m("formState", "formState: { defaultValues?: Readonly<Partial<T>>; isDirty: boolean };", D),
    m("formState_vals", "formState: { values: T; isDirty: boolean };", V),
    m("errors_rec", "errors: Partial<Record<keyof T, string>>;", M),
    m("errors_mapped", "errors: { [K in keyof T]?: string };", M),
    // ORM / query
    m("where_partial", "where(cond: Partial<T>): this;", D),
    m("insert_omit", "insert(row: Omit<T, 'depth'>): void;", D),
    m("select_pick", "select<K extends keyof T>(...keys: K[]): Pick<T, K>[];", D),
    m("update_mapped", "update(patch: { [K in keyof T]?: T[K] }): void;", D),
    m("find", "find(): Promise<T[]>;", V),
    m("findOne_null", "findOne(id: string): Promise<T | null>;", V),
    m("findOne_undef", "findOne(id: string): Promise<T | undefined>;", V),
    m("create", "create(row: T): Promise<T>;", V),
    m("create_void", "create(row: T): Promise<void>;", V),
    m("orderBy", "orderBy(key: keyof T, dir?: 'asc' | 'desc'): this;", M),
    m("first", "first(): T | undefined;", V),
    m("map_fn", "map<U>(fn: (row: T, i: number) => U): U[];", V),
    m("sym_iter", "[Symbol.iterator](): Iterator<T>;", V),
    m("sym_aiter", "[Symbol.asyncIterator](): AsyncIterator<T>;", V),
    m("toArray", "toArray(): T[];", V),
    m("stream", "stream(): ReadableStream<T>;", V),
    m("upsert_union", "upsert(row: T | T[]): Promise<void>;", V),
    m("where_fn", "where(pred: (row: T) => boolean): this;", V),
    m("where_key_val", "where<K extends keyof T>(key: K, value: T[K]): this;", M),
    m("returning", "returning(): Promise<Array<Required<T>>>;", D),
    // events
    m("emit_cond", "emit<K extends keyof T>(type: K, ...args: T[K] extends undefined ? [] : [T[K]]): void;", M),
    m("once", "once<K extends keyof T>(type: K, listener: (e: T[K]) => void): void;", M),
    m("listeners", "listeners(): Array<(e: T[keyof T]) => void>;", M),
    m("onAny", "onAny(listener: (type: keyof T, e: T[keyof T]) => void): void;", M),
    m("all_map", "all: Map<keyof T, Array<(e: T[keyof T]) => void>>;", M),
    m("handlers_mapped", "handlers: { [K in keyof T]?: (v: T[K]) => void };", M),
    m("snapshot_events", "snapshot(): Readonly<T>;", D),
    // config / schema
    m("defaults_readonly", "defaults: Readonly<T>;", D),
    m("defaults", "readonly defaults: T;", V),
    m("validate_pred", "validate(x: unknown): x is T;", V),
    m("assert_pred", "assert(x: unknown): asserts x is T;", V),
    m("parse", "parse(input: unknown): T;", V),
    m("safeParse", "safeParse(input: unknown): { success: true; data: T } | { success: false; error: Error };", V),
    m("phantom_type", "_type: T;", V),
    m("phantom_opt", "readonly _output?: T;", V),
    m("chain_self_undef", "optional(): Store<T | undefined>;", M),
    m("chain_self", "chain(): Store<T>;", M),
    m("chain_this", "chain(): this;", M),
    m("isStore_this_pred", "isStore(): this is Store<T>;", M),
    // workers-types like
    m("handler_fetch", "fetch?(request: Ev, env: T, ctx: Ev): Promise<Ev>;", V),
    m("handler_fetch_union", "fetch?(request: Ev, env: T, ctx: Ev): Ev | Promise<Ev>;", V),
    m("queue_send", "send(body: T): Promise<void>;", V),
    m("queue_sendBatch", "sendBatch(messages: Iterable<{ body: T }>): Promise<void>;", V),
    m("kv_get_default", "read<U = T>(key: string): Promise<U | null>;", V),
    m("pick_bounded", "pick<U extends T>(u: U): U;", V),
    m("as_bounded_default", "as<U extends T = T>(): U;", V),
    m("sub_bounded", "sub<U extends T>(): Store<U>;", M),
    with("stub_rpc", "stub(id: string): Stub<T>;", D, "type Stub<T> = { [K in keyof T]: T[K] extends (...a: infer A) => infer R ? (...a: A) => Promise<R> : never };"),
    with("stub_iface", "stub(id: string): DOStub<T>;", V, "interface DOStub<T> { fetch(r: Ev): Promise<Ev>; readonly instance: T }"),
    with("batch_msg", "queue?(batch: MessageBatch<T>): void;", V, "interface Message<B> { readonly body: B; ack(): void }\ninterface MessageBatch<B> { readonly messages: readonly Message<B>[] }"),
    // accessors, signatures
    m("accessor_pair", "get value(): T;\n  set value(v: T);", V),
    m("getter", "get value(): T;", V),
    m("setter", "set value(v: T);", V),
    m("index_sig", "[key: string]: T;", V),
    m("index_sig_num", "[index: number]: T;", V),
    m("index_sig_union", "[key: string]: T | undefined;", V),
    m("index_sig_sym", "[key: symbol]: T;", V),
    m("call_sig_param", "(arg: T): void;", V),
    m("call_sig_ret", "(): T;", V),
    m("construct_sig", "new (init: T): Store<T>;", V),
    class("ctor", "constructor(init: T);", V),
    class("ctor_partial", "constructor(init?: Partial<T>);", D),
    class("ctor_opts", "constructor(opts: { initial: T });", V),
    class("static_of", "static of(x: Settings): Store<Settings>;", V),
    class("protected_prop", "protected state: T;", D),
    class("private_prop", "private state: T;", D),
    class("abstract_like", "protected abstract make(): T;", D),
    m("then_cb", "then(cb: (v: T) => void): void;", V),
    m("load_promise", "load(): Promise<T>;", V),
    m("load_promiselike", "load(): PromiseLike<T>;", V),
    m("list_Array", "list(): Array<T>;", V),
    m("list_ReadonlyArray", "list(): ReadonlyArray<T>;", V),
    m("list_readonly", "list(): readonly T[];", V),
    m("entries_Map", "entries(): Map<string, T>;", V),
    m("entries_ReadonlyMap", "entries(): ReadonlyMap<string, T>;", V),
    m("entries_WeakMap", "cache: WeakMap<object, T>;", V),
    m("byKey_Record", "byKey(): Record<string, T>;", V),
    m("set_Set", "all(): Set<T>;", V),
    m("iter_Iterable", "iter(): Iterable<T>;", V),
    m("iter_IterableIterator", "iter(): IterableIterator<T>;", V),
    m("iter_AsyncIterable", "aiter(): AsyncIterable<T>;", V),
    m("gen_Generator", "gen(): Generator<T, void, unknown>;", V),
    m("gen_AsyncGenerator", "agen(): AsyncGenerator<T>;", V),
    m("arraylike", "al(): ArrayLike<T>;", V),
    m("weakref", "ref(): WeakRef<T & object>;", V),
    m("inter_id", "withId(): T & { id: string };", V),
    m("inter_param", "merge<U>(other: U): T & U;", V),
    m("inter_arg", "put(row: T & { id: string }): void;", V),
    m("cond_obj", "obj(): T extends object ? T : never;", V),
    m("nonnullable", "nn(): NonNullable<T>;", V),
    m("exclude", "ex(): Exclude<T, null>;", V),
    m("extract", "extr(): Extract<T, object>;", V),
    m("awaited", "aw(): Awaited<T>;", V),
    m("noinfer", "ni(v: NoInfer<T>): void;", V),
    m("tuple_state", "tuple(): [T, (v: T) => void];", V),
    m("tuple_useState", "useState(): [T, (v: T | ((p: T) => T)) => void];", V),
    m("tuple_readonly", "pair(): readonly [T, number];", V),
    m("tuple_named", "pair(): [value: T, index: number];", V),
    m("tuple_rest", "pair(): [string, ...T[]];", V),
    m("opt_param", "opt(v?: T): void;", V),
    m("rest_param", "rest(...vs: T[]): void;", V),
    m("rest_tuple", "rest(...vs: [T, number]): void;", V),
    m("nullable_param", "nullable(v: T | null): void;", V),
    m("undef_param", "undef(v: T | undefined): void;", V),
    m("union_str", "either(v: T | string): void;", V),
    m("union_ev", "either(v: T | Ev): void;", V),
    m("union_arr", "either(v: T | T[]): void;", V),
    m("union_promise_ret", "either(): Promise<T> | T;", V),
    m("union_thunk", "either(v: T | (() => T)): void;", V),
    m("union_thunk_promise", "either(v: T | Promise<T> | (() => T | Promise<T>)): void;", V),
    m("union_fn_only_arms", "either(v: ((p: T) => void) | string): void;", V),
    m("union_ret_fn", "either(): (() => T) | null;", V),
    m("union_obj_arm", "either(v: { value: T } | string): void;", V),
    m("union_two_fn", "either(v: ((a: T) => void) | ((a: T, b: T) => void)): void;", V),
    m("union_lit", "either(v: T | 'reset'): void;", V),
    m("union_bool", "either(v: T | false): void;", V),
    m("union_ret_void", "either(): T | void;", V),
    m("ref_current", "ref: { current: T };", V),
    m("ref_current_null", "ref: { current: T | null };", V),
    m("ref_current_ro_opt", "ref: { readonly current?: T };", V),
    m("nested_obj", "nested(): { data: { value: T } };", V),
    m("result_union", "result(): { data: T; error: null } | { data: null; error: Error };", V),
    m("thunk_ret", "cb(): () => T;", V),
    m("thunk_promise_ret", "cb(): () => Promise<T>;", V),
    m("cb_ret", "cb(f: () => T): void;", V),
    m("cb_ret_promise", "cb(f: () => Promise<T>): void;", V),
    m("cb_ret_union", "cb(f: () => T | Promise<T>): void;", V),
    m("cb_this", "cb(f: (this: T) => void): void;", V),
    m("method_this", "run(this: T): void;", V),
    m("cb_rest", "cb(f: (...args: T[]) => void): void;", V),
    m("cb_pred", "cb(f: (v: unknown) => v is T): void;", V),
    m("cb_generic", "cb(f: <U>(v: T, u: U) => U): void;", V),
    m("cb_generic_bound", "cb(f: <U extends T>(u: U) => void): void;", V),
    m("cb_ctor_param", "cb(f: new (v: T) => Ev): void;", V),
    m("cb_ctor_ret", "cb(f: new () => T): void;", V),
    m("cb_opt", "cb(f?: (v: T) => void): void;", V),
    m("cb_nested", "cb(f: (g: (v: T) => void) => void): void;", V),
    m("cb_nullable", "cb(f: ((v: T) => void) | null): void;", V),
    m("cb_array", "cb(fs: Array<(v: T) => void>): void;", V),
    m("ctor_prop", "ctor: new () => T;", V),
    m("ctor_obj", "ctor: { new (): T };", V),
    m("callable_obj", "fn: { (v: T): void };", V),
    m("callable_obj_prop", "fn: { (): void; value: T };", V),
    m("hybrid_obj_method", "api: { read(): T; name: string };", V),
    m("opts_inline", "opts(o: { initial: T; onChange?: (v: T) => void }): void;", V),
    m("opts_inline_opt", "opts(o: { initial?: T }): void;", V),
    m("opts_inline_opt_param", "opts(o?: { initial?: T }): void;", V),
    with("opts_iface", "opts(o: Options<T>): void;", V, "interface Options<T> { initial: T }"),
    with("opts_iface_keys", "opts(o: Options<T>): void;", M, "interface Options<T> { keys: (keyof T)[] }"),
    with("opts_iface_cb", "opts(o: Options<T>): void;", V, "interface Options<T> { onChange?: (v: T) => void }"),
    with("opts_iface_partial", "opts(o?: Partial<Options<T>>): void;", V, "interface Options<T> { initial: T; name: string }"),
    with("opts_iface_pick", "opts(o: Pick<Options<T>, 'initial'>): void;", V, "interface Options<T> { initial: T; name: string }"),
    with("opts_iface_omit", "opts(o: Omit<Options<T>, 'name'>): void;", V, "interface Options<T> { initial: T; name: string }"),
    with("opts_iface_index", "opts(o: Options<T>['initial']): void;", V, "interface Options<T> { initial: T; name: string }"),
    with("opts_iface_required", "opts(o: Required<Options<T>>): void;", V, "interface Options<T> { initial?: T; name?: string }"),
    with("opts_iface_readonly", "opts(o: Readonly<Options<T>>): void;", V, "interface Options<T> { initial: T; name: string }"),
    with("opts_iface_inter", "opts(o: Options<T> & { extra: string }): void;", V, "interface Options<T> { initial: T; name: string }"),
    with("opts_iface_union", "opts(o: Options<T> | string): void;", V, "interface Options<T> { initial: T; name: string }"),
    with("middleware_alias", "use(mw: Middleware<T>): void;", V, "type Middleware<T> = (state: T, next: () => void) => void;"),
    with("setter_alias", "setter: Setter<T>;", V, "type Setter<T> = (v: T | ((p: T) => T)) => void;"),
    with("dispatch_alias", "setter: Dispatch<SetStateAction<T>>;", V, "type SetStateAction<S> = S | ((prev: S) => S);\ntype Dispatch<A> = (value: A) => void;"),
    with("lazy_alias", "lazy: Lazy<T>;", V, "type Lazy<T> = T | (() => T);"),
    with("maybe_alias", "maybe: Maybe<T>;", V, "type Maybe<T> = T | null | undefined;"),
    with("box_alias", "box: Box<T>;", V, "type Box<T> = { value: T };"),
    with("box_alias_arr", "boxes: Box<T>[];", V, "type Box<T> = { value: T };"),
    with("id_alias", "same: Id<T>;", V, "type Id<T> = T;"),
    with("brand_alias", "brand: Brand<T>;", D, "type Brand<T> = string & { __brand: T };"),
    with("phantom_alias", "brand: Phantom<T>;", D, "type Phantom<T> = string;"),
    with("unwrap_alias", "un(): Unwrap<T>;", V, "type Unwrap<T> = T extends Promise<infer U> ? U : T;"),
    with("deep_partial", "deep(p: DeepPartial<T>): void;", D, "type DeepPartial<T> = { [K in keyof T]?: DeepPartial<T[K]> };"),
    with("mutable_alias", "mut(): Mutable<T>;", D, "type Mutable<T> = { -readonly [K in keyof T]: T[K] };"),
    with("simplify_alias", "simp(): Simplify<T>;", D, "type Simplify<T> = { [K in keyof T]: T[K] } & {};"),
    with("listener_alias", "listen(l: Listener<T>): void;", V, "type Listener<S> = (state: S, prev: S) => void;"),
    with("listener_alias_opt", "listen(l?: Listener<T> | null): void;", V, "type Listener<S> = (state: S, prev: S) => void;"),
    with("result_alias", "res(): Result<T>;", V, "type Result<D> = { ok: true; data: D } | { ok: false; error: string };"),
    with("pair_alias", "pair(): Pair<T>;", V, "type Pair<D> = [D, D];"),
    with("nullable_alias_fn", "cur(): Nullable<T>;", V, "type Nullable<D> = D | null;"),
    with("fn_alias_ret", "factory: Factory<T>;", V, "type Factory<D> = () => D;"),
    with("ctor_alias", "ctor: Ctor<T>;", V, "type Ctor<D> = new (...args: any[]) => D;"),
    with("alias_of_alias", "x: Outer<T>;", V, "type Inner2<D> = { v: D } | null;\ntype Outer<D> = Inner2<D> | string;"),
    with("alias_cond_wrap", "x: Wrap<T>;", V, "type Wrap<D> = D extends unknown ? { v: D } : never;"),
    with("alias_keys", "x: Keys<T>;", M, "type Keys<D> = keyof D;"),
    with("alias_vals", "x: Vals<T>;", M, "type Vals<D> = D[keyof D];"),
    // keyed-only forms
    m("keys_arr", "keys(): (keyof T)[];", M),
    m("keys_str", "keys(): Array<keyof T & string>;", M),
    m("key_prop", "key: keyof T & string;", M),
    m("key_extract", "key: Extract<keyof T, string>;", M),
    m("values_arr", "values(): T[keyof T][];", M),
    m("rec_keyof", "flags: Record<keyof T, boolean>;", M),
    m("entries_tuple", "entries(): [keyof T, T[keyof T]][];", M),
    m("template_key", "path(p: `${keyof T & string}.x`): void;", M),
    m("pluck_store", "pluck<K extends keyof T>(k: K): Store<Pick<T, K>>;", D),
    with("field_keyed", "field<K extends keyof T>(k: K): Field<T, K>;", M, "interface Field<F, K extends keyof F> { value: F[K]; name: K }"),
    with("field_value", "field<K extends keyof T>(k: K): Field<T, K>;", V, "interface Field<F, K extends keyof F> { value: F[K]; name: K; form: F }"),
    // nested generics
    with("ctx_iface", "ctx: Context<T>;", V, "interface Context<C> { state: C }"),
    with("ctx_class", "ctx: Context<T>;", V, "declare class Context<C> { state: C; }"),
    with("ctx_mutual_map", "ctx: Context<T>;", M, "interface Context<C> { store: Store<C> }"),
    with("ctx_mutual_value", "ctx: Context<T>;", V, "interface Context<C> { store: Store<C>; state: C }"),
    with("two_level", "a: A<T>;", V, "interface A<X> { b: B<X> }\ninterface B<Y> { v: Y }"),
    with("two_level_alias", "a: A<T>;", V, "type A<X> = B<X>;\ninterface B<Y> { v: Y }"),
    with("two_level_fn", "a: A<T>;", V, "interface A<X> { b(): B<X> }\ninterface B<Y> { on(cb: (v: Y) => void): void }"),
    with("nested_swapped", "a: A<string, T>;", V, "interface A<K, V> { k: K; v: V }"),
    with("nested_swapped_map", "a: A<T, string>;", M, "interface A<K, V> { k: keyof K; v: V }"),
    with("nested_arr_arg", "a: A<T[]>;", V, "interface A<X> { v: X }"),
    with("nested_promise", "a(): Promise<A<T>>;", V, "interface A<X> { v: X }"),
    with("nested_array_lib", "a: Array<A<T>>;", V, "interface A<X> { v: X }"),
    with("nested_map_lib", "a: Map<string, A<T>>;", V, "interface A<X> { v: X }"),
    with("nested_cb", "a: (cb: (a: A<T>) => void) => void;", V, "interface A<X> { v: X }"),
    with("nested_union", "a: A<T> | null;", V, "interface A<X> { v: X }"),
    with("nested_union_str", "a(): A<T> | string;", V, "interface A<X> { v: X }"),
    with("nested_unbound_extends", "a: A<T>;", V, "interface P<X> { v: X }\ninterface A<X> extends P<X> { n: number }"),
    with("nested_class_extends", "a: A<T>;", V, "declare class P<X> { v: X; }\ndeclare class A<X> extends P<X> { n: number; }"),
    with("nested_default", "a: A;", V, "interface A<X = Settings> { v: X }"),
    with("nested_only_erased", "a: A<T>;", V, "interface A<X> { is(x: unknown): x is X }"),
    with("nested_only_cond", "a: A<T>;", V, "interface A<X> { get(): X extends object ? X : never }"),
    with("nested_only_this", "a: A<T>;", V, "interface A<X> { run(this: X): void }"),
    with("nested_only_callsig", "a: A<T>;", V, "interface A<X> { (v: X): void }"),
    with("nested_only_union_arm", "a: A<T>;", V, "interface A<X> { set(v: X | ((p: X) => X)): void }"),
    with("nested_keyed_plus_union_arm", "a: A<T>;", V, "interface A<X extends Record<string, unknown>> { get<K extends keyof X>(k: K): X[K]; set(v: X | ((p: X) => X)): void }"),
    with("nested_keyed_plus_pred", "a: A<T>;", V, "interface A<X extends Record<string, unknown>> { get<K extends keyof X>(k: K): X[K]; is(v: unknown): v is X }"),
    with("nested_keyed_only", "a: A<T>;", M, "interface A<X extends Record<string, unknown>> { get<K extends keyof X>(k: K): X[K] }"),
    with("nested_fn_generic", "a(): ReturnType<typeof makeA<T>>;", V, "declare function makeA<X>(x: X): { v: X };"),
    // misc
    m("opt_method", "onChange?(v: T): void;", V),
    m("opt_fn_prop", "onChange?: (v: T) => void;", V),
    m("nullable_fn_prop", "onChange: ((v: T) => void) | null;", V),
    m("ro_items", "readonly items: readonly T[];", V),
    m("sym_toPrimitive", "[Symbol.toPrimitive](): T;", V),
    m("computed_lit", "['computed'](): T;", V),
    m("overload_set", "set(v: T): void;\n  set<K extends keyof T>(k: K, v: T[K]): void;", V),
    m("overload_set_rev", "set<K extends keyof T>(k: K, v: T[K]): void;\n  set(v: T): void;", V),
    m("overload_arity", "put(k: string): void;\n  put(k: string, v: T): void;", V),
    m("overload_ret", "take(k: string): string;\n  take(): T;", V),
    m("load_default_param", "load<U = T>(): Promise<U>;", V),
    m("infer_ret", "ret(): T extends (...a: any[]) => infer R ? R : T;", V),
    m("eq", "eq(a: T, b: T): boolean;", V),
    m("typeof_this", "self(): this & { state: T };", V),
    m("param_destructure_default", "init({ state }: { state: T }): void;", V),
    m("generic_keyed_then_value", "pipe<K extends keyof T>(k: K, f: (v: T[K], all: T) => void): void;", V),
    m("generic_k_default", "at<K extends keyof T = keyof T>(k: K): T[K];", M),
    m("jsdoc_value", "/** @returns the state */\n  current(): T;", V),
    m("readonly_array_T", "list(): ReadonlyArray<Readonly<T>>;", D),
    m("promise_partial", "load(): Promise<Partial<T>>;", D),
    m("partial_union_null", "load(): Partial<T> | null;", D),
    m("record_key_T_vals", "group(): Record<string, T[]>;", V),
    m("obj_index_sig", "group(): { [id: string]: T };", V),
    m("obj_index_sig_arr", "group(): { [id: string]: T[] };", V),
    m("satisfy_keyof_bound", "conf<U extends { [K in keyof T]: unknown }>(u: U): void;", M),
    m("json", "toJSON(): T;", V),
    m("valueOf", "valueOf(): T;", V),
    m("unknown_cast", "cast<U>(): U;", M),
    m("any_ret", "raw(): any;", M),
    m("two_values", "swap(a: T): T;", V),
    m("deep_array", "matrix(): T[][];", V),
    m("promise_array_union", "all(): Promise<(T | null)[]>;", V),
    m("fn_ret_fn", "curry(): (a: string) => (b: number) => T;", V),
    m("getter_fn", "get on(): (v: T) => void;", V),
    m("setter_fn", "set on(f: (v: T) => void);", V),
    m("accessor_keyed_plus", "get current(): T[keyof T];\n  set current(v: T[keyof T]);", M),
    // what the evaluator copies or instantiates from a declaration that reads less
    with("copy_pick_ctor", "opts(o: Pick<Options<T>, 'make'>): void;", V, "interface Options<X> { make: new () => X; name: string }"),
    with("copy_partial_pred", "opts(o: Partial<Options<T>>): void;", V, "interface Options<X> { test: (x: unknown) => x is X; name: string }"),
    with("copy_index_this", "opts(o: Options<T>['run']): void;", V, "interface Options<X> { run: (this: X) => void; name: string }"),
    with("copy_readonly_cond", "opts(): Readonly<Options<T>>;", V, "interface Options<X> { v: X extends object ? X : never; name: string }"),
    with("copy_omit_union", "opts(o: Omit<Options<T>, 'name'>): void;", V, "interface Options<X> { init: X | (() => X); name: string }"),
    with("copy_pick_union", "opts(o: Pick<Options<T>, 'init'>): void;", V, "interface Options<X> { init: X | (() => X); name: string }"),
    with("copy_partial_union", "opts(o?: Partial<Options<T>>): void;", V, "interface Options<X> { init: X | (() => X); name: string }"),
    with("copy_alias_generic", "o: O<T>;", V, "type O<X> = { test: (x: unknown) => x is X; n: number } | null;"),
    with("copy_mapped_this", "on(h: H<T>): void;", V, "type H<X> = { [K in keyof X]: (this: X, ev: X[K]) => void };"),
    with("copy_alias_union_obj", "o: O<T>;", V, "type O<X> = { init: X | (() => X); n: number };"),
    with("copy_alias_union_fn", "o: O<T>;", V, "type O<X> = (init: X | (() => X)) => void;"),
    with("copy_iface_union", "o: O<T>;", V, "interface O<X> { init: X | (() => X); n: number }"),
    with("copy_iface_union_method", "o: O<T>;", V, "interface O<X> { set(init: X | (() => X)): void }"),
    with("copy_iface_keyed_union", "o: O<T>;", V, "interface O<X extends Record<string, unknown>> { at<K extends keyof X>(k: K): X[K]; set(init: X | (() => X)): void; again: O<X> }"),
    with("union_arm_generic", "either(v: Options<T> | string): void;", V, "interface Options<X> { initial: X }"),
    with("union_arm_generic_fn", "either(v: Options<T> | (() => Options<T>)): void;", V, "interface Options<X> { initial: X }"),
    m("union_arm_array", "either(v: T[] | string): void;", V),
    m("union_arm_promise", "either(): Promise<T> | string;", V),
    m("union_arm_tuple", "either(v: [T, number] | string): void;", V),
    m("union_arm_map", "either(v: Map<string, T> | string): void;", V),
    m("union_in_cb", "cb(f: (v: T | string) => void): void;", V),
    m("union_in_cb_ret", "cb(f: () => T | string): void;", V),
    m("union_in_promise", "load(): Promise<T | string>;", V),
    m("union_in_array", "list(): (T | string)[];", V),
    m("union_in_obj", "opts(o: { v: T | string }): void;", V),
    m("union_prop", "next: T | string;", V),
    m("union_prop_thunk", "next: T | (() => T);", V),
    m("union_prop_ro", "readonly next: T | (() => T);", V),
    m("union_prop_opt", "next?: T | (() => T);", V),
    m("union_getter", "get next(): T | string;", V),
    m("union_setter", "set next(v: T | string);", V),
    class("union_ctor", "constructor(init: T | (() => T));", V),
    class("union_static_like", "static of<U extends Record<string, unknown>>(init: U | (() => U)): Store<U>;", M),
    // erased positions inside an inline object the producer hoists
    m("inline_pred", "opts(o: { check: (x: unknown) => x is T }): void;", V),
    m("inline_ctor", "ref: { make: new () => T };", V),
    m("inline_cond", "ref: { v: T extends object ? T : never };", V),
    m("inline_this", "opts(o: { run: (this: T) => void; n: number }): void;", V),
    m("inline_union", "opts(o: { init: T | (() => T) }): void;", V),
    m("inline_union_ret", "state(): { value: T | string };", V),
    m("inline_nested_union", "opts(o: { a: { init: T | (() => T) } }): void;", V),
    // an alias the evaluator instantiates
    with("alias_obj_null", "x: O1<T>;", V, "type O1<D> = { v: D } | null;"),
    with("alias_obj_str", "x: O1<T>;", V, "type O1<D> = { v: D } | string;"),
    with("alias_obj_two", "x: O1<T>;", V, "type O1<D> = { v: D } | { w: D };"),
    with("alias_obj_in_alias", "x: O2<T>;", V, "type W<D> = { v: D };\ntype O2<D> = W<D> | string;"),
    with("alias_obj_in_alias_m", "x(): O2<T>;", V, "type W<D> = { v: D };\ntype O2<D> = W<D> | null;"),
    with("alias_param_in_alias", "x: P<T>;", V, "type O1<D> = D | null;\ntype P<D> = O1<D> | string;"),
    with("alias_arr_in_alias", "x: P<T>;", V, "type O1<D> = D[] | null;\ntype P<D> = O1<D> | string;"),
    with("alias_fn_in_alias", "x: P<T>;", V, "type O1<D> = (() => D) | null;\ntype P<D> = O1<D> | string;"),
    with("alias_awaitable", "x(): Awaitable<T>;", V, "type Awaitable<D> = D | Promise<D>;"),
    with("alias_awaitable_null", "x(): Awaitable<T | null>;", V, "type Awaitable<D> = D | Promise<D>;"),
    with("alias_arrayable", "x(v: Arrayable<T>): void;", V, "type Arrayable<D> = D | D[];"),
    with("alias_res_in_promise", "x(): Promise<Res<T>>;", V, "type Res<D> = { data: D } | null;"),
    with("alias_res_two_level", "x(): AsyncRes<T>;", V, "type Res<D> = { data: D } | null;\ntype AsyncRes<D> = Promise<Res<D>>;"),
    with("alias_readonly_obj", "x: RO<T>;", V, "type RO<D> = Readonly<{ v: D }>;"),
    with("alias_partial_obj", "x(o: PO<T>): void;", V, "type PO<D> = Partial<{ v: D; n: number }>;"),
    with("alias_pick_iface", "x(o: PO<T>): void;", V, "interface Opt<D> { v: D; n: number }\ntype PO<D> = Pick<Opt<D>, 'v'>;"),
    with("alias_inter_obj", "x(o: IO<T>): void;", V, "type IO<D> = { v: D } & { n: number };"),
    with("alias_record", "x: Rec<T>;", V, "type Rec<D> = Record<string, D>;"),
    with("alias_tuple_union", "x: TU<T>;", V, "type TU<D> = [D, number] | null;"),
];

/// The bounds of `T`: a name, the type parameter as written, and whether
/// the prelude declares `Base` for it, which `Settings` then extends.
pub const BOUNDS: &[(&str, &str, bool)] = &[
    ("rec", "T extends Record<string, unknown>", false),
    ("recany", "T extends Record<string, any>", false),
    ("base", "T extends Base", true),
    (
        "recdef",
        "T extends Record<string, unknown> = Settings",
        false,
    ),
    ("basedef", "T extends Base = Settings", true),
    ("def", "T = Settings", false),
    ("none", "T", false),
    ("obj", "T extends object", false),
];

const PRELUDE: &str =
    "interface Ev { type: string }\ninterface Settings { depth: number; label: string }\n";
const PRELUDE_BASE: &str = "interface Ev { type: string }\ninterface Base { depth: number }\ninterface Settings extends Base { label: string }\n";

/// The members that key `T`. The last three pass `T` on as well, to a
/// generic that only keys it.
pub const BASES: &[(&str, &str)] = &[
    ("get", "get<K extends keyof T>(key: K): T[K];"),
    (
        "on",
        "on<K extends keyof T>(type: K, listener: (e: T[K]) => void): void;",
    ),
    ("keys", "has(key: keyof T): boolean;"),
    (
        "getchain",
        "get<K extends keyof T>(key: K): T[K];\n  chain(): Store<T>;",
    ),
    (
        "getsub",
        "get<K extends keyof T>(key: K): T[K];\n  sub<U extends T>(): Store<U>;",
    ),
    (
        "getpeer",
        "get<K extends keyof T>(key: K): T[K];\n  readonly keyed: Keyed<T>;",
    ),
];

const KEYED_DECL: &str =
    "interface Keyed<X extends Record<string, unknown>> { at<K extends keyof X>(key: K): X[K] }\n";

/// How a holder's `Store` is extended, and named.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Class,
    Iface,
    Ns,
}

pub const HOLDERS: &[&str] = &[
    "cls",
    "abstract",
    "iface",
    "alias",
    "merged",
    "classmerge",
    "inner",
    "inneru",
    "innerfn",
    "inner2",
    "mutual",
    "parent",
    "ifparent",
    "child",
    "mixin",
    "mixin2",
    "ns",
    "varctor",
];

/// The holders that write the member in a class body.
const CLASS_BODIES: &[&str] = &["cls", "abstract", "parent", "child", "ns", "inneru"];

/// The holders that take no member of a class alone, which would be
/// written in an interface or in an inner class.
const NO_CLASS_MEMBER: &[&str] = &[
    "inner",
    "inneru",
    "innerfn",
    "inner2",
    "mutual",
    "ifparent",
    "mixin",
    "mixin2",
    "merged",
    "classmerge",
    "alias",
    "varctor",
];

/// The declarations of `holder`, with the type parameter `b`, the base
/// member `g` and the member `mt`.
fn store(holder: &str, b: &str, g: &str, mt: &str) -> Option<(String, Kind)> {
    use Kind::*;
    Some(match holder {
        "cls" => (format!("declare class Store<{b}> {{\n  {g}\n  {mt}\n}}\n"), Class),
        "abstract" => (format!("declare abstract class Store<{b}> {{\n  {g}\n  {mt}\n}}\n"), Class),
        "iface" => (format!("interface Store<{b}> {{\n  {g}\n  {mt}\n}}\n"), Iface),
        "alias" => (format!("type Store<{b}> = {{\n  {g}\n  {mt}\n}};\n"), Iface),
        "merged" => (format!("interface Store<{b}> {{\n  {g}\n}}\ninterface Store<{b}> {{\n  {mt}\n}}\n"), Iface),
        "classmerge" => (format!("declare class Store<{b}> {{\n  {g}\n}}\ninterface Store<{b}> {{\n  {mt}\n}}\n"), Class),
        "inner" => (format!("interface Inner<{b}> {{\n  {g}\n  {mt}\n}}\ndeclare class Store<{b}> {{\n  {g}\n  inner: Inner<T>;\n}}\n"), Class),
        "inneru" => (format!("declare class Inner<{b}> {{\n  {g}\n  {mt}\n}}\ndeclare class Store<{b}> {{\n  {g}\n  inner: Inner<T>;\n}}\n"), Class),
        "innerfn" => (format!("interface Inner<{b}> {{\n  {g}\n  {mt}\n}}\ndeclare class Store<{b}> {{\n  {g}\n  inner(): Promise<Inner<T> | null>;\n}}\n"), Class),
        "inner2" => (format!("interface Inner<{b}> {{\n  {g}\n  {mt}\n}}\ninterface Mid<{b}> {{ inner: Inner<T> }}\ninterface Store<{b}> {{\n  {g}\n  mid: Mid<T>;\n}}\n"), Iface),
        "mutual" => (format!("interface Store<{b}> {{\n  {g}\n  peer: Peer<T>;\n}}\ninterface Peer<{b}> {{\n  store: Store<T>;\n  {mt}\n}}\n"), Iface),
        "parent" => (format!("declare class BaseStore<{b}> {{\n  {g}\n  {mt}\n}}\ndeclare class Store<{b}> extends BaseStore<T> {{\n  {g}\n}}\n"), Class),
        "ifparent" => (format!("interface BaseStore<{b}> {{\n  {g}\n  {mt}\n}}\ninterface Store<{b}> extends BaseStore<T> {{\n  {g}\n}}\n"), Iface),
        "child" => (format!("declare class BaseStore<{b}> {{\n  {g}\n}}\ndeclare class Store<{b}> extends BaseStore<T> {{\n  {mt}\n}}\n"), Class),
        "mixin" => (format!("interface Mixin<{b}> {{\n  {g}\n  {mt}\n}}\ndeclare class Store<{b}> implements Mixin<T> {{\n  {g}\n}}\n"), Class),
        "mixin2" => (format!("interface Mixin<{b}> {{\n  {g}\n  {mt}\n}}\ndeclare class Store<{b}> {{\n  {g}\n}}\ninterface Store<T> extends Mixin<T> {{}}\n"), Class),
        "ns" => (format!("declare namespace lib {{\n class Store<{b}> {{\n  {g}\n  {mt}\n }}\n}}\n"), Ns),
        "varctor" => (format!("interface Store<{b}> {{\n  {g}\n  {mt}\n}}\ndeclare var Store: {{ new <{b}>(): Store<T>; prototype: Store<any> }};\n"), Class),
        _ => return None,
    })
}

/// How `Store<Settings>` is named: a name, and the text with `{S}` for
/// `Store<Settings>`, `{S0}` for `Store` and `{EXT}` for how the holder
/// is extended. `ext`, `sub` and `module` are written by the holder's
/// kind.
pub const INSTS: &[(&str, &str)] = &[
    ("const", "declare const s: {S};"),
    ("ext", ""),
    ("fnret", "declare function make(): {S};"),
    ("ctx", "interface Ctx { store: {S} }\ndeclare const ctx: Ctx;"),
    ("param", "declare function use(s: {S}): void;"),
    ("promise", "declare function load(): Promise<{S}>;"),
    ("alias", "type S = {S};\ndeclare const s: S;"),
    ("cb", "declare function on(cb: (s: {S}) => void): void;"),
    ("nullable", "declare const s: {S} | null;"),
    ("array", "declare const s: {S}[];"),
    ("tuple", "declare const s: [{S}, string];"),
    ("union", "declare function f(): {S} | string;"),
    ("pred", "declare function isStore(x: unknown): x is {S};"),
    ("this", "declare function f(this: {S}): void;"),
    ("inter", "declare const s: {S} & { extra: string };"),
    ("impl", "declare class App implements {S0}<Settings> {}"),
    ("static", "declare class App { static store: {S}; }"),
    ("nsconst", "declare namespace app { const store: {S}; }"),
    ("map", "declare const stores: Map<string, {S}>;"),
    ("sub", ""),
    ("subgen", "declare class App<U extends Record<string, unknown>> {EXT} {S0}<U> {}\ndeclare const a: App<Settings>;"),
    ("ifacegen", "interface Ctx<U extends Record<string, unknown>> { store: {S0}<U> }\ndeclare const c: Ctx<Settings>;"),
    ("aliasgen", "type St<U extends Record<string, unknown>> = {S0}<U>;\ndeclare const c: St<Settings>;"),
    ("fngen", "declare function create<U extends Record<string, unknown>>(): {S0}<U>;\ndeclare const s: ReturnType<typeof create<Settings>>;"),
    ("default", "declare const s: {S0};"),
    ("module", ""),
];

fn inst_text(inst: &str, kind: Kind) -> Option<String> {
    let s0 = match kind {
        Kind::Ns => "lib.Store",
        _ => "Store",
    };
    let s = format!("{s0}<Settings>");
    Some(match (inst, kind) {
        ("ext", Kind::Iface) => format!("interface App extends {s} {{}}\ndeclare const app: App;"),
        ("ext", _) => format!("declare class App extends {s} {{}}"),
        ("sub", Kind::Iface) => {
            format!("interface App extends {s} {{ extra(): void }}\ndeclare function app(): App;")
        }
        ("sub", _) => {
            format!("declare class App extends {s} {{ extra(): void; }}\ndeclare const app: App;")
        }
        _ => {
            let (_, text) = INSTS.iter().find(|(name, _)| *name == inst)?;
            let ext = match kind {
                Kind::Iface => "implements",
                _ => "extends",
            };
            text.replace("{S0}", s0)
                .replace("{S}", &s)
                .replace("{EXT}", ext)
        }
    })
}

/// The text of a case, by the names of its choices, or `None` where they
/// don't make one: a member of a class alone in an interface, a call
/// signature in a class body, `default` under a bound that has none,
/// `impl` of a class, and a name that isn't listed. The base `nil` is no
/// member, for a holder that keys nothing: no case has it.
pub fn build(holder: &str, bound: &str, inst: &str, base: &str, member: &str) -> Option<String> {
    let (_, b, with_base) = BOUNDS.iter().find(|(name, ..)| *name == bound)?;
    let mm = MEMBERS.iter().find(|m| m.name == member)?;
    let g = match base {
        "nil" => "",
        _ => BASES.iter().find(|(name, _)| *name == base)?.1,
    };
    let (text, kind) = store(holder, b, g, mm.text)?;
    if mm.class && (kind == Kind::Iface || NO_CLASS_MEMBER.contains(&holder)) {
        return None;
    }
    // A call signature is no member of a class: the text doesn't parse.
    if matches!(mm.name, "call_sig_param" | "call_sig_ret") && CLASS_BODIES.contains(&holder) {
        return None;
    }
    if inst == "default" && !bound.contains("def") {
        return None;
    }
    if inst == "impl" && kind != Kind::Iface {
        return None;
    }
    let mut out = String::from(match with_base {
        true => PRELUDE_BASE,
        false => PRELUDE,
    });
    if base == "getpeer" {
        out.push_str(KEYED_DECL);
    }
    if !mm.extra.is_empty() {
        out.push_str(mm.extra);
        out.push('\n');
    }
    out.push_str(&text);
    if inst == "module" {
        out.push_str(&inst_text("const", kind)?.replace("declare ", "export "));
        let body = out.replace("declare ", "");
        return Some(format!("declare module \"lib\" {{\n{body}\n}}\n"));
    }
    out.push_str(&inst_text(inst, kind)?);
    out.push('\n');
    Some(out)
}

/// One case of the matrix, by the index of each choice in its table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Case {
    pub holder: usize,
    pub bound: usize,
    pub inst: usize,
    pub base: usize,
    pub member: usize,
}

impl Case {
    /// The case of `id`, `holder.bound.inst.base.member`.
    pub fn named(id: &str) -> Option<Case> {
        let names: Vec<&str> = id.split('.').collect();
        let [holder, bound, inst, base, member] = names[..] else {
            return None;
        };
        Some(Case {
            holder: HOLDERS.iter().position(|h| *h == holder)?,
            bound: BOUNDS.iter().position(|b| b.0 == bound)?,
            inst: INSTS.iter().position(|i| i.0 == inst)?,
            base: BASES.iter().position(|b| b.0 == base)?,
            member: MEMBERS.iter().position(|m| m.name == member)?,
        })
    }

    pub fn member(&self) -> &'static Member {
        &MEMBERS[self.member]
    }

    fn names(&self) -> [&'static str; 5] {
        [
            HOLDERS[self.holder],
            BOUNDS[self.bound].0,
            INSTS[self.inst].0,
            BASES[self.base].0,
            self.member().name,
        ]
    }

    pub fn id(&self) -> String {
        self.names().join(".")
    }

    /// Whether the prelude declares `Base`, which `Settings` extends.
    pub fn has_base(&self) -> bool {
        BOUNDS[self.bound].2
    }

    /// The control of this case's context: the same choices, with the
    /// empty member.
    pub fn control(&self) -> Case {
        Case { member: 0, ..*self }
    }

    /// Its text, where its choices make one ([`build`]).
    pub fn text(&self) -> Option<String> {
        let [holder, bound, inst, base, member] = self.names();
        build(holder, bound, inst, base, member)
    }
}

/// A case, of any choice of each table: a few have no text.
pub fn case(src: &mut Source) -> Case {
    Case {
        holder: src.below(HOLDERS.len()),
        bound: src.below(BOUNDS.len()),
        inst: src.below(INSTS.len()),
        base: src.below(BASES.len()),
        member: src.below(MEMBERS.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_whole() {
        assert_eq!(MEMBERS.len(), 346);
        assert_eq!(MEMBERS[0].name, "ctl");
        assert_eq!(MEMBERS[0].text, "");
        let count = |e: Expect| MEMBERS.iter().filter(|m| m.expect == e).count();
        assert_eq!((count(V), count(M), count(D)), (282, 41, 23));
        let mut names: Vec<&str> = MEMBERS.iter().map(|m| m.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), MEMBERS.len());
        assert_eq!(
            (HOLDERS.len(), BOUNDS.len(), INSTS.len(), BASES.len()),
            (18, 8, 26, 6)
        );
    }

    #[test]
    fn ids_read_back() {
        let case = Case::named("alias.basedef.ext.getpeer.inline_union").unwrap();
        assert_eq!(case.id(), "alias.basedef.ext.getpeer.inline_union");
        assert!(case.has_base());
        assert_eq!(case.control().id(), "alias.basedef.ext.getpeer.ctl");
        assert_eq!(Case::named("alias.basedef.ext.getpeer"), None);
        assert_eq!(Case::named("alias.basedef.ext.nil.ctl"), None);
    }
}
