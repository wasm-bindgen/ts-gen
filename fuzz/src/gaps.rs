//! The gaps: every step the fuzzer takes around a defect that isn't fixed
//! yet, and nothing else of the fuzzer knows of one.
//!
//! A [`Gap`] is one entry of the README's "Gaps", with its issues. A step
//! is a function here that a generator or an oracle calls where it would
//! write, or take, the shape the defect is about: it asks [`open`] first,
//! and does nothing for a gap that is closed, so the shape is written.
//! `--close <issue>` closes a gap for a run, which shows whether its defect
//! still reproduces, and `--stale` does so for each in turn. A gap with no
//! issue yet is closed by its name.
//!
//! Fixing a defect is deleting its `Gap`: the compiler then names each of
//! its steps, and a `Gap` no step asks for is dead code.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ts_gen_abi::ir::Type;
use ts_gen_abi::json::Json;
use ts_gen_abi::key::Keys;
use ts_gen_abi::resolve::{Context, Target};

use crate::gen::dts::{Arms, Dts, For, Keyed, Leaf, Param, Ty, NULL};
use crate::gen::valid::Within;
use crate::oracle::names::{field, holds, string};

/// What the README and the tracker say of a gap, and the oracles that
/// find its defect once it's closed.
struct About {
    name: &'static str,
    issues: &'static [u32],
    title: &'static str,
    oracles: &'static [&'static str],
}

/// Declares [`Gap`] and, beside it, what is said of each variant. The
/// table names no variant, so only a step does: one that no step asks
/// for is never constructed, which is a warning.
macro_rules! gaps {
    ($($name:ident: [$($issue:literal),*], $title:literal, [$($oracle:literal),+];)+) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub(crate) enum Gap {
            $($name,)+
        }

        /// In the order of `Gap`, which is the README's.
        const ABOUT: &[About] = &[
            $(About {
                name: stringify!($name),
                issues: &[$($issue),*],
                title: $title,
                oracles: &[$($oracle),+],
            },)+
        ];
    };
}

gaps! {
    AliasSelfApplied: [267], "A generic alias applied to itself",
        ["validate-accepts", "layout-total", "alias-transparent", "mono-refines"];
    RuleThroughAlias: [268], "A rule broken through an alias",
        ["validate-accepts", "layout-total", "alias-transparent"];
    ElementNoWire: [269], "An array element with no wire value",
        ["layout-total", "bridge-total"];
    UnitBoxBoth: [271], "`Unit?!`",
        ["layout-total", "validate-accepts"];
    UnitVariant: [356], "A `unit` arm's variant under an empty",
        ["layout-total", "bridge-total"];
    LiteralTest: [287], "A literal type tested from JS",
        ["bridge-total", "names-link"];
    RecursiveAliasBridge: [288, 307], "A recursive alias where the bridge tests or translates",
        ["bridge-total", "names-link"];
    TwoConstructors: [308], "Two constructors of an exported class",
        ["bridge-total", "names-link"];
    GcInLinearPayload: [309], "A GC value in a linear array's payload",
        ["bridge-total", "names-link"];
    EnumThroughFn: [306], "An enum that reaches itself through a function type",
        ["layout-total", "alias-transparent"];
    RecursiveName: [282], "A recursive alias's name, read back",
        ["names-link", "spelling-reads-back"];
    GenericArgNoValue: [312], "A generic alias's argument that isn't a value",
        ["lower-total", "lower-siblings"];
    OverloadName: [313, 314], "An overload's name, taken already",
        ["lower-total", "names-grow"];
    PromotedAlias: [316], "An alias promoted to an interface",
        ["lower-siblings", "lower-total"];
    NoValueOrLiteral: [291, 292], "A type with no value, and one literal",
        ["lower-siblings"];
    NullishReach: [293, 315], "`@tw-nullish` out of reach",
        ["lower-siblings"];
    RustSkips: [295, 296, 297, 298, 299, 300, 320], "A binding the Rust generator skips",
        ["rust-total", "rust-siblings"];
    RustLiteralAlias: [321], "Literals an alias has too, written out",
        ["rust-siblings"];
    RustUnchecked: [318], "What `rust-total` doesn't look for",
        ["rust-total"];
    KeyedByAddition: [], "A whole interface, keyed by what is added",
        ["names-grow"];
    ReopenedByAddition: [], "A lib's generic, declared again by what is added",
        ["names-grow"];
}

/// The gaps closed for this run, a bit for each by its place in `Gap`.
static CLOSED: AtomicU64 = AtomicU64::new(0);

/// Whether `gap`'s defect is stepped around. Every step asks.
pub(crate) fn open(gap: Gap) -> bool {
    CLOSED.load(Ordering::Relaxed) & (1 << gap as u32) == 0
}

/// Closes the gaps of each issue of `issues` (`306,#308`), or `all`, for
/// the rest of the run: their steps aren't taken. A gap with no issue is
/// closed by its name (`KeyedByAddition`). Gives their titles.
pub fn close(issues: &str) -> Result<Vec<&'static str>, String> {
    let mut closed = 0;
    for issue in issues.split(',') {
        let number = issue.trim_start_matches('#').parse::<u32>().ok();
        let named = |gap: &About| {
            let unfiled = gap.issues.is_empty() && issue == gap.name;
            issue == "all" || unfiled || number.is_some_and(|n| gap.issues.contains(&n))
        };
        let gaps = (0..ABOUT.len()).filter(|at| named(&ABOUT[*at]));
        let bits = gaps.fold(0, |bits, at| bits | 1 << at);
        if bits == 0 {
            return Err(format!("no gap has the issue `{issue}`"));
        }
        closed |= bits;
    }
    CLOSED.fetch_or(closed, Ordering::Relaxed);
    let closed = (0..ABOUT.len()).filter(|at| closed & 1 << at != 0);
    Ok(closed.map(|at| ABOUT[at].title).collect())
}

/// Closes each gap alone, in turn, and runs its oracles for `budget`. Gives
/// `line` each gap with the failure that shows its defect, or with none:
/// a step that is wider than its defect, a defect that is fixed, or one
/// the budget doesn't reach.
pub fn stale(budget: Duration, mut line: impl FnMut(String)) {
    let before = CLOSED.load(Ordering::Relaxed);
    for (at, gap) in ABOUT.iter().enumerate() {
        CLOSED.store(1 << at, Ordering::Relaxed);
        let share = budget / gap.oracles.len() as u32;
        let found = gap.oracles.iter().find_map(|name| {
            let oracle = crate::oracle(name).expect("a gap's oracle");
            let start = Instant::now();
            let mut seeds = (0u64..).take_while(|_| start.elapsed() < share);
            seeds.find_map(|seed| {
                let failure = crate::run_seed(oracle, seed, false).err()?;
                let what = failure.message.lines().next().unwrap_or_default();
                Some(format!("{name} --seed {seed}: {what}"))
            })
        });
        let issues: Vec<String> = gap.issues.iter().map(|n| format!("#{n}")).collect();
        let issues = match gap.issues {
            [] => "no issue".to_string(),
            _ => issues.join(","),
        };
        let found = found.unwrap_or("no failure".into());
        line(format!("{:21} {issues:9} {found}", gap.name));
    }
    CLOSED.store(before, Ordering::Relaxed);
}

/// #267: no alias is named in an alias's arguments. A reference there
/// reads as a back-edge of the alias it's an argument to.
pub(crate) fn no_alias_in_args() -> bool {
    open(Gap::AliasSelfApplied)
}

/// #267, for `gen::valid`: whether no alias is named at `at`.
pub(crate) fn no_alias(at: Within) -> bool {
    at.alias_args && no_alias_in_args()
}

/// #267: no payload enum is named in an alias's arguments either. Its
/// payloads could name the alias.
pub(crate) fn no_payload_enum(at: Within) -> bool {
    at.alias_args && open(Gap::AliasSelfApplied)
}

/// #268: no `?` on an alias's own parameter, in its body. The argument
/// could be `unit`, or have a `?` of its own, and the rule isn't checked
/// on the expansion.
pub(crate) fn param_takes_no_empty(at: Within, param: bool) -> bool {
    at.alias_body && param && open(Gap::RuleThroughAlias)
}

/// Whether no `unit` is written at `at`.
///
/// #269: inside an array's element, where a tuple of units has no element
/// type. #268: in an alias's arguments, which its body may put in an
/// array, and in its body. A bound is repeated as an argument wherever
/// its class is named, so it's held to both.
pub(crate) fn no_unit(at: Within) -> bool {
    let (element, alias) = (open(Gap::ElementNoWire), open(Gap::RuleThroughAlias));
    at.element && element
        || (at.alias_args || at.alias_body) && alias
        || at.bound && (element || alias)
}

/// #269: no key parameter as an array's element, which a variant gives a
/// literal type, as for `unit`.
pub(crate) fn no_key_element() -> bool {
    open(Gap::ElementNoWire)
}

/// #271: no `Unit?!`, whose unboxed `unit?` is invalid.
pub(crate) fn no_both_empties(inner: &Type) -> bool {
    *inner == Type::UnitBox && open(Gap::UnitBoxBoth)
}

/// Whether an import's parameter takes no enum an arm of which derives a
/// variant that takes `derived`.
///
/// #356: `unit` under an empty, the parameter's over a `unit` arm, which
/// validates and has no layout. #271: `Unit?!`.
pub(crate) fn no_variant(derived: &Type) -> bool {
    let (mut inner, mut empties) = (derived, 0);
    while let Type::Nullable(t, _) = inner {
        (inner, empties) = (t, empties + 1);
    }
    match inner {
        Type::Unit => empties > 0 && open(Gap::UnitVariant),
        Type::UnitBox => empties == 2 && open(Gap::UnitBoxBoth),
        _ => false,
    }
}

/// The imports the layout `j` of the lowered JSON gives that `names-link`
/// leaves out, each by its path from `j`: the bridge doesn't take them.
pub(crate) fn unlinked(j: &Json) -> Vec<&'static str> {
    fn recursive(j: &Json) -> bool {
        string(j, "kind") == Some("rec")
    }
    let inner = |key, test| field(j, key).is_some_and(|v| holds(v, test));
    let read_back = open(Gap::RecursiveName);
    let mut out: Vec<&'static str> = Vec::new();
    match (string(j, "kind"), string(j, "of")) {
        // #282: named with a recursive alias, which the bridge reads back
        // as its unrolling, and so asks a trampoline of that name for.
        (Some("fn"), _) if read_back && holds(j, recursive) => {
            out.extend(["call", "box.import", "unbox.import"])
        }
        (Some("host"), Some("box")) if read_back && inner("inner", recursive) => {
            out.extend(["box", "unbox"])
        }
        (Some("host"), Some("future")) if read_back && inner("value", recursive) => {
            out.push("resolve")
        }
        _ => {}
    }
    out
}

/// What the bridge refuses of a valid IR, by the shape of its message with
/// `…` for any text and `#` for an integer. A refusal of any other shape,
/// or of a closed gap's, is a failure.
const REFUSALS: &[(Gap, &str)] = &[
    (Gap::LiteralTest, "an arm test for `\"…\"`"),
    (Gap::RecursiveAliasBridge, "an arm test for `fn(…`"),
    (Gap::RecursiveAliasBridge, "an arm test for `(fn(…`"),
    (Gap::RecursiveAliasBridge, "translating `fn(…`"),
    (Gap::RecursiveAliasBridge, "translating `(fn(…`"),
    (
        Gap::TwoConstructors,
        "`….new…` and `….new…` can't be told apart by their arguments",
    ),
    (
        Gap::GcInLinearPayload,
        "`…`: the payload `…` mixes GC and other values inside a linear `T[]`",
    ),
];

/// Whether `message` is of `shape`: its text, with anything for each `…`,
/// or an integer for its `#`.
fn shaped(shape: &str, message: &str) -> bool {
    if let Some((before, after)) = shape.split_once('#') {
        let number = message.strip_prefix(before);
        let number = number.and_then(|m| m.strip_suffix(after));
        return number.is_some_and(|n| n.parse::<i64>().is_ok());
    }
    let mut parts = shape.split('…');
    let Some(mut rest) = message.strip_prefix(parts.next().unwrap_or("")) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

/// Whether an open gap accounts for the bridge's refusal `message`.
pub(crate) fn refused(message: &str) -> bool {
    let listed = |(gap, shape): &(Gap, &str)| open(*gap) && shaped(shape, message);
    REFUSALS.iter().any(listed)
}

/// #306: a recursive alias takes none of `holders`, the enums whose arm
/// holds it. Such an enum validates, and has a layout or not by where the
/// alias names it.
pub(crate) fn taken_by_alias(holders: Vec<usize>) -> Vec<usize> {
    match open(Gap::EnumThroughFn) {
        true => Vec::new(),
        false => holders,
    }
}

/// Whether `spelling-reads-back` skips `t`, a type of a member in `cx`.
///
/// #282: one that names a recursive alias, whose spelling reads back as
/// its unrolling.
pub(crate) fn respelled(keys: &Keys<'_>, cx: &Context<'_>, t: &Type) -> bool {
    let mut found = false;
    t.walk(&mut |t| {
        let Type::Named(r) = t else { return };
        let symbols = &keys.symbols;
        found |= match symbols.resolve(&r.path, cx) {
            Some(Target::Decl(loc, _)) => symbols.recursive(loc) && open(Gap::RecursiveName),
            _ => false,
        };
    });
    found
}

fn rust(g: &Dts) -> bool {
    g.target == For::Rust
}

/// Whether `t` has a `null` and an `undefined`.
fn has_both(g: &Dts, t: &Ty) -> bool {
    let arms = g.arms(t);
    arms.null && arms.undefined
}

/// #295 to #300, #320: no utility type, for Rust, inside a function type
/// that is inside another type, which skips its member.
pub(crate) fn no_utility(g: &Dts) -> bool {
    rust(g) && g.nested && open(Gap::RustSkips)
}

/// Whether a generic alias isn't given `arg`.
///
/// #312: an argument with no value (`null`, `undefined`, `never`), with
/// `undefined`, or that is `any` or `unknown`, where an empty isn't
/// applied to what's substituted. #295 to #300, #320: for Rust, one that
/// holds an empty, a function type, `any` or `unknown`.
pub(crate) fn arg_unread(g: &Dts, arg: &Ty) -> bool {
    let arms = g.arms(arg);
    let unread = |t: &Ty| {
        let arms = g.arms(t);
        arms.null || arms.undefined || arms.top() || matches!(t, Ty::Fn(..))
    };
    (arms.values.is_empty() || arms.undefined || arms.top()) && open(Gap::GenericArgNoValue)
        || rust(g) && g.any(arg, &unread) && open(Gap::RustSkips)
}

/// #313, #314: a member's name ends in `x`, and not in a digit, as an
/// overload the producer renames does.
pub(crate) fn member_name(name: String) -> String {
    match open(Gap::OverloadName) {
        true => name + "x",
        false => name,
    }
}

/// #313, #314: whether a text is left unread for two of its members
/// having one key, as two overloads that differ in their result do.
pub(crate) fn key_shared(shared: bool) -> bool {
    shared && open(Gap::OverloadName)
}

/// #313, #314: whether an alias keeps its parameter: not one its `body`
/// leaves out, where two overloads lower to one key.
pub(crate) fn keeps_param(generic: bool, body: &Ty) -> bool {
    generic && (body.any(|t| *t == Ty::Word("X")) || !open(Gap::OverloadName))
}

/// Whether alias `i` isn't named where the type being written stands.
///
/// #313, #314: an alias of a function type in an overload's parameters,
/// where two overloads lower to one key. #295 to #300, #320: for Rust, in
/// a tuple.
pub(crate) fn alias_unnamed(g: &Dts, i: usize) -> bool {
    // A function type itself, or through another alias or a utility
    // type, which the IR keeps an alias for.
    let function = || {
        let arms = g.arms(&g.aliases[i].body);
        arms.values.iter().any(|t| matches!(t, Ty::Fn(..)))
    };
    g.overloaded && function() && open(Gap::OverloadName)
        || rust(g) && g.tuple && open(Gap::RustSkips)
}

/// #316: whether an alias of `t` is promoted to an interface of its own,
/// with no members: a utility type that leaves a class, or a class with an
/// argument that is evaluated.
fn promoted(g: &Dts, t: &Ty) -> bool {
    let utility = |name: &str| matches!(name, "NonNullable" | "Exclude" | "Partial");
    let evaluated = |t: &Ty| match t {
        Ty::Index(..) => true,
        Ty::Ref(name, _) => utility(name),
        _ => false,
    };
    let Ty::Ref(name, args) = t else {
        return false;
    };
    match name.as_str() {
        "NonNullable" | "Exclude" => {
            let class = |t: &Ty| matches!(t, Ty::Ref(..) | Ty::Word("object"));
            g.arms(t).values.iter().any(class)
        }
        "Partial" | "Array" | "ReadonlyArray" | "Record" => false,
        _ => match (g.aliases.iter().find(|a| a.name == *name), args.first()) {
            (Some(a), Some(arg)) => promoted(g, &a.body.subst(arg)),
            (Some(a), None) => promoted(g, &a.body),
            (None, _) => args.iter().any(|t| g.any(t, &evaluated)),
        },
    }
}

/// Whether an alias isn't given `body`.
///
/// #316: a type an alias is promoted for. #295 to #300, #320: for
/// Rust, one with an empty, at any depth both, or a generic alias's
/// function type.
pub(crate) fn body_unread(g: &Dts, body: &Ty) -> bool {
    let arms = g.arms(body);
    let empty = arms.null || arms.undefined || g.any(body, &|t| has_both(g, t));
    let applied = matches!(body, Ty::Ref(_, args) if !args.is_empty())
        && arms.values.iter().any(|t| matches!(t, Ty::Fn(..)));
    promoted(g, body) && open(Gap::PromotedAlias)
        || rust(g) && (empty || applied) && open(Gap::RustSkips)
}

/// The members of `gen::dts::siblings` that are written of a type: a
/// member a gap is about isn't, so what the spec says of it goes
/// unchecked.
pub(crate) struct Siblings {
    /// The `_s` members, through `type S`.
    pub(crate) aliased: bool,
    /// `lead_g` and `res_g`, through `type G<X> = X`.
    pub(crate) generic: bool,
    /// `last_g` and `prop_g`.
    pub(crate) generic_last: bool,
    /// The members that nest the type.
    pub(crate) nested: bool,
    pub(crate) later: bool,
    /// The `later` members through `type SP = Promise<T>`.
    pub(crate) later_s: bool,
    pub(crate) nn: bool,
    pub(crate) nul: bool,
    pub(crate) nul_s: bool,
}

impl Siblings {
    pub(crate) fn of(g: &Dts, t: &Ty) -> Siblings {
        let arms = g.arms(t);
        let empty = arms.values.is_empty();

        // #291, #292: no `_s`, `_g` or nested member for a type with no
        // value, which reads as `Any!` in one place and `Any?` in another
        // and, where it's `never`, as `unit` through an alias; nor for
        // one string literal, a constant argument written out or
        // through an alias, and `str` nested.
        let valued = open(Gap::NoValueOrLiteral);
        let literal = arms.literal() && valued;
        let never = empty && !arms.null && !arms.undefined && valued;
        let empty = empty && valued;

        // #316: no `_s` member for a type an alias is promoted for.
        let promoted = promoted(g, t) && open(Gap::PromotedAlias);

        // And no `later` member through `SP` for a `Promise` of a type
        // that is evaluated, an alias of which is promoted too.
        let promise = Ty::apply("Promise", t.clone());
        let promised = self::promoted(g, &promise) && open(Gap::PromotedAlias);

        // #312: no `_g` member for `any` or `unknown`, which an empty
        // beside a generic alias marks, and none for an `undefined` where
        // the type written out leaves a parameter or a setter out.
        let argument = open(Gap::GenericArgNoValue);
        let (top, undefined) = (arms.top() && argument, arms.undefined && argument);

        // For Rust, no `_s` member and no `later`. #321: for a union of
        // literals, which is a constant per literal written out. #316:
        // for a promoted alias, which is declared unknown.
        let literals = matches!(t, Ty::Union(ts) if ts.iter().any(|t| matches!(t, Ty::Lit(_))));
        let unread = literals && open(Gap::RustLiteralAlias) || promoted;
        let unread = rust(g) && unread;

        // #293, #315: no `nul` for a type with a `null` where
        // `@tw-nullish` leaves it, and no `nul_s` for one with a `null`
        // at all, which it leaves through an alias.
        let nullish = open(Gap::NullishReach);
        let null_inside = g.any(t, &|t| *t == NULL) && nullish;
        let null_out_of_reach = !nullish_reaches(g, t) && nullish;

        let aliases = !literal && !promoted && !never;
        let generic = !literal && !empty && !top;
        let nested = !literal && !empty;
        let later = nested && !unread;
        Siblings {
            aliased: aliases && !unread,
            generic,
            generic_last: generic && !undefined,
            nested,
            later,
            later_s: later && !promised,
            nn: !empty,
            nul: !null_out_of_reach,
            nul_s: aliases && !null_inside,
        }
    }
}

/// Whether every `null` of `t` is one `@tw-nullish` collapses: an arm of
/// its union, or of an array's element or a type argument, and not one in
/// a tuple, a function type, an indexed access, an alias or a utility
/// type.
fn nullish_reaches(g: &Dts, t: &Ty) -> bool {
    match t {
        Ty::Word(_) | Ty::Lit(_) => true,
        Ty::Union(ts) => ts.iter().all(|t| nullish_reaches(g, t)),
        Ty::Array(t) => nullish_reaches(g, t),
        Ty::Ref(name, args) if !g.aliases.iter().any(|a| a.name == *name) => {
            let utility = matches!(name.as_str(), "NonNullable" | "Exclude" | "Partial");
            match utility {
                true => !g.any(t, &|t| *t == NULL),
                false => args.iter().all(|t| nullish_reaches(g, t)),
            }
        }
        t => !g.any(t, &|t| *t == NULL),
    }
}

/// #295 to #300, #320: for Rust, no function type in a tuple. Each step
/// of these issues is around a shape that skips the member it's in.
pub(crate) fn no_function(g: &Dts) -> bool {
    rust(g) && g.tuple && open(Gap::RustSkips)
}

/// #295 to #300, #320: for Rust, whether the indexed access `t` isn't
/// written: an optional `any` or `unknown`, a literal union, which a
/// property has too, and in a tuple what a tuple doesn't hold.
pub(crate) fn index_unread(g: &Dts, t: &Ty) -> bool {
    let arms = g.arms(t);
    let unread = arms.top() && (arms.null || arms.undefined)
        || arms.values.iter().any(|t| matches!(t, Ty::Lit(_)))
        || g.tuple && g.any(t, &|t| matches!(t, Ty::Fn(..)) || Arms::top_word(t));
    rust(g) && unread && open(Gap::RustSkips)
}

/// #295 to #300, #320: for Rust, a literal union is written only as a
/// member's own type, inside no other, and not in an overload or under a
/// type parameter.
pub(crate) fn no_literals(g: &Dts) -> bool {
    let away = g.inside > 0 || g.overloaded || g.tparam.is_some();
    rust(g) && away && open(Gap::RustSkips)
}

/// #295 to #300, #320: for Rust, whether `leaf` isn't written: a literal
/// alone, `any` or `unknown` in a tuple, and `object` in an overload.
pub(crate) fn leaf_unread(g: &Dts, leaf: Leaf) -> bool {
    let unread = leaf == Leaf::Literal
        || leaf == Leaf::Top && g.tuple
        || leaf == Leaf::Object && g.overloaded;
    rust(g) && unread && open(Gap::RustSkips)
}

/// #295 to #300, #320: for Rust, no empty beside `any`, `unknown`, `never`
/// or a literal, and none in an overload's parameter.
pub(crate) fn takes_no_empty(g: &Dts, inner: &Ty) -> bool {
    if !rust(g) || !open(Gap::RustSkips) {
        return false;
    }
    let arms = g.arms(inner);
    let literal = arms.values.iter().any(|t| matches!(t, Ty::Lit(_)));
    arms.values.is_empty() || arms.top() || literal || g.overloaded
}

/// #295 to #300, #320: for Rust, a literal union has no empty.
pub(crate) fn literals_take_no_empty(g: &Dts) -> bool {
    rust(g) && open(Gap::RustSkips)
}

/// #295 to #300, #320: for Rust, whether a parameter is required: an
/// overload's, and a function type's or an optional method's.
pub(crate) fn required(g: &Dts) -> bool {
    rust(g) && (g.function || g.overloaded) && open(Gap::RustSkips)
}

/// #295 to #300, #320: for Rust, an overload's parameter of type `ty` has
/// no empty.
pub(crate) fn param_unread(g: &Dts, ty: &Ty) -> bool {
    // An optional property's `undefined` is one, where it's indexed.
    let empty = |t: &Ty| {
        let arms = g.arms(t);
        arms.null || arms.undefined
    };
    rust(g) && g.overloaded && g.any(ty, &empty) && open(Gap::RustSkips)
}

/// #295 to #300, #320: for Rust, no parameter that is an index of `map`
/// by its key where a property of the map is a `T | null` and no
/// `undefined`, or isn't known: what the index reads is then a `T!`, and
/// its member is skipped for "a nullable parameter".
pub(crate) fn lookup_unbound(g: &Dts, map: &Keyed) -> bool {
    let null = |(optional, ty): &(bool, Ty)| {
        let arms = g.arms(ty);
        arms.null && !arms.undefined && !optional
    };
    let null = map.props.as_ref().is_none_or(|ps| ps.iter().any(null));
    rust(g) && null && open(Gap::RustSkips)
}

/// No issue yet, so no `Gap`, and nothing closes it: whether no map
/// extends `parent`, a dictionary with a property whose type holds a
/// literal inside another type. The property's enum is named for the
/// dictionary where it reads it and for the child where the child's
/// object constructor takes it, which doesn't validate:
/// "`@js(object)`: the property `p` is `arr<IP>`, which doesn't hold
/// `p: arr<KmP>`".
pub(crate) fn parent_unread(g: &Dts, parent: &Keyed) -> bool {
    let literal = |t: &Ty| matches!(t, Ty::Lit(_));
    let inside = |(_, ty): &(bool, Ty)| {
        let arms = g.arms(ty);
        let holds = |t: &Ty| !literal(t) && g.any(t, &literal);
        arms.values.iter().any(holds)
    };
    parent
        .props
        .as_ref()
        .is_some_and(|ps| ps.iter().any(inside))
}

/// No issue yet, so no `Gap`, and nothing closes it: whether no index
/// reads `map`, two properties of which are one generic class at two
/// arguments. What the index reads with its key erased is then the class
/// with no argument, which doesn't validate: "`Holder` takes 1 type
/// arguments, not 0".
pub(crate) fn lookup_unread(g: &Dts, map: &Keyed) -> bool {
    let mut classes: Vec<Ty> = Vec::new();
    for (_, ty) in map.props.iter().flatten() {
        classes.extend(g.arms(ty).values);
    }
    let apart = |a: &Ty, b: &Ty| match (a, b) {
        (Ty::Ref(a, to), Ty::Ref(b, with)) => {
            let wire = matches!(a.as_str(), "Array" | "ReadonlyArray" | "Promise");
            a == b && to != with && !wire
        }
        _ => false,
    };
    classes.iter().any(|a| classes.iter().any(|b| apart(a, b)))
}

/// No issue yet, closed by its name: whether the part a text is grown by
/// keys only the maps it declares itself, with no bound on a generic's
/// type parameter, which the producer reads no key of. An interface
/// that nothing reached keys is whole. The first declaration reached
/// to key one makes it a `type interface`, which has properties and no
/// member to call, so keyed by one that is added the names of its
/// members are gone, which `names-grow` holds of no addition.
pub(crate) fn keys_its_own() -> bool {
    open(Gap::KeyedByAddition)
}

/// The same gap: whether a text that is grown indexes no dictionary by
/// a literal. An index makes a map of a dictionary nothing names as a
/// value, once what it is written in is reached: an alias of the first
/// part, by a variable that is added.
pub(crate) fn no_index(g: &Dts) -> bool {
    g.grown && open(Gap::KeyedByAddition)
}

/// No issue yet, closed by its name: whether the part a text is grown by
/// declares no generic of TypeScript's lib again. One the input declares
/// is the input's interface wherever it is named, and no longer the
/// `future`, the set or the map the producer reads it as undeclared, so
/// declared by what is added it retypes each member of the first part
/// that names it, which `names-grow` holds of no addition.
pub(crate) fn reopens_none(g: &Dts) -> bool {
    g.adding && open(Gap::ReopenedByAddition)
}

/// #295 to #300, #320: for Rust, no rest after a parameter of `params`
/// with both empties, and none in an overload.
pub(crate) fn no_rest(g: &Dts, params: &[Param]) -> bool {
    let both = |p: &Param| {
        let arms = g.arms(&p.ty);
        arms.null && (arms.undefined || p.optional)
    };
    rust(g) && (g.overloaded || params.iter().any(both)) && open(Gap::RustSkips)
}

/// #295 to #300, #320: for Rust, a namespace doesn't name its own class
/// `name`, which it would by its qualified name.
pub(crate) fn own_class(g: &Dts, name: &str) -> bool {
    let ns = g.namespace.as_ref();
    let own = ns.is_some_and(|ns| name.starts_with(&format!("{ns}.")));
    rust(g) && own && open(Gap::RustSkips)
}

/// #295 to #300, #320: for Rust, a setter takes no empty beside `any` or
/// `unknown`, the type its getter gives.
pub(crate) fn setter_takes_no_empty(g: &Dts, get: &Ty) -> bool {
    rust(g) && g.arms(get).top() && open(Gap::RustSkips)
}

/// #318: `rust-total` looks for no import of a member of the IR's
/// `Record`, which Rust reads as `Object<V>` and declares no type for.
pub(crate) fn owner_unlooked(owner: &str, declared: bool) -> bool {
    !declared && matches!(owner, "Record" | "NumberRecord") && open(Gap::RustUnchecked)
}

/// The layouts `gen::valid` doesn't reach, of `tests/smoke.rs`, each a
/// kind in a position. #269: a key's literal type in an array's element. #306:
/// a back-edge in the arm of an enum its recursive alias takes.
pub fn not_reached() -> Vec<(&'static str, &'static str)> {
    const NOT_REACHED: &[(Gap, &str, &str)] = &[
        (Gap::ElementNoWire, "Lit", "array element"),
        (Gap::EnumThroughFn, "Rec", "arm payload"),
    ];
    let listed = NOT_REACHED.iter().filter(|(gap, ..)| open(*gap));
    listed.map(|(_, kind, at)| (*kind, *at)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The README's entries: each title with the issues it links.
    fn readme() -> Vec<(String, Vec<u32>)> {
        let readme = include_str!("../README.md");
        let gaps = readme.split("\n## Gaps\n").nth(1).unwrap();
        let mut lines = gaps.lines();
        let mut out = Vec::new();
        while let Some(line) = lines.next() {
            let Some(title) = line.strip_prefix("* **") else {
                continue;
            };
            let title = title.strip_suffix("**").expect(line);
            let links = lines.next().unwrap_or_default();
            // One with no issue yet says so, and how it's closed.
            if links.starts_with("  (no issue yet; `--close ") {
                out.push((title.to_string(), Vec::new()));
                continue;
            }
            assert!(links.starts_with("  ([#"), "{title}: {links}");
            let (links, _) = links.split_once("):").unwrap_or((links, ""));
            let issue = |link: &str| {
                let (n, url) = link.split_once("](")?;
                let url = url.strip_prefix("https://github.com/wasm-bindgen/ts-gen/issues/")?;
                (url.trim_end_matches([')', ',', '.', ' ']) == n).then(|| n.parse::<u32>().ok())?
            };
            let issues: Option<Vec<u32>> = links.split("[#").skip(1).map(issue).collect();
            out.push((title.to_string(), issues.expect(links)));
        }
        out
    }

    /// Every gap is an entry of the README, by its title and with its
    /// issues linked, and every entry is a gap, in the same order.
    #[test]
    fn gaps_are_the_readme() {
        let listed: Vec<(String, Vec<u32>)> = ABOUT
            .iter()
            .map(|gap| (gap.title.to_string(), gap.issues.to_vec()))
            .collect();
        assert_eq!(listed, readme());
        // One with no issue is closed by its name, which its entry gives.
        for gap in ABOUT.iter().filter(|gap| gap.issues.is_empty()) {
            let close = format!("\n  (no issue yet; `--close {}`).", gap.name);
            assert!(include_str!("../README.md").contains(&close), "{close}");
        }
    }

    /// `stale` finds each gap's oracles, and `open` has a bit for each.
    #[test]
    fn gaps_name_oracles() {
        assert!(ABOUT.len() <= 64);
        for gap in ABOUT {
            for name in gap.oracles {
                assert!(crate::oracle(name).is_some(), "{}: {name}", gap.name);
            }
        }
    }

    #[test]
    fn shapes_match() {
        let two = |(gap, _): &&(Gap, &str)| *gap == Gap::TwoConstructors;
        let (_, constructors) = REFUSALS.iter().find(two).unwrap();
        let told = "`C.new()` and `C.new:m()` can't be told apart by their arguments";
        assert!(shaped(constructors, told));
        assert!(!shaped(
            constructors,
            "`f(str)` and `f(Str)` can't be told apart by their arguments"
        ));
        assert!(shaped("an arm test for `#`", "an arm test for `-128`"));
        assert!(!shaped("an arm test for `#`", "an arm test for `Any`"));
        assert!(!shaped("an arm test for `fn(…`", "an arm test for `Any`"));
    }
}
