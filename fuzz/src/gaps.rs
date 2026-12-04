//! The gaps: every step the fuzzer takes around a defect that isn't fixed
//! yet, and nothing else of the fuzzer knows of one.
//!
//! A [`Gap`] is one entry of the README's "Gaps", with its issues. A step
//! is a function here that a generator or an oracle calls where it would
//! write, or take, the shape the defect is about: it asks [`open`] first,
//! and does nothing for a gap that is closed, so the shape is written.
//! `--close <issue>` closes a gap for a run, which shows whether its defect
//! still reproduces, and `--stale` does so for each in turn.
//!
//! Fixing a defect is deleting its `Gap`: the compiler then names each of
//! its steps, and a `Gap` no step asks for is dead code.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ts_gen_abi::ir::{Literal, Path, Type};
use ts_gen_abi::json::Json;
use ts_gen_abi::key::Keys;
use ts_gen_abi::profile::{Profile, Results};
use ts_gen_abi::protocol;
use ts_gen_abi::resolve::{Context, Target};

use crate::gen::dts::{Arms, Dts, For, Leaf, Param, Ty, NULL};
use crate::gen::valid::Within;
use crate::oracle::names::{field, holds, import_name, string};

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
    ($($name:ident: [$($issue:literal),+], $title:literal, [$($oracle:literal),+];)+) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub(crate) enum Gap {
            $($name,)+
        }

        /// In the order of `Gap`, which is the README's.
        const ABOUT: &[About] = &[
            $(About {
                name: stringify!($name),
                issues: &[$($issue),+],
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
    LiteralBehindAlias: [270], "A literal type behind an alias",
        ["alias-transparent", "layout-total"];
    UnitBoxBoth: [271], "`Unit?!`",
        ["layout-total", "validate-accepts"];
    SingleTable: [272], "A table under `results = single`",
        ["bridge-total", "names-link"];
    ProvidedFunction: [275, 276], "A function the language gives a box, a future or an enum",
        ["names-link"];
    ErasedOperation: [274], "An operation named with a type parameter",
        ["names-link"];
    FutureFnParam: [277], "A future of a function over a type parameter",
        ["names-link"];
    ThrowsAfterAlias: [278], "`throws` after an alias of a function type",
        ["names-link", "spelling-reads-back", "bridge-total"];
    I64ArmNumber: [280], "An `i64` arm takes a number",
        ["runtime-echo"];
    HostArrayDepth: [279], "A host array is converted one level deep",
        ["runtime-echo"];
    JsonRenames: [322], "The lowered JSON under `rename.*`",
        ["names-link"];
    FutureGetQuoted: [284], "A future's `get` over a quoted name",
        ["names-link"];
    MonoKeyQuoted: [284], "A mono key over a quoted name",
        ["bridge-total"];
    CarrierTest: [286], "A carrier enum's test",
        ["runtime-echo"];
    LiteralTest: [287], "A literal type tested from JS",
        ["bridge-total", "names-link"];
    RecursiveAliasBridge: [288, 307], "A recursive alias where the bridge tests or translates",
        ["bridge-total", "names-link"];
    TwoConstructors: [308], "Two constructors of an exported class",
        ["bridge-total", "names-link"];
    GcInLinearPayload: [309], "A GC value in a linear array's payload",
        ["bridge-total", "names-link"];
    RootedDefault: [304], "A default from the root, under a type parameter of its name",
        ["validate-accepts"];
    MemberParamLikeClass: [305], "A member's type parameter named like its class",
        ["layout-total"];
    EnumThroughFn: [306], "An enum that reaches itself through a function type",
        ["layout-total", "alias-transparent"];
    RecursiveName: [282], "A recursive alias's name, read back",
        ["names-link", "spelling-reads-back"];
    FnOverShadow: [281], "A function type over a type parameter named like a declaration",
        ["spelling-reads-back", "names-link", "bridge-total"];
    SynthesizedName: [311], "A synthesized name that isn't an identifier",
        ["lower-total", "rust-total"];
    GenericArgNoValue: [312], "A generic alias's argument that isn't a value",
        ["lower-total", "lower-siblings"];
    OverloadName: [313, 314], "An overload's name, taken already",
        ["lower-total"];
    AliasUnderUtility: [291], "An alias under `NonNullable` and `Exclude`",
        ["lower-siblings", "lower-total"];
    PromotedAlias: [316, 317], "An alias promoted to an interface",
        ["lower-siblings", "lower-total"];
    NoValueOrLiteral: [291, 292], "A type with no value, and one literal",
        ["lower-siblings"];
    SetterBothEmpties: [323], "A setter of both empties",
        ["lower-siblings"];
    NullishReach: [293, 315], "`@tw-nullish` out of reach",
        ["lower-siblings"];
    RustSkips: [295, 296, 297, 298, 299, 300, 320], "A binding the Rust generator skips",
        ["rust-total"];
    LiteralIdent: [302], "A string literal that isn't an identifier, in an overload",
        ["rust-total"];
    RustAliasFromParse: [301], "An alias the Rust generator declares from the parse",
        ["rust-siblings", "rust-total"];
    RustLiteralAlias: [321], "Literals an alias has too, written out",
        ["rust-siblings"];
    RustUnchecked: [318], "What `rust-total` doesn't look for",
        ["rust-total", "rust-siblings"];
}

/// The gaps closed for this run, a bit for each by its place in `Gap`.
static CLOSED: AtomicU64 = AtomicU64::new(0);

/// Whether `gap`'s defect is stepped around. Every step asks.
pub(crate) fn open(gap: Gap) -> bool {
    CLOSED.load(Ordering::Relaxed) & (1 << gap as u32) == 0
}

/// Closes the gaps of each issue of `issues` (`304,#305`), or `all`, for
/// the rest of the run: their steps aren't taken. Gives their titles.
pub fn close(issues: &str) -> Result<Vec<&'static str>, String> {
    let mut closed = 0;
    for issue in issues.split(',') {
        let number = issue.trim_start_matches('#').parse::<u32>().ok();
        let named = |gap: &About| issue == "all" || number.is_some_and(|n| gap.issues.contains(&n));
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
        let found = found.unwrap_or("no failure".into());
        line(format!("{:21} {:9} {found}", gap.name, issues.join(",")));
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

/// Whether no literal type is written at `at`.
///
/// #269: inside an array's element, as for `unit`. #270: in an alias's
/// body and its arguments, where it isn't read as its base type. A bound
/// is held to both.
pub(crate) fn no_literal(at: Within) -> bool {
    let (element, alias) = (open(Gap::ElementNoWire), open(Gap::LiteralBehindAlias));
    at.element && element
        || (at.alias_args || at.alias_body) && alias
        || at.bound && (element || alias)
}

/// #271: no `Unit?!`, whose unboxed `unit?` is invalid.
pub(crate) fn no_both_empties(inner: &Type) -> bool {
    *inner == Type::UnitBox && open(Gap::UnitBoxBoth)
}

/// #272: a conversion that keeps references in the table asks the language
/// to export it, which the oracles take as the limit of `results = single`.
pub(crate) fn table_is_the_limit(profile: &Profile, message: &str) -> bool {
    let table = format!("it must export `{}` (Table)", profile.name(protocol::TABLE));
    profile.results == Results::Single && message.contains(&table) && open(Gap::SingleTable)
}

/// The imports the layout `j` of the lowered JSON gives that `names-link`
/// leaves out, each by its path from `j`: the bridge doesn't take them.
pub(crate) fn unlinked(j: &Json) -> Vec<&'static str> {
    fn function(j: &Json) -> bool {
        string(j, "kind") == Some("fn")
    }
    fn received(j: &Json) -> bool {
        function(j) && field(j, "provided") == Some(&Json::Null)
    }
    fn erased(j: &Json) -> bool {
        string(j, "kind") == Some("erased")
    }
    fn param(j: &Json) -> bool {
        erased(j) || string(j, "of") == Some("param")
    }
    fn recursive(j: &Json) -> bool {
        string(j, "kind") == Some("rec")
    }
    /// A module's specifier with what `get`'s name is split at.
    fn split(name: &str) -> bool {
        let mut quoted = name.split('"').skip(1).step_by(2);
        quoted.any(|spec| spec.contains([',', '<', '>', '(', ')']))
    }
    let inner = |key, test| field(j, key).is_some_and(|v| holds(v, test));
    let (named, read_back) = (open(Gap::ErasedOperation), open(Gap::RecursiveName));
    let provided = open(Gap::ProvidedFunction);
    let mut out: Vec<&'static str> = Vec::new();
    match (string(j, "kind"), string(j, "of")) {
        // #274: named with a type parameter, which the bridge can't resolve.
        (Some("fn"), _) if named && holds(j, erased) => {
            out.extend(["call", "box.import", "unbox.import"])
        }
        (Some("host"), Some("box")) if named && inner("inner", erased) => {
            out.extend(["box", "unbox"])
        }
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
        // #275, #276: the language provides a function it boxes or resolves
        // a future with, where the JSON has the one JS provides, and so no
        // trampoline.
        (Some("host"), Some("box")) if provided && inner("inner", received) => out.push("box"),
        (Some("host"), Some("future")) if provided && inner("value", received) => {
            out.push("resolve")
        }
        (Some("enum"), _) if provided && inner("layout", function) => out.push("box.import"),
        // #277: `resolve` is named on the erasure, and so is the trampoline
        // it asks for, where the JSON's keeps the type parameter.
        (Some("host"), Some("future"))
            if open(Gap::FutureFnParam) && inner("value", function) && inner("value", param) =>
        {
            out.push("resolve")
        }
        _ => {}
    }
    // #284: `get<T,E>` is split at a comma or a bracket inside a quoted
    // module specifier.
    let get = field(j, "get").and_then(import_name);
    if open(Gap::FutureGetQuoted) && get.is_some_and(|(_, name)| split(name)) {
        out.push("get");
    }
    out
}

/// #278: no `throws` after a result that is an alias of a function type,
/// which is spelled as that function's own.
pub(crate) fn throws_after(throws: Option<Path>, result_is_fn_alias: bool) -> Option<Path> {
    throws.filter(|_| !(result_is_fn_alias && open(Gap::ThrowsAfterAlias)))
}

/// #280: the bridge's test of an `i64` or `u64` arm passes a number too,
/// so no number arm is written beside one.
pub(crate) fn i64_arm_takes_number() -> bool {
    open(Gap::I64ArmNumber)
}

/// The steps of `js/runner.mjs`, as the JSON it reads them from.
///
/// #280: an enum's `@fallback` is sent no number an `i64` arm takes.
/// #279: the wrong value is no deeper than a host array's own element,
/// which is as far as one is validated.
pub(crate) fn runner() -> String {
    format!(
        "{{\"i64ArmTakesNumber\":{},\"hostArrayOneDeep\":{}}}",
        open(Gap::I64ArmNumber),
        open(Gap::HostArrayDepth)
    )
}

/// #322: `name` of the lowered JSON as the profile renames it. The JSON
/// gives each protocol name as its default, and the bridge takes the
/// profile's.
pub(crate) fn renamed(profile: &Profile, name: &str) -> String {
    match open(Gap::JsonRenames) {
        true => profile.name(name).to_string(),
        false => name.to_string(),
    }
}

/// #284: whether the bridge splits a mono key inside its type arguments
/// `targs`: at a bracket of a key's quoted name that doesn't pair, which
/// it counts too. `lang` takes no mono variant at such a key.
pub(crate) fn mono_key_splits(targs: &[Type]) -> bool {
    let unpaired = |t: &Type| {
        let Type::Lit(Literal::Str(name)) = t else {
            return false;
        };
        let mut depth = 0i32;
        for c in name.chars() {
            match c {
                '<' | '(' => depth += 1,
                '>' | ')' if depth == 0 => return true,
                '>' | ')' => depth -= 1,
                _ => {}
            }
        }
        depth != 0
    };
    open(Gap::MonoKeyQuoted) && targs.iter().any(unpaired)
}

/// #286: no carrier enum where the bridge tests one, `tested`: its test
/// passes no value.
pub(crate) fn no_carrier(tested: bool) -> bool {
    tested && open(Gap::CarrierTest)
}

/// What the bridge refuses of a valid IR, by the shape of its message with
/// `…` for any text and `#` for an integer. A refusal of any other shape,
/// or of a closed gap's, is a failure.
const REFUSALS: &[(Gap, &str)] = &[
    (Gap::LiteralTest, "an arm test for `\"…\"`"),
    (Gap::LiteralTest, "an arm test for `#`"),
    (Gap::LiteralTest, "an arm test for `true`"),
    (Gap::LiteralTest, "an arm test for `false`"),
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

/// #304: no default that names, from the root, a declaration a type
/// parameter of the list `named` is named like. The validator reads it as
/// the parameter.
pub(crate) fn default_past(default: Option<Type>, named: &[String]) -> Option<Type> {
    let shadowed = |t: &Type| {
        let mut found = false;
        t.walk(&mut |t| {
            let name = match t {
                Type::Named(r) => r.path.segments.last(),
                _ => None,
            };
            found |= name.is_some_and(|n| named.contains(n));
        });
        found
    };
    default.filter(|d| !(open(Gap::RootedDefault) && shadowed(d)))
}

/// #305: a member's type parameter doesn't take the name of the member's
/// class, `owner`. The layout looks the owner up by that name.
pub(crate) fn not_the_owner(taken: Option<String>, owner: Option<&String>) -> Option<String> {
    taken.filter(|n| !(owner == Some(n) && open(Gap::MemberParamLikeClass)))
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
/// its unrolling. #281: one that names a type parameter a declaration is
/// named like, whose spelling is the declaration's.
pub(crate) fn respelled(keys: &Keys<'_>, cx: &Context<'_>, t: &Type) -> bool {
    let mut found = false;
    t.walk(&mut |t| {
        let Type::Named(r) = t else { return };
        let symbols = &keys.symbols;
        let declared = symbols.resolve(&r.path, &Context::default()).is_some();
        found |= match symbols.resolve(&r.path, cx) {
            Some(Target::TypeParam) => declared && open(Gap::FnOverShadow),
            Some(Target::Decl(loc, _)) => symbols.recursive(loc) && open(Gap::RecursiveName),
            _ => false,
        };
    });
    found
}

/// #281: `scope` without the type parameters named like one of `declared`,
/// for a function type and an alias's arguments. A function type over one
/// is spelled as the one over the declaration, and both name one
/// trampoline.
pub(crate) fn unshadowed(scope: &[String], declared: &[&String]) -> Vec<String> {
    let shadows = |n: &&String| declared.contains(n) && open(Gap::FnOverShadow);
    scope.iter().filter(|n| !shadows(n)).cloned().collect()
}

fn rust(g: &Dts) -> bool {
    g.target == For::Rust
}

/// Whether `t` has a `null` and an `undefined`.
fn has_both(g: &Dts, t: &Ty) -> bool {
    let arms = g.arms(t);
    arms.null && arms.undefined
}

/// #311: no utility type in a text with a namespace, where the name
/// synthesized for an evaluated type is read as a path. #295 to #300,
/// #320: nor, for Rust, inside a function type that is inside another
/// type, which skips its member.
pub(crate) fn no_utility(g: &Dts) -> bool {
    g.namespaced && open(Gap::SynthesizedName) || rust(g) && g.nested && open(Gap::RustSkips)
}

/// #311: and no namespace in a text with a utility type.
pub(crate) fn no_namespace(g: &Dts) -> bool {
    g.evaluated && open(Gap::SynthesizedName)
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

/// #313, #314: whether an alias keeps its parameter: not one its `body`
/// leaves out, where two overloads lower to one key.
pub(crate) fn keeps_param(generic: bool, body: &Ty) -> bool {
    generic && (body.any(|t| *t == Ty::Word("X")) || !open(Gap::OverloadName))
}

/// Whether alias `i` isn't named where the type being written stands.
///
/// #291: under `NonNullable` or `Exclude`, which keeps the alias's empty.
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
    g.excluding && open(Gap::AliasUnderUtility)
        || g.overloaded && function() && open(Gap::OverloadName)
        || rust(g) && g.tuple && open(Gap::RustSkips)
}

/// #316, #317: whether an alias of `t` is promoted to an interface of its
/// own, with no members or with no name: a utility type that leaves a
/// class, or a class with an argument that is evaluated.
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
        // Over a `Partial` the alias's interface has the empty name.
        "NonNullable" | "Exclude" => {
            let class = |t: &Ty| matches!(t, Ty::Ref(..) | Ty::Word("object"));
            let partial = |t: &Ty| matches!(t, Ty::Ref(name, _) if name == "Partial");
            g.arms(t).values.iter().any(class) || g.any(t, &partial)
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
/// #316, #317: a type an alias is promoted for. #295 to #300, #320: for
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

/// The members of `gen::dts::siblings` that are written of a type, and
/// the properties that have a setter: a member a gap is about isn't, so
/// what the spec says of it goes unchecked.
pub(crate) struct Siblings {
    /// The setters of `prop`, `prop_b`, `maybe` and `maybe_n`.
    pub(crate) set_prop: bool,
    pub(crate) set_prop_b: bool,
    pub(crate) set_maybe: bool,
    pub(crate) set_maybe_n: bool,
    /// The `_s` members, through `type S`.
    pub(crate) aliased: bool,
    /// `lead_g` and `res_g`, through `type G<X> = X`.
    pub(crate) generic: bool,
    /// `last_g` and `prop_g`.
    pub(crate) generic_last: bool,
    /// The members that nest the type.
    pub(crate) nested: bool,
    pub(crate) later: bool,
    pub(crate) nn: bool,
    pub(crate) nul: bool,
    pub(crate) nul_s: bool,
}

impl Siblings {
    pub(crate) fn of(g: &Dts, t: &Ty) -> Siblings {
        let arms = g.arms(t);
        let strict = g.target == For::Ir { strict: true };
        let (empty, both) = (arms.values.is_empty(), arms.null && arms.undefined);

        // #291, #292: no `_s`, `_g` or nested member for a type with no
        // value, which reads as `Any!` in one place and `Any?` in another
        // and, where it's `never`, as `unit` through an alias; nor for
        // one string literal, a constant argument written out, an enum
        // through an alias, and `str` nested.
        let valued = open(Gap::NoValueOrLiteral);
        let literal = arms.literal() && valued;
        let never = empty && !arms.null && !arms.undefined && valued;
        let empty = empty && valued;

        // #316, #317: no `_s` member for a type an alias is promoted for.
        let promoted = promoted(g, t) && open(Gap::PromotedAlias);

        // #312: no `_g` member for `any` or `unknown`, which an empty
        // beside a generic alias marks, and none for an `undefined` where
        // the type written out leaves a parameter or a setter out.
        let argument = open(Gap::GenericArgNoValue);
        let (top, undefined) = (arms.top() && argument, arms.undefined && argument);

        // For Rust, no `_s` member and no `later`. #301: for a type with
        // both empties, whose alias is declared with one. #321: for a
        // union of literals, which is a constant per literal written out.
        // #318: for a type that holds a `Partial`, a type of its own
        // wherever it's written. #316, #317: for a promoted alias, which
        // is declared unknown.
        let literals = matches!(t, Ty::Union(ts) if ts.iter().any(|t| matches!(t, Ty::Lit(_))));
        let partial = |t: &Ty| matches!(t, Ty::Ref(name, _) if name == "Partial");
        let unread = g.any(t, &|t| has_both(g, t)) && open(Gap::RustAliasFromParse)
            || literals && open(Gap::RustLiteralAlias)
            || g.any(t, &partial) && open(Gap::RustUnchecked)
            || promoted;
        let unread = rust(g) && unread;

        // #323: a property is `readonly` where its type has `null` and
        // `undefined`, which a setter takes as `T?`, and by default where
        // it's optional with `null`.
        let set = |unset: bool| !(unset && open(Gap::SetterBothEmpties));

        // #291: no `nn` over an alias with an empty, which `NonNullable`
        // keeps.
        let alias_with_empty = alias_with_empty(g, t) && open(Gap::AliasUnderUtility);

        // #293, #315: no `nul` for a type with a `null` where
        // `@tw-nullish` leaves it, and no `nul_s` for one with a `null`
        // at all, which it leaves through an alias.
        let nullish = open(Gap::NullishReach);
        let null_inside = g.any(t, &|t| *t == NULL) && nullish;
        let null_out_of_reach = !nullish_reaches(g, t) && nullish;

        let aliases = !literal && !promoted && !never;
        let generic = !literal && !empty && !top;
        let nested = !literal && !empty;
        Siblings {
            set_prop: set(both),
            set_prop_b: set(true),
            set_maybe: set(both || arms.null && !strict),
            set_maybe_n: set(!strict || arms.undefined),
            aliased: aliases && !unread,
            generic,
            generic_last: generic && !undefined,
            nested,
            later: nested && !unread,
            nn: !empty && !alias_with_empty,
            nul: !null_out_of_reach,
            nul_s: aliases && !null_inside,
        }
    }
}

/// Whether an arm of `t`'s union is an alias with an empty.
fn alias_with_empty(g: &Dts, t: &Ty) -> bool {
    match t {
        Ty::Union(ts) => ts.iter().any(|t| alias_with_empty(g, t)),
        Ty::Ref(name, _) if g.aliases.iter().any(|a| a.name == *name) => {
            let arms = g.arms(t);
            arms.null || arms.undefined
        }
        _ => false,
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
/// of these issues is around a shape that skips the member it's in: "the
/// IR doesn't state the parse's reading".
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

/// #295 to #300, #320: for Rust, whether `leaf` isn't written: an empty
/// or a literal alone, `any` or `unknown` in a tuple, and `object` in an
/// overload.
pub(crate) fn leaf_unread(g: &Dts, leaf: Leaf) -> bool {
    let unread = matches!(leaf, Leaf::Null | Leaf::Undefined | Leaf::Literal)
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
/// overload's, and a function type's or an optional method's. #301: a
/// function type's too, whose alias isn't the type its members have.
pub(crate) fn required(g: &Dts) -> bool {
    let function = g.function && (open(Gap::RustSkips) || open(Gap::RustAliasFromParse));
    rust(g) && (function || g.overloaded && open(Gap::RustSkips))
}

/// #295 to #300, #320: for Rust, an overload's parameter of type `ty` has
/// no empty.
pub(crate) fn param_unread(g: &Dts, ty: &Ty) -> bool {
    rust(g) && g.overloaded && g.any(ty, &|t| t.is_empty()) && open(Gap::RustSkips)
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

/// The shapes of `tests/smoke.rs` that no text for Rust has. #295 to
/// #300, #320: an empty alone.
pub fn not_for_rust() -> Vec<&'static str> {
    const NOT_FOR_RUST: &[(Gap, &str)] = &[
        (Gap::RustSkips, ": null;"),
        (Gap::RustSkips, ": undefined;"),
    ];
    let listed = NOT_FOR_RUST.iter().filter(|(gap, _)| open(*gap));
    listed.map(|(_, shape)| *shape).collect()
}

/// #302: for Rust, the `literals` that case to an identifier, which the
/// last two don't. The generator names an overload for its literal.
pub(crate) fn cased<'a>(g: &Dts, literals: &'a [&'static str]) -> &'a [&'static str] {
    match rust(g) && open(Gap::LiteralIdent) {
        true => &literals[..literals.len() - 2],
        false => literals,
    }
}

/// #318: `rust-total` looks for no import of a member whose owner the
/// text doesn't declare: a type the producer names for where it's
/// written, which the generator names itself.
pub(crate) fn owner_unlooked(declared: bool) -> bool {
    !declared && open(Gap::RustUnchecked)
}

/// #318: nor for a variable's setter. A variable is a `static`, which
/// nothing sets.
pub(crate) fn setter_unlooked(variable: bool) -> bool {
    variable && open(Gap::RustUnchecked)
}

/// The layouts `gen::valid` doesn't reach, of `tests/smoke.rs`, each a
/// kind in a position. #269: a literal type in an array's element. #306:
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
