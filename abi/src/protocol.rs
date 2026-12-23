//! The `tw` protocol names (IR.md §19).
//!
//! Imports the bridge provides are `(module, name)` pairs: the module is
//! `tw:<group>`, and the name is the member, or for typed operations the
//! subject type or path in canonical spelling ([`crate::key`]). Exports the
//! language provides are single names: typed operations join the op and
//! the subject with `:` (`tw:drop:Counter`), grouped ones join with `/`
//! (`tw:loop/tick`).
//!
//! These are the defaults. A [`crate::profile::Profile`] can rename any of
//! them ([`crate::profile::Profile::name`]).

/// The import module field of ambient globals (§5).
pub const GLOBAL: &str = "tw:js/global";

/// User keys never start with this, so they can't collide with protocol
/// names.
pub const PREFIX: &str = "tw:";

pub const INSTANCEOF: &str = "tw:instanceof";
pub const DESTROY: &str = "tw:destroy";
pub const CALL: &str = "tw:call";
pub const BOX: &str = "tw:box";
pub const UNBOX: &str = "tw:unbox";
pub const UNBOX_UNCHECKED: &str = "tw:unboxUnchecked";
pub const TRY_UNBOX: &str = "tw:tryUnbox";
pub const NEW: &str = "tw:new";
pub const ARR: &str = "tw:arr";
/// `(externref) -> i32` presence tests of a box: a `T?` box is none on
/// either empty (`nullish`), and a `T?!` box's inner none is `undefined`
/// (§13).
pub const IS: &str = "tw:is";
pub const IS_NULLISH: &str = "nullish";
pub const IS_UNDEFINED: &str = "undefined";
/// `() -> externref` constants: the unit box (a box's none) and the `Bool`
/// boxes. The table's constant range holds the same values (§13).
pub const CONST: &str = "tw:const";
pub const UNIT: &str = "unit";
pub const TRUE: &str = "true";
pub const FALSE: &str = "false";
pub const TAG: &str = "tw:tag";
pub const FUTURE: &str = "tw:future";
pub const LOOP: &str = "tw:loop";
/// `results = single` (§12): spilled result slots, popped by value type
/// (`("tw:ret", "i32")`) or pushed (`("tw:ret", "push:i32")`).
pub const RET: &str = "tw:ret";
/// `throws = js` (§15): `("tw:err", E)` reads a caught JS exception as `E`'s
/// arm and slots; `("tw:err", "set:E")` sets the error an export returns.
pub const ERR: &str = "tw:err";

pub const REALLOC: &str = "tw:realloc";
pub const FREE: &str = "tw:free";
pub const MEMORY: &str = "memory";
/// `stack = bridge` (§16): the language's shadow stack pointer, a mutable
/// global of the memory's pointer type, under the name wasm-ld gives it.
pub const STACK_POINTER: &str = "__stack_pointer";
/// The externref table's import module (§14). The bridge defines the
/// table, its bases and its allocator, and the language imports them.
pub const TABLE: &str = "tw:table";
/// The prefix of the names the language once exported for the table.
pub const TABLE_GROUP: &str = "tw:table/";
/// `("tw:table", "table")`: the `externref` table.
pub const TABLE_TABLE: &str = "table";
/// The table's index ranges, `0..stack_base..const_base..heap_base..`, as
/// immutable `i32` globals (§14).
pub const TABLE_STACK_BASE: &str = "stack_base";
pub const TABLE_CONST_BASE: &str = "const_base";
pub const TABLE_HEAP_BASE: &str = "heap_base";
/// `(i32 n) -> i32 base`: `n` consecutive slots from `heap_base` on.
pub const TABLE_ALLOC: &str = "alloc";
/// `(i32 base, i32 n)`: clears the slots and frees them.
pub const TABLE_FREE: &str = "free";
/// `(i32 slot) -> i32`: a new slot holding the same reference, 0 for null,
/// for a language that can't `table.get` (`refs = index`).
pub const TABLE_DUP: &str = "dup";
/// `(i32 slot) -> i32`: whether the slot holds null.
pub const TABLE_IS_NULL: &str = "is_null";
/// `(i32 dst, i32 src, i32 n)`: `table.copy`, into slots the language owns,
/// for one that can't write the table (an `arr<T>`'s reference run).
pub const TABLE_COPY: &str = "copy";
pub const TERMINATED: &str = "tw:terminated";
pub const LOOP_TICK: &str = "tw:loop/tick";
pub const LOOP_NEXT_SLEEP: &str = "tw:loop/next_sleep";
pub const FUTURE_WAKE: &str = "tw:future/wake";

/// The bases a bridge-defined table uses.
pub const DEFAULT_STACK_BASE: u32 = 1;
pub const DEFAULT_CONST_BASE: u32 = 128;
pub const DEFAULT_HEAP_BASE: u32 = 132;

/// The constants the bridge stores from `const_base`, in slot order.
pub const TABLE_CONSTANTS: [&str; 4] = ["undefined", "null", "true", "false"];

/// The budget the bridge passes to `tw:loop/tick` (§16).
pub const TICK_BUDGET: u32 = 64;

/// A bridge import.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Import {
    pub module: String,
    pub name: String,
}

impl Import {
    pub fn new(module: &str, name: impl Into<String>) -> Import {
        Import {
            module: module.into(),
            name: name.into(),
        }
    }
}

/// `("tw:instanceof", path)`: `(externref) -> i32`, classes only.
pub fn instanceof(class: &str) -> Import {
    Import::new(INSTANCEOF, class)
}

/// `("tw:destroy", F)` or `("tw:destroy", C)`: `(handle)`.
pub fn destroy(subject: &str) -> Import {
    Import::new(DESTROY, subject)
}

/// `("tw:call", F)`: call a JS function.
pub fn call(f: &str) -> Import {
    Import::new(CALL, f)
}

pub fn box_(t: &str) -> Import {
    Import::new(BOX, t)
}

pub fn unbox(t: &str) -> Import {
    Import::new(UNBOX, t)
}

/// Constructs an exported class through JS, named by its constructor's key.
pub fn new(ctor: &str) -> Import {
    Import::new(NEW, ctor)
}

pub fn try_unbox(t: &str) -> Import {
    Import::new(TRY_UNBOX, t)
}

pub fn unbox_unchecked(t: &str) -> Import {
    Import::new(UNBOX_UNCHECKED, t)
}

pub fn arr_len() -> Import {
    Import::new(ARR, "len")
}

pub fn arr_get(t: &str) -> Import {
    Import::new(ARR, format!("get<{t}>"))
}

/// The tag of an enum used in `throws`; `err` for the built-in.
pub fn tag(e: &str) -> Import {
    Import::new(TAG, e)
}

pub fn table_alloc() -> Import {
    Import::new(TABLE, TABLE_ALLOC)
}

pub fn table_free() -> Import {
    Import::new(TABLE, TABLE_FREE)
}

pub fn table_dup() -> Import {
    Import::new(TABLE, TABLE_DUP)
}

pub fn table_is_null() -> Import {
    Import::new(TABLE, TABLE_IS_NULL)
}

pub fn table_copy() -> Import {
    Import::new(TABLE, TABLE_COPY)
}

pub fn is_nullish() -> Import {
    Import::new(IS, IS_NULLISH)
}

pub fn is_undefined() -> Import {
    Import::new(IS, IS_UNDEFINED)
}

/// `("tw:const", c)`: `() -> externref`, for `c` one of [`UNIT`], [`TRUE`]
/// and [`FALSE`].
pub fn constant(c: &str) -> Import {
    Import::new(CONST, c)
}

/// The spill value types, by their `tw:ret` names.
pub const SPILL_TYPES: [&str; 5] = ["i32", "i64", "f32", "f64", "externref"];

pub const RET_PUSH: &str = "push:";
pub const ERR_SET: &str = "set:";
pub const ERR_GET: &str = "get:";

/// `("tw:ret", vt)`: pops the next spilled slot of an import's results.
pub fn ret_pop(vt: &str) -> Import {
    Import::new(RET, vt)
}

/// `("tw:ret", "push:vt")`: pushes the next slot of an export's results.
pub fn ret_push(vt: &str) -> Import {
    Import::new(RET, format!("{RET_PUSH}{vt}"))
}

/// `("tw:err", E)`: `(externref exn) -> i32 arm`, with the arm's slots
/// after it. Under `throws = status` it takes no exception: it maps the one
/// an import reported with [`STATUS_ERROR`].
pub fn err_read(e: &str) -> Import {
    Import::new(ERR, e)
}

/// `("tw:err", "get:")`: `() -> externref`, under `throws = status`: the JS
/// value of the kept exception, null for a foreign Wasm exception. Reading
/// leaves it kept.
pub fn err_take() -> Import {
    Import::new(ERR, ERR_GET)
}

/// `("tw:err", "set:")`: `(externref)`, under `throws = status`: the JS
/// value an entry throws in place of its results, or with null the kept
/// exception, as it was thrown, which traps with none kept.
pub fn err_rethrow() -> Import {
    Import::new(ERR, ERR_SET)
}

/// The leading `i32` of an import's results under `throws = status`
/// (§15): it returned.
pub const STATUS_OK: i32 = 0;
/// It threw a JS exception, mapped to its `throws` enum: read with
/// `("tw:err", E)`.
pub const STATUS_ERROR: i32 = 1;
/// It threw anything else: a JS exception with no `throws` enum, taken
/// with `("tw:err", "get:")`, or a foreign Wasm exception.
pub const STATUS_EXCEPTION: i32 = 2;

/// The `tw` groups every operation of which reports a status under
/// `throws = status` (§15), with [`GLOBAL`], the IR members: `tw:new`,
/// `tw:call`, `tw:unbox` and `tw:unboxUnchecked` (a value's lowering reads
/// its properties), and `tw:arr` (an array's own code).
pub const STATUS_GROUPS: &[&str] = &[GLOBAL, NEW, CALL, UNBOX, UNBOX_UNCHECKED, ARR];

/// The `tw` groups whose operations of a name prefix report a status:
/// `tw:future` `get<T,E>`.
pub const STATUS_PREFIXED: &[(&str, &str)] = &[(FUTURE, "get<")];

/// Whether an import of the default group `group` reports a status under
/// `throws = status` (§15): every operation that can run JS code does,
/// unless it can't throw. That's [`STATUS_GROUPS`], [`STATUS_PREFIXED`],
/// and every module that isn't a `tw:` group (a module spec's members).
/// The rest run no JS code, or guard what they run.
pub fn reports_status(group: &str, name: &str) -> bool {
    STATUS_GROUPS.contains(&group)
        || STATUS_PREFIXED
            .iter()
            .any(|(g, p)| *g == group && name.starts_with(p))
        || !group.starts_with(PREFIX)
}

/// `("tw:err", "set:E")`: `(i32 arm, slots...)`.
pub fn err_set(e: &str) -> Import {
    Import::new(ERR, format!("{ERR_SET}{e}"))
}

pub fn future_state() -> Import {
    Import::new(FUTURE, "state")
}

/// `get<T>`, or `get<T,E>` for a rejection enum other than `err` (§16).
pub fn future_get(t: &str, e: &str) -> Import {
    let subject = if e == crate::ir::ERR {
        t.to_string()
    } else {
        format!("{t},{e}")
    };
    Import::new(FUTURE, format!("get<{subject}>"))
}

/// The bytes of a canonical name outside its quoted strings, each with
/// its offset: a quoted module spec or name holds any character (§2, §3).
pub fn unquoted(s: &str) -> impl Iterator<Item = (usize, u8)> + '_ {
    let (mut quoted, mut escaped) = (false, false);
    s.bytes().enumerate().filter(move |&(_, c)| {
        if quoted {
            match c {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => quoted = false,
                _ => {}
            }
            return false;
        }
        quoted = c == b'"';
        !quoted
    })
}

/// The `T` and `E` of a `get` name's subject: `E` follows the last comma
/// outside every bracket and quoted string, and is `err` when there's
/// none.
pub fn split_future_subject(s: &str) -> (&str, &str) {
    let bytes = s.as_bytes();
    let mut depth = 0i32;
    let mut at = None;
    for (i, c) in unquoted(s) {
        match c {
            b'<' | b'(' => depth += 1,
            b'>' if i > 0 && bytes[i - 1] == b'-' => {}
            b'>' | b')' => depth -= 1,
            b',' if depth == 0 => at = Some(i),
            _ => {}
        }
    }
    match at {
        Some(i) => (s[..i].trim(), s[i + 1..].trim()),
        None => (s.trim(), crate::ir::ERR),
    }
}

pub fn future_error(e: &str) -> Import {
    Import::new(FUTURE, format!("error<{e}>"))
}

pub fn future_cancel() -> Import {
    Import::new(FUTURE, "cancel")
}

pub fn future_add_listener() -> Import {
    Import::new(FUTURE, "add_listener")
}

pub fn future_remove_listener() -> Import {
    Import::new(FUTURE, "remove_listener")
}

/// `(externref f) -> i32`, under `jspi = on`: suspends until `f` settles.
pub fn future_suspend() -> Import {
    Import::new(FUTURE, "suspend")
}

pub fn future_new() -> Import {
    Import::new(FUTURE, "new")
}

pub fn future_resolve(t: &str) -> Import {
    Import::new(FUTURE, format!("resolve<{t}>"))
}

pub fn future_reject(e: &str) -> Import {
    Import::new(FUTURE, format!("reject<{e}>"))
}

pub fn future_states() -> Import {
    Import::new(FUTURE, "states")
}

pub fn future_add_listener_list() -> Import {
    Import::new(FUTURE, "add_listener_list")
}

pub fn future_remove_listener_list() -> Import {
    Import::new(FUTURE, "remove_listener_list")
}

/// `(W(arr<Any>)) -> i32`, under `jspi = on`: suspends until one of the
/// futures settles.
pub fn future_suspend_list() -> Import {
    Import::new(FUTURE, "suspend_list")
}

pub fn loop_work_available() -> Import {
    Import::new(LOOP, "work_available")
}

pub fn loop_drop() -> Import {
    Import::new(LOOP, "drop")
}

/// `tw:call:F`: the trampoline of a callback type the language provides.
pub fn call_export(f: &str) -> String {
    format!("{CALL}:{f}")
}

/// `tw:drop:F` / `tw:drop:C`: linear-profile finalizers.
pub fn drop_export(subject: &str) -> String {
    format!("tw:drop:{subject}")
}

/// A future's state: `("tw:future", "state")`, and each byte of `states`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum FutureState {
    Pending = 0,
    Fulfilled = 1,
    Rejected = 2,
}

/// `tw:terminated` states.
pub const LIVE: i32 = 0;
pub const TERMINATED_STATE: i32 = 1;
