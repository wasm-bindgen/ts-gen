//! The arrows before the IR and beside it: TypeScript to the IR (the
//! producer), and TypeScript to Rust (the Rust generator, which reads the
//! parse and the IR together).
//!
//! The metamorphic oracles state what IR.md §9, §16 and LOWERING.md
//! say of one TypeScript type in two positions, or under two doc
//! comments, and compare what the producer made of each.

use std::collections::{BTreeSet, HashMap};

use ts_gen::lower::{lower_with, Options};
use ts_gen_abi::ir::*;
use ts_gen_abi::key::{Declared, Keyed, Keys, Role};
use ts_gen_abi::resolve::{Context, Target, TypeDecl};
use ts_gen_abi::validate::validate;
use ts_gen_abi::{text, union};

use crate::gen::dts::{self, For};
use crate::{gaps, stage, Failure, Oracle, Source};

pub const LOWER: Oracle = Oracle {
    name: "lower-total",
    about: "a `.d.ts` lowers, strict or not, to an IR that validates and reads back, with each constant it declares and each map it names where the IR states less an `interface`, and under `--no-type-interfaces` to one that states no `type interface`",
    check: lower_total,
    cost: 8,
};

pub const SIBLINGS: Oracle = Oracle {
    name: "lower-siblings",
    about: "one TypeScript type lowers alike in the positions IR.md §9 reads alike, and fails as its tags say",
    check: lower_siblings,
    cost: 8,
};

/// `FUZZ_DUMP=<dir>` keeps each text a case lowers, to read or to check
/// with `tsc`.
pub(crate) fn dump(text: &str) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    if let Some(dir) = std::env::var_os("FUZZ_DUMP") {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(std::path::Path::new(&dir).join(format!("{n}.d.ts")), text);
    }
}

/// The IR of `dts`, as `ts-gen --ir` lowers it.
pub fn lower(dts: &str, strict: bool) -> Result<Ir, Failure> {
    lowered(dts, strict, true).map(|(ir, _)| ir)
}

/// [`lower`], or as `--no-type-interfaces` lowers it, with what the
/// lowering warns of.
fn lowered(dts: &str, strict: bool, type_interfaces: bool) -> Result<(Ir, Vec<String>), Failure> {
    let parsed = ts_gen::parse_source(dts, None);
    let (module, gctx) =
        parsed.map_err(|e| Failure::new(format!("the text doesn't parse\n{e}"), dts))?;
    if gctx.diagnostics.has_errors() {
        let errors = gctx.diagnostics.render(false);
        return Err(Failure::new(format!("the text has errors\n{errors}"), dts));
    }
    let opts = Options {
        strict_nullable: strict,
        type_interfaces,
        ..Default::default()
    };
    let lowered = lower_with(&module, &gctx, &opts);
    Ok((lowered.ir, lowered.diagnostics))
}

fn mode(strict: bool) -> &'static str {
    match strict {
        true => "--strict-nullable",
        false => "by default",
    }
}

/// Whether a declaration of `items` has the empty name, which the
/// validator lets through.
fn nameless(items: &[Decl]) -> bool {
    items.iter().any(|d| match d {
        Decl::Namespace(n) => n.name.is_empty() || nameless(&n.items),
        Decl::Module(m) => nameless(&m.items),
        Decl::Class(c) => c.name.is_empty(),
        Decl::Enum(e) => e.name.is_empty(),
        Decl::Alias(a) => a.name.is_empty(),
        Decl::Struct(s) => s.name.is_empty(),
        Decl::Member(_) => false,
    })
}

/// What a lowered IR is held to: it validates, names every declaration,
/// and prints to text that parses back equal. Gives each way `ir` isn't
/// so, as what is wrong and the error that says it.
fn unsound(ir: &Ir) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Err(es) = validate(ir) {
        let invalid = "a lowered IR doesn't validate";
        out.extend(es.iter().map(|e| (invalid, e.to_string())));
    }
    if nameless(&ir.items) {
        out.push(("a lowered IR declares a type with no name", String::new()));
    }
    let printed = text::print(ir);
    match text::parse(&printed) {
        Err(e) => out.push(("a lowered IR's text doesn't parse", e.to_string())),
        Ok(back) if back != *ir || text::print(&back) != printed => {
            out.push(("a lowered IR reads back different", String::new()))
        }
        Ok(_) => {}
    }
    out
}

/// The constants `dts` declares, as `gen::dts` writes one: its name, its
/// literal as a number and the scalar its `@tw-abi` states. The tag is
/// the static side's, where an instance declares the constant again.
fn constants(dts: &str) -> Vec<(&str, Literal, &str)> {
    let mut out: Vec<(&str, Literal, &str)> = Vec::new();
    for line in dts.lines().map(str::trim) {
        let (tag, line) = match line.strip_prefix("/** @tw-abi ") {
            Some(tagged) => tagged.split_once(" */ ").unwrap_or(("", line)),
            None => ("", line),
        };
        let kinds = ["static readonly ", "declare const ", "const ", "readonly "];
        let declared = kinds.iter().find_map(|k| line.strip_prefix(k));
        let named = declared.and_then(|d| d.strip_suffix(';')?.split_once(": "));
        let Some((name, literal)) = named.filter(|(name, _)| name.starts_with('k')) else {
            continue;
        };
        let number = match literal.strip_prefix("0x") {
            Some(hex) => i64::from_str_radix(hex, 16).ok().map(|n| n as f64),
            None => literal.parse().ok(),
        };
        let Some(number) = number else {
            continue;
        };
        let value = match Float::new(number) {
            Some(f) => Literal::Float(f),
            None => Literal::Int(number as i64),
        };
        // A JS number holds a 64-bit integer to 53 bits (LOWERING.md).
        let scalar = match tag {
            "" => "f64",
            "i64" => "i53",
            "u64" => "u53",
            tag => tag,
        };
        match out.iter_mut().find(|(n, ..)| *n == name) {
            Some(again) if tag.is_empty() => assert_eq!(again.1, value),
            Some(again) => again.2 = scalar,
            None => out.push((name, value, scalar)),
        }
    }
    out
}

/// The constants of `dts` that `ir` doesn't have as one (LOWERING.md,
/// "Constants"): a member of the name, the one there is, with the
/// literal's value and the tag's scalar, a static where a class has it.
fn unread(dts: &str, ir: &Ir) -> Vec<(&'static str, String)> {
    fn members<'a>(items: &'a [Decl], out: &mut Vec<(&'a Member, bool)>) {
        for d in items {
            match d {
                Decl::Namespace(n) => members(&n.items, out),
                Decl::Module(m) => members(&m.items, out),
                Decl::Class(c) => out.extend(c.members.iter().map(|m| (m, true))),
                Decl::Enum(e) => out.extend(e.members.iter().map(|m| (m, true))),
                Decl::Member(m) => out.push((m, false)),
                Decl::Alias(_) | Decl::Struct(_) => {}
            }
        }
    }
    let mut all = Vec::new();
    members(&ir.items, &mut all);
    let mut out = Vec::new();
    for (name, value, scalar) in constants(dts) {
        let named: Vec<&(&Member, bool)> = all.iter().filter(|(m, _)| js_name(m) == name).collect();
        let read = match named[..] {
            [(m, owned)] => {
                let ty = matches!(&m.result, Type::Scalar(s) if s.name() == scalar);
                m.kind == MemberKind::Const(name.to_string(), value.clone())
                    && ty
                    && m.is_static == *owned
            }
            _ => false,
        };
        if !read {
            let members: Vec<String> = named.iter().map(|(m, _)| member_text(m)).collect();
            let wanted = text::print_literal(&value);
            out.push((
                "a constant isn't lowered as one",
                format!("`const {name}: {scalar} = {wanted};` is {:?}", members),
            ));
        }
    }
    out
}

/// The declarations `dts` tags `@tw-struct`, as `gen::dts` writes one:
/// its name from the top, and the lines of every block that declares it.
pub fn tagged(dts: &str) -> Vec<(String, Vec<&str>)> {
    let mut out: Vec<(String, Vec<&str>)> = Vec::new();
    let (mut namespace, mut tag, mut open) = (None, false, None);
    for line in dts.lines() {
        let nested = line.starts_with("  ");
        let text = line.trim_start();
        if !nested {
            namespace = text.split_once("declare namespace ").map(|(_, n)| n);
            namespace = namespace.and_then(|n| n.split(' ').next());
        }
        // A declaration starts a line, or follows its one-line comment.
        let decl = text.rsplit_once("*/ ").map_or(text, |(_, decl)| decl);
        let named = ["interface ", "type "].iter().find_map(|k| {
            let name = decl.strip_prefix(k)?.split([' ', '<']).next()?;
            Some(match namespace.filter(|_| nested) {
                Some(ns) => format!("{ns}.{name}"),
                None => name.to_string(),
            })
        });
        let closes = text.starts_with('}') && nested == namespace.is_some();
        match named {
            Some(name) => {
                let known = out.iter().position(|(n, _)| *n == name);
                let block = tag || text.contains("@tw-struct");
                open = known.or_else(|| {
                    block.then(|| {
                        out.push((name, Vec::new()));
                        out.len() - 1
                    })
                });
                tag = false;
            }
            None if open.is_some() && !closes => {
                let (_, lines) = &mut out[open.unwrap()];
                lines.push(text);
            }
            None => {
                tag |= text.contains("@tw-struct");
                open = None;
            }
        }
    }
    out
}

/// LOWERING.md, "Structs": "a declaration is a struct by its tag", "in
/// the interface's place", and one that can't be "lowers as it does
/// untagged, and is warned of, by its name", for a reason that is "its
/// own declaration"'s or names what extends it. A use the IR has no form
/// for leaves it a struct, and its warning names one. Gives the ways
/// `ir` and the `warnings` of its lowering aren't so of `dts`.
fn untagged(dts: &str, ir: &Ir, warnings: &[String]) -> Vec<(&'static str, String)> {
    fn declared<'a>(items: &'a [Decl], prefix: &str, out: &mut Vec<(String, &'a Decl)>) {
        for d in items {
            match d {
                Decl::Namespace(n) => declared(&n.items, &format!("{prefix}{}.", n.name), out),
                Decl::Module(m) => declared(&m.items, prefix, out),
                Decl::Class(c) => out.push((format!("{prefix}{}", source(&c.name)), d)),
                Decl::Struct(s) => out.push((format!("{prefix}{}", source(&s.name)), d)),
                Decl::Alias(a) => out.push((format!("{prefix}{}", source(&a.name)), d)),
                Decl::Enum(_) | Decl::Member(_) => {}
            }
        }
    }
    // The name the source declares: an `I8` is `I8_` in the IR (§2).
    fn source(name: &str) -> &str {
        let escaped = name.strip_suffix('_').filter(|n| is_builtin_name(n));
        escaped.unwrap_or(name)
    }
    let mut all = Vec::new();
    declared(&ir.items, "", &mut all);
    let tagged = tagged(dts);
    let mut out = Vec::new();
    for (name, decl) in &all {
        let source = tagged.iter().find(|(n, _)| n == name);
        let left = format!("`{name}`: `@tw-struct` leaves it ");
        let warned: Vec<&String> = warnings.iter().filter(|w| w.starts_with(&left)).collect();
        match (decl, source) {
            (Decl::Struct(_), None) => {
                out.push(("a struct is declared that no tag states", name.clone()))
            }
            (Decl::Struct(s), Some((_, lines))) => {
                if let Some(w) = warned.first() {
                    out.push(("a struct is warned of as left what it is", w.to_string()));
                }
                // A field is a property the source writes, by its name.
                let written = |f: &&Field| {
                    let starts = [format!("{}: ", f.name), format!("{}?: ", f.name)];
                    lines.iter().any(|l| {
                        let l = l.rsplit_once("*/ ").map_or(*l, |(_, l)| l);
                        let l = l.strip_prefix("readonly ").unwrap_or(l);
                        starts.iter().any(|s| l.starts_with(s))
                    })
                };
                // A parent's are its own too, which the text of one block
                // doesn't have.
                let own = name.rsplit('.').next().unwrap_or(name);
                let alone = !dts.contains(&format!("{own} extends "));
                if let Some(f) = s.fields.iter().find(|f| alone && !written(f)) {
                    let detail = format!("`{name}` has `{}`", f.name);
                    out.push(("a struct has a field its source has no property of", detail));
                }
            }
            (_, Some(_)) if warned.len() != 1 => {
                let detail = format!("`{name}`, with {} warnings that say why", warned.len());
                out.push(("a tagged declaration is no struct, unwarned", detail));
            }
            (_, Some(_)) => {
                // What names it is no reason, but for what extends it.
                let why = warned[0].split_once(", as ").map_or("", |(_, why)| why);
                let named = [
                    "a `keyof` or an index names it",
                    "it is an argument of",
                    "a `@throws` names it",
                ];
                if named.iter().any(|n| why.starts_with(n)) {
                    let what = "a tagged declaration is no struct by what names it";
                    out.push((what, warned[0].to_string()));
                }
            }
            _ => {}
        }
    }
    let mut made = BTreeSet::new();
    structs(&ir.items, "", &mut made);
    for (how, name) in warnings.iter().filter_map(|w| struct_use(w)) {
        if how != USES[0] || made.contains(name) {
            continue;
        }
        let detail = format!("`{name}`, which is no struct of the IR");
        out.push(("a `@throws` is warned of as naming a struct", detail));
    }
    for (name, _) in &tagged {
        if !all.iter().any(|(n, _)| n == name) {
            let detail = format!("`{name}`");
            out.push(("a tagged declaration is left out of the IR", detail));
        }
    }
    out
}

/// How many declarations `dts` tags a struct, and how many of them its
/// IR declares as one. The smoke test holds that both happen.
pub fn structs_of(dts: &str) -> (usize, usize) {
    let Ok(ir) = lower(dts, false) else {
        return (0, 0);
    };
    fn made(items: &[Decl]) -> usize {
        let made = |d: &Decl| match d {
            Decl::Namespace(n) => made(&n.items),
            Decl::Module(m) => made(&m.items),
            Decl::Struct(_) => 1,
            _ => 0,
        };
        items.iter().map(made).sum()
    }
    (tagged(dts).len(), made(&ir.items))
}

/// Why the lowering leaves each tagged declaration of `dts` that is no
/// struct what it is, as its warning says. The smoke test holds that the
/// one reason the rest of a text gives, a declaration that extends it,
/// is among them.
pub fn left_as(dts: &str) -> Vec<String> {
    let warnings = lowered(dts, false, true).map_or(Vec::new(), |(_, warnings)| warnings);
    let why = |w: &String| {
        let (_, left) = w.split_once("`@tw-struct` leaves it ")?;
        Some(left.split_once(", as ")?.1.to_string())
    };
    warnings.iter().filter_map(why).collect()
}

/// The uses of a struct the IR has no form for, or reads as a map's
/// (LOWERING.md, "A use the IR has no form for"): each leaves the struct
/// one.
pub const USES: [&str; 3] = [
    "a `@throws`",
    "a `keyof` or index",
    "an argument of a keying generic",
];

/// The use of a struct a warning of the lowering is of, and the struct
/// as the source names it.
fn struct_use(warning: &str) -> Option<(&'static str, &str)> {
    let thrown = "}`: it is a struct, which has no `instance` test, so it is left out";
    if let Some(name) = warning.strip_prefix("`@throws {") {
        return Some((USES[0], name.strip_suffix(thrown)?));
    }
    let keyed = [" keys the struct `", " indexes the struct `"];
    let (_, rest) = keyed.iter().find_map(|k| warning.split_once(k))?;
    Some((USES[1], rest.split_once("`, which is no map")?.0))
}

/// The generics of `dts` whose first type parameter a member keys, as
/// `gen::dts` writes one: `declare class Kt1<M> { q1<K extends keyof M>(…`.
fn keying(dts: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut open: Option<(&str, String)> = None;
    for line in dts.lines() {
        let text = line.trim_start();
        let decl = text.rsplit_once("*/ ").map_or(text, |(_, decl)| decl);
        let head = ["declare class ", "interface "]
            .iter()
            .find_map(|k| decl.strip_prefix(k)?.split_once('<'));
        if let Some((name, rest)) = head {
            let param = rest.split([' ', '>', ',']).next().unwrap_or_default();
            open = Some((name, format!("keyof {param}>")));
        }
        if let Some((name, keys)) = &open {
            if text.contains(keys.as_str()) && !out.contains(name) {
                out.push(*name);
            }
        }
        if text.ends_with('}') {
            open = None;
        }
    }
    out
}

/// How `dts` names each struct of its IR among [`USES`]: by the warning
/// of a `@throws` arm left out and of a key or an index erased, and as
/// the argument of a generic whose members key that type parameter.
/// The smoke test holds that the texts reach each.
pub fn struct_uses(dts: &str) -> Vec<&'static str> {
    let Ok((ir, warnings)) = lowered(dts, false, true) else {
        return Vec::new();
    };
    let mut made = BTreeSet::new();
    structs(&ir.items, "", &mut made);
    let warned = warnings.iter().filter_map(|w| struct_use(w));
    let mut out: Vec<&str> = warned
        .filter(|(_, name)| made.contains(*name))
        .map(|(how, _)| how)
        .collect();
    let keying = keying(dts);
    let given = |t: &Type| match t {
        Type::Named(r) => {
            let generic = r.path.segments.last().map(String::as_str);
            generic.is_some_and(|g| keying.contains(&g))
                && matches!(r.args.first(), Some(Type::Named(a)) if made.contains(&a.path.segments.join(".")))
        }
        _ => false,
    };
    let keys = Keys::new(&ir);
    for k in keys.members() {
        let types = k.member.params.iter().map(|p| &p.ty);
        for t in types.chain([&k.member.result]) {
            t.walk(&mut |t| out.extend(given(t).then_some(USES[2])));
        }
    }
    out
}

/// A member as its line of IR text.
fn member_text(m: &Member) -> String {
    decl_text(&Decl::Member(m.clone()))
}

/// A declaration as its IR text.
fn decl_text(d: &Decl) -> String {
    let ir = Ir {
        items: vec![d.clone()],
        ..Default::default()
    };
    text::print(&ir).replace("ir 1;", "").trim().to_string()
}

/// The interfaces of `items` that are `type interface`s, each by its
/// path.
fn maps(items: &[Decl], at: &str, out: &mut BTreeSet<String>) {
    for d in items {
        match d {
            Decl::Namespace(n) => maps(&n.items, &format!("{at}{}.", n.name), out),
            Decl::Module(m) => maps(&m.items, &format!("{at}{:?}.", m.spec), out),
            Decl::Class(c) if c.type_level => drop(out.insert(format!("{at}{}", c.name))),
            _ => {}
        }
    }
}

/// The structs of `items`, each by its path.
fn structs(items: &[Decl], at: &str, out: &mut BTreeSet<String>) {
    for d in items {
        match d {
            Decl::Namespace(n) => structs(&n.items, &format!("{at}{}.", n.name), out),
            Decl::Module(m) => structs(&m.items, &format!("{at}{:?}.", m.spec), out),
            Decl::Struct(s) => drop(out.insert(format!("{at}{}", s.name))),
            _ => {}
        }
    }
}

/// LOWERING.md, "Structs": a tagged declaration is a struct by "its own
/// declaration", and by a declaration that extends it, so by nothing of
/// the order it is declared in, of what the lowering states a `type
/// interface` or of what a `@throws` names. Gives each declaration that
/// is a struct in one of `ir` and `other` alone, which is `how` it was
/// lowered.
fn restructured(ir: &Ir, other: &Ir, how: &str) -> Vec<String> {
    let (mut written, mut turned) = (BTreeSet::new(), BTreeSet::new());
    structs(&ir.items, "", &mut written);
    structs(&other.items, "", &mut turned);
    let one = |name: &String| match written.contains(name) {
        true => format!("`{name}` is a struct, and none {how}"),
        false => format!("`{name}` is no struct, and one {how}"),
    };
    written.symmetric_difference(&turned).map(one).collect()
}

/// LOWERING.md, "Reach": an interface is a `type interface` by how the
/// source names it, which the order its text declares it and what names
/// it in doesn't change. `reversed` is the text of `ir`
/// with its declarations in the reverse order: it lowers to an IR that
/// validates, with the same `type interface`s and the same structs.
fn ordered(ir: &Ir, reversed: &str, strict: bool) -> Result<(), Failure> {
    let back = lower(reversed, strict)?;
    let input = |back: &Ir| format!("{reversed}\n// {}:\n{}", mode(strict), text::print(back));
    if let Err(es) = validate(&back) {
        let errors: Vec<String> = es.iter().map(ToString::to_string).collect();
        let what = "a lowered IR doesn't validate, with its declarations in the reverse order";
        return Err(Failure::new(
            format!("{what}\n{}", errors.join("\n")),
            input(&back),
        ));
    }
    let moved = restructured(ir, &back, "in the reverse order");
    if !moved.is_empty() {
        let what = "a tagged declaration is a struct by the order of the declarations";
        return Err(Failure::new(
            format!("{what}\n{}\n\n{}", mode(strict), moved.join("\n")),
            format!("{}\n// as written:\n{}", input(&back), text::print(ir)),
        ));
    }
    let (mut written, mut turned) = (BTreeSet::new(), BTreeSet::new());
    maps(&ir.items, "", &mut written);
    maps(&back.items, "", &mut turned);
    if written == turned {
        return Ok(());
    }
    let one = |name: &&String| match written.contains(*name) {
        true => format!("`{name}` is a `type interface`, and an `interface` in the reverse order"),
        false => format!("`{name}` is an `interface`, and a `type interface` in the reverse order"),
    };
    let lines: Vec<String> = written
        .symmetric_difference(&turned)
        .map(|n| one(&n))
        .collect();
    let what = "an interface is a `type interface` by the order of the declarations";
    Err(Failure::new(
        format!("{what}\n{}\n\n{}", mode(strict), lines.join("\n")),
        format!("{}\n// as written:\n{}", input(&back), text::print(ir)),
    ))
}

/// LOWERING.md, "Reach": a map that a function, a class or a variable
/// names where the IR states less than is written is a value all the
/// same. Gives each map of `whole`, the ones a text
/// names so, that `ir` states a `type interface`.
fn reduced(ir: &Ir, whole: &[String]) -> Vec<(&'static str, String)> {
    let mut stated = BTreeSet::new();
    maps(&ir.items, "", &mut stated);
    let reduced = whole.iter().filter(|name| stated.contains(*name));
    let reduced: BTreeSet<&String> = reduced.collect();
    let what = "a map named where the IR states less than is written is a `type interface`";
    let line = |name: &String| format!("`{name}` is a `type interface`");
    reduced.into_iter().map(|name| (what, line(name))).collect()
}

/// LOWERING.md, "Reach": under `--no-type-interfaces` the lowering
/// states none, and the IR validates as it does with them. It "makes no
/// struct" of what `stating`, the IR with them, has none of, and has
/// each of its structs.
fn unstated(dts: &str, stating: &Ir, strict: bool) -> Result<(), Failure> {
    let (ir, _) = lowered(dts, strict, false)?;
    let mut stated = BTreeSet::new();
    maps(&ir.items, "", &mut stated);
    let mut wrong: Vec<String> = stated
        .iter()
        .map(|name| format!("`--no-type-interfaces` states `{name}` a `type interface`"))
        .collect();
    if let Err(es) = validate(&ir) {
        wrong.push("a lowered IR doesn't validate, under `--no-type-interfaces`".into());
        wrong.extend(es.iter().map(ToString::to_string));
    }
    wrong.extend(restructured(stating, &ir, "under `--no-type-interfaces`"));
    if wrong.is_empty() {
        return Ok(());
    }
    let input = format!(
        "{dts}\n// {}, --no-type-interfaces:\n{}",
        mode(strict),
        text::print(&ir)
    );
    Err(Failure::new(wrong.join("\n"), input))
}

/// LOWERING.md, "A use the IR has no form for": "a `@throws` that names
/// it leaves it out", so `dts` without its `@throws` tags lowers to the
/// structs of `ir`.
fn unthrown(dts: &str, ir: &Ir, strict: bool) -> Result<(), Failure> {
    if !dts.contains("@throws") || !dts.contains("@tw-struct") {
        return Ok(());
    }
    let plain = dts.replace("@throws", "@remarks");
    let without = lower(&plain, strict)?;
    let turned = restructured(ir, &without, "without the `@throws` tags");
    if turned.is_empty() {
        return Ok(());
    }
    let what = "a tagged declaration is a struct by what a `@throws` names";
    Err(Failure::new(
        format!("{what}\n{}\n\n{}", mode(strict), turned.join("\n")),
        format!("{dts}\n// {}:\n{}", mode(strict), text::print(ir)),
    ))
}

fn lower_total(src: &mut Source) -> Result<(), Failure> {
    let dts::Reordered {
        text: dts,
        reversed,
        whole,
    } = dts::reordered(src, For::Ir { strict: false });
    stage(&dts);
    dump(&dts);
    for strict in [false, true] {
        let (ir, warnings) = lowered(&dts, strict, true)?;
        let mut unsound = unsound(&ir);
        unsound.extend(unread(&dts, &ir));
        unsound.extend(reduced(&ir, &whole));
        unsound.extend(untagged(&dts, &ir, &warnings));
        let Some((what, _)) = unsound.first() else {
            unstated(&dts, &ir, strict)?;
            unthrown(&dts, &ir, strict)?;
            stage(&reversed);
            ordered(&ir, &reversed, strict)?;
            continue;
        };
        // The first thing wrong, with each error that says it.
        let errors = unsound.iter().filter(|(w, e)| w == what && !e.is_empty());
        let lines: Vec<&str> = [*what]
            .into_iter()
            .chain(errors.map(|(_, e)| e.as_str()))
            .collect();
        let input = format!("{dts}\n// {}:\n{}", mode(strict), text::print(&ir));
        return Err(Failure::new(lines.join("\n"), input));
    }
    Ok(())
}

/// The members of `Sib` (see [`dts::siblings`]) in one lowering.
struct Sib<'a> {
    keys: &'a Keys<'a>,
    members: Vec<Keyed<'a>>,
    /// Its constants, which have no key.
    constants: Vec<&'a Member>,
    strict: bool,
    input: &'a str,
}

/// The calls of the class `Sib` among `keys`' members, and its constants.
fn of_sib<'a>(keys: &Keys<'a>) -> (Vec<Keyed<'a>>, Vec<&'a Member>) {
    let (mut members, mut constants) = (Vec::new(), Vec::new());
    for d in keys.declared() {
        match d {
            Declared::Call(k) if k.class().is_some_and(|c| c.name == "Sib") => members.push(k),
            Declared::Const(c) if c.owner.is_some_and(|o| o.name() == "Sib") => {
                constants.push(c.member)
            }
            _ => {}
        }
    }
    (members, constants)
}

fn js_name(m: &Member) -> &str {
    m.meta
        .attrs
        .js
        .rename()
        .or(m.kind.name())
        .unwrap_or_default()
}

/// `@js(args = (...))`: the member passes a constant.
fn args(m: &Member) -> Option<&[Expr]> {
    m.meta.attrs.js.args()
}

fn boxless(t: &Type) -> Type {
    let t = match t {
        Type::ScalarBox(s) => Type::Scalar(*s),
        Type::StrBox => Type::Str,
        Type::BigIntBox => Type::BigInt,
        Type::UnitBox => Type::Unit,
        Type::VecBox(t) => Type::Vec(t.clone()),
        Type::ArrBox(t) => Type::Array(t.clone()),
        Type::TupleBox(ts) => Type::Tuple(ts.clone()),
        t => t.clone(),
    };
    let nested = |inner: &Type| (*inner != t).then(|| boxless(inner));
    t.map(&nested)
}

impl<'a> Sib<'a> {
    /// A failure of `relation`, with the lines of the text that declare
    /// the members `detail` names, each under its doc comment.
    fn fail(&self, relation: &str, detail: String) -> Failure {
        let mut message = format!("{relation}\n{}\n\n{detail}\n", mode(self.strict));
        let mut doc = Vec::new();
        for line in self.input.lines().take_while(|l| !l.starts_with("// ")) {
            let text = line.trim_start();
            if text.starts_with("/**") && !text.contains("*/") || text.starts_with('*') {
                doc.push(line);
                continue;
            }
            let name = match text.split_once("*/ ") {
                Some((_, member)) if text.starts_with("/**") => member,
                _ => text,
            };
            let name = name.split(['(', ':', '?']).next().unwrap_or_default();
            if line.starts_with("  ") && detail.contains(&format!("`{name}`")) {
                for line in doc.drain(..).chain([line]) {
                    message.push_str(line);
                    message.push('\n');
                }
            }
            doc.clear();
        }
        Failure::new(message, self.input)
    }

    fn named(&self, name: &str) -> Vec<&Keyed<'a>> {
        let named = |k: &&Keyed<'a>| js_name(k.member) == name;
        self.members.iter().filter(named).collect()
    }

    /// Whether the parameter `p` of `k` has a variant per arm of its
    /// enum (§7).
    fn expands(&self, k: &Keyed<'_>, p: &Param) -> bool {
        matches!(k.role, Role::Import(_)) && union::expands(self.keys, &p.ty, &k.cx)
    }

    /// The one overload of `name`, when it passes each parameter as it
    /// is: no constant, and no enum to expand.
    fn plain(&self, name: &str) -> Option<&Keyed<'a>> {
        match self.named(name).as_slice() {
            [k] if args(k.member).is_none()
                && !k.member.params.iter().any(|p| self.expands(k, p)) =>
            {
                Some(k)
            }
            _ => None,
        }
    }

    /// `t` as it reads whatever names it: its aliases written out, an
    /// enum as its arms and a dictionary as its fields, which the
    /// producer names for where they're written.
    fn shape(&self, t: &Type, cx: &Context<'_>, depth: u32) -> Type {
        let t = self.keys.symbols.absolute(t, cx, &HashMap::new());
        t.map(&|t| {
            let Type::Named(r) = t else {
                return None;
            };
            if depth > 8 {
                return None;
            }
            if let Some((_, body)) = self.keys.symbols.unfold(r, cx) {
                return Some(self.shape(&body, cx, depth + 1));
            }
            let Target::Decl(_, decl) = self.keys.symbols.resolve(&r.path, cx)? else {
                return None;
            };
            let cx = self.keys.symbols.inside(&r.path, cx)?;
            let spell = |t: &Type| text::print_type(&self.shape(t, &cx, depth + 1));
            let parts: Vec<String> = match decl {
                TypeDecl::Enum(e) => {
                    let arm = |a: &Arm| match a.meta.attrs.js.literal() {
                        Some(l) => text::print_type(&Type::Lit(l.clone())),
                        None => {
                            let payload: Vec<String> = a.payload.iter().map(spell).collect();
                            format!("({})", payload.join(", "))
                        }
                    };
                    e.arms.iter().map(arm).collect()
                }
                TypeDecl::Class(c)
                    if c.members.iter().any(|m| m.meta.attrs.js.object().is_some()) =>
                {
                    let field = |m: &Member| {
                        let ps: Vec<String> = m.params.iter().map(|p| spell(&p.ty)).collect();
                        format!("{:?}({}): {}", m.kind, ps.join(", "), spell(&m.result))
                    };
                    c.members.iter().map(field).collect()
                }
                _ => return None,
            };
            Some(Type::named([format!("{{{}}}", parts.join("; "))]))
        })
    }

    fn spell(&self, t: &Type, k: &Keyed<'_>) -> String {
        text::print_type(&self.shape(t, &k.cx, 0))
    }

    /// A member as it reads whatever it's called.
    fn reading(&self, k: &Keyed<'_>) -> String {
        self.reading_of(k.member.clone(), k)
    }

    /// [`Sib::reading`], of `m` in the place of `k`'s member.
    fn reading_of(&self, mut m: Member, k: &Keyed<'_>) -> String {
        m.meta.doc = None;
        m.meta.attrs.js.retain(|j| !matches!(j, JsEntry::Name(_)));
        m.kind = match m.kind {
            MemberKind::Get(_) => MemberKind::Get("m".into()),
            MemberKind::Set(_) => MemberKind::Set("m".into()),
            _ => MemberKind::Method("m".into()),
        };
        for p in &mut m.params {
            p.ty = self.shape(&p.ty, &k.cx, 0);
        }
        m.result = self.shape(&m.result, &k.cx, 0);
        let ir = Ir {
            items: vec![Decl::Member(m)],
            ..Default::default()
        };
        text::print(&ir).replace("ir 1;", "").trim().to_string()
    }

    fn readings(&self, name: &str) -> Vec<String> {
        let mut all: Vec<String> = self.named(name).iter().map(|k| self.reading(k)).collect();
        all.sort();
        all
    }

    /// `a` and `b` lower to the same members.
    fn alike(&self, relation: &str, a: &str, b: &str) -> Result<(), Failure> {
        let (ra, rb) = (self.readings(a), self.readings(b));
        if ra.is_empty() || rb.is_empty() || ra == rb {
            return Ok(());
        }
        let detail = format!(
            "`{a}` is\n{}\nand `{b}` is\n{}",
            ra.join("\n"),
            rb.join("\n")
        );
        Err(self.fail(relation, detail))
    }

    /// `name`'s type, a parameter's or else the result's, is `want`.
    fn is(&self, relation: &str, name: &str, param: bool, want: &Type) -> Result<(), Failure> {
        let Some(k) = self.plain(name) else {
            return Ok(());
        };
        let got = match (param, k.member.params.first()) {
            (true, Some(p)) => &p.ty,
            (true, None) => return Ok(()),
            (false, _) => &k.member.result,
        };
        let spell = |t: &Type| text::print_type(&boxless(&self.shape(t, &k.cx, 0)));
        let (got, want) = (spell(got), spell(want));
        if got == want {
            return Ok(());
        }
        Err(self.fail(relation, format!("`{name}` has `{got}`, not `{want}`")))
    }

    /// The first parameter of `name`, when it's passed as it is.
    fn param(&self, name: &str) -> Option<Type> {
        let k = self.plain(name)?;
        Some(k.member.params.first()?.ty.clone())
    }

    fn result(&self, name: &str) -> Option<Type> {
        Some(self.plain(name)?.member.result.clone())
    }

    /// `t` with `null`, `undefined` or both in its union, by §9's table:
    /// `T!`, `T?`, and `T?` by default or `T?!` strictly. `Any` holds
    /// them already.
    fn with(&self, t: &Type, null: bool, undefined: bool) -> Option<Type> {
        let (base, u, n) = self
            .keys
            .symbols
            .empties(&self.shape(t, &Context::default(), 0), &Context::default());
        match base {
            Type::Any if !u && !n => return Some(Type::Any),
            Type::Any | Type::Unit | Type::Never => return None,
            _ => {}
        }
        Some(match (u || undefined, n || null) {
            (true, true) if self.strict => Type::optional(Type::optional(base, false), true),
            (true, _) => Type::optional(base, false),
            (false, true) => Type::optional(base, true),
            (false, false) => base,
        })
    }

    /// §3, §9: an alias is another name for its type, and "an empty
    /// applies to what's under it ... where an alias is used".
    fn alias(&self) -> Result<(), Failure> {
        let relation = "a type lowers the same through `type S = T`";
        for name in ["lead", "last", "opt", "res", "prop", "maybe"] {
            self.alike(relation, name, &format!("{name}_s"))?;
        }
        Ok(())
    }

    /// §9: "an empty applies to what's under it, where a type argument
    /// is substituted".
    fn generic(&self) -> Result<(), Failure> {
        let relation = "a type lowers the same as the argument of `type G<X> = X`";
        for name in ["lead", "last", "res", "prop"] {
            self.alike(relation, name, &format!("{name}_g"))?;
        }
        Ok(())
    }

    /// §9's table: `T | null` is `T!`, `T | undefined` is `T?`, and
    /// `T | null | undefined` is `T?`, or `T?!` strictly; "a member
    /// result that is `T | null` is `T!`".
    fn table(&self) -> Result<(), Failure> {
        let relation = "`T | null` is `T!`, `T | undefined` is `T?`, and both are `T?` or `T?!`";
        for (name, param) in [("lead", true), ("res", false)] {
            let t = match param {
                true => self.param(name),
                false => self.result(name),
            };
            let Some(t) = t else { continue };
            for (suffix, null, undefined) in
                [("n", true, false), ("u", false, true), ("b", true, true)]
            {
                if let Some(want) = self.with(&t, null, undefined) {
                    self.is(relation, &format!("{name}_{suffix}"), param, &want)?;
                }
            }
        }
        Ok(())
    }

    /// CONVENTIONS.md, "Writes": a setter "expresses `undefined` by not
    /// being called" and writes `null`, so it takes its property's type
    /// less `undefined`: `T!` where the type admits `null` (§9).
    fn setter(&self) -> Result<(), Failure> {
        let relation = "a setter takes its property's type, less the `undefined` it writes by not being called";
        // `prop_b` and `maybe_n` are written with `null`.
        for (name, null) in [
            ("prop", None),
            ("prop_b", Some(true)),
            ("maybe", None),
            ("maybe_n", Some(true)),
        ] {
            let all = self.named(name);
            let [get, set] = all.as_slice() else { continue };
            if let Some((read, written, want)) = self.written(get, set, null) {
                let detail = format!(
                    "`{name}` is read as `{read}` and written as `{written}`, not `{want}`"
                );
                return Err(self.fail(relation, detail));
            }
        }
        // `?:` adds only the `undefined` a setter doesn't write.
        let relation = "`x?: T` is set as `x: T` is";
        for (required, optional) in [("prop", "maybe"), ("prop_b", "maybe_n")] {
            let (a, b) = (self.arms(required, true), self.arms(optional, true));
            if a.is_empty() || b.is_empty() || a == b {
                continue;
            }
            let detail = format!("`{required}` is set to {a:?}, and `{optional}` to {b:?}");
            return Err(self.fail(relation, detail));
        }
        Ok(())
    }

    /// A property whose setter `set` doesn't take its getter `get`'s
    /// type less `undefined`: what it's read as, what it's written as,
    /// and what that would be. By default a getter's `T?` is of either
    /// empty, so `null` says whether the property's type admits `null`,
    /// and unsaid the setter is `T` or `T!`.
    fn written(
        &self,
        get: &Keyed<'_>,
        set: &Keyed<'_>,
        null: Option<bool>,
    ) -> Option<(String, String, String)> {
        let (MemberKind::Get(_), MemberKind::Set(_)) = (&get.member.kind, &set.member.kind) else {
            return None;
        };
        let [value] = set.member.params.as_slice() else {
            return None;
        };
        if self.expands(set, value) {
            return None;
        }
        let shaped = self.shape(&get.member.result, &get.cx, 0);
        let (base, undefined, read_null) = self.keys.symbols.empties(&shaped, &get.cx);
        let null = match (read_null, undefined && !self.strict) {
            // `any` holds `null` itself.
            _ if base == Type::Any => Some(false),
            (true, _) => Some(true),
            (false, true) => null,
            (false, false) => Some(false),
        };
        let wants: Vec<Type> = [(false, base.clone()), (true, Type::optional(base, true))]
            .into_iter()
            .filter(|(n, _)| null.is_none_or(|null| null == *n))
            .map(|(_, t)| t)
            .collect();
        let got = self.spell(&value.ty, set);
        let wants: Vec<String> = wants.iter().map(|t| self.spell(t, set)).collect();
        (!wants.contains(&got)).then(|| {
            let read = self.spell(&get.member.result, get);
            (read, got, wants.join("` or `"))
        })
    }

    /// The values a member writes for `x`: a parameter's type, or the
    /// constant it passes. A call without the parameter isn't one.
    fn arms(&self, name: &str, setters: bool) -> Vec<String> {
        self.arms_but(name, setters, false)
    }

    /// [`Sib::arms`], `but_null` without the `null` among them: a `T!`
    /// is its `T`, and the constant isn't one.
    fn arms_but(&self, name: &str, setters: bool, but_null: bool) -> Vec<String> {
        let mut arms = Vec::new();
        for k in self.named(name) {
            let m = k.member;
            if setters != matches!(m.kind, MemberKind::Set(_))
                || matches!(m.kind, MemberKind::Get(_))
            {
                continue;
            }
            match (m.params.as_slice(), args(m)) {
                ([p], None) => {
                    let ty = match self.shape(&p.ty, &k.cx, 0) {
                        Type::Nullable(t, true) if but_null => *t,
                        t => t,
                    };
                    arms.push(text::print_type(&ty));
                }
                ([], Some([Expr::Lit(Literal::Null)])) if but_null => {}
                ([], Some(args)) => arms.push(format!("{args:?}")),
                _ => {}
            }
        }
        arms.sort();
        arms
    }

    /// §9's table has `x?: T` in one row, parameter or property, and
    /// CONVENTIONS.md's "Writes" gives a setter the arms of a parameter
    /// that is left out for `undefined`, beside the `null` it writes: by
    /// default an omitted argument stands for that too.
    fn optional(&self) -> Result<(), Failure> {
        let relation = match self.strict {
            true => "`x?: T` writes the same values as a parameter and as a property",
            false => {
                "`x?: T` writes the same values as a parameter and as a property, \
                 but the `null` an omitted argument stands for"
            }
        };
        for (param, prop) in [("opt", "maybe"), ("opt_n", "maybe_n")] {
            let arms = |name: &str, setters: bool| self.arms_but(name, setters, !self.strict);
            if self.named(param).is_empty()
                || self.arms(prop, true).is_empty()
                || arms(param, false) == arms(prop, true)
            {
                continue;
            }
            let (a, b) = (self.arms(param, false), self.arms(prop, true));
            let detail = format!("`{param}` passes {a:?}, and `{prop}` is set to {b:?}");
            return Err(self.fail(relation, detail));
        }
        Ok(())
    }

    /// CONVENTIONS.md, "Writes": "a required trailing `x: T | undefined`
    /// expands like `x?: T`"; and §9's table has `T | null | undefined`
    /// and `x?: T | null` in one row.
    fn trailing(&self) -> Result<(), Failure> {
        let relation = "a trailing `x: T | undefined` lowers like `x?: T`";
        // `any | undefined` is `any`, which a call can't leave out.
        if !self.arms("opt", false).iter().any(|arm| arm == "Any") {
            self.alike(relation, "opt", "last_u")?;
            self.alike(relation, "opt_n", "last_b")?;
        }
        let relation = "`x: T | null | undefined` is read like `x?: T | null`";
        let getter = |name: &str| {
            let all = self.named(name);
            let get = all
                .iter()
                .find(|k| matches!(k.member.kind, MemberKind::Get(_)))?;
            Some(self.spell(&get.member.result, get))
        };
        match (getter("prop_b"), getter("maybe_n")) {
            // `any` holds both, and only the member's `?` is its own.
            (Some(a), _) if a == "Any" => Ok(()),
            (Some(a), Some(b)) if a != b => Err(self.fail(
                relation,
                format!("`prop_b` is `{a}`, and `maybe_n` is `{b}`"),
            )),
            _ => Ok(()),
        }
    }

    /// `NonNullable<T>` is `T` without `null` and `undefined`, however
    /// `T` is written.
    fn non_nullable(&self) -> Result<(), Failure> {
        self.alike(
            "`NonNullable<S>` is `NonNullable` of what `S` names",
            "nn",
            "nn_s",
        )?;
        let relation = "`NonNullable<T>` has no empty";
        for name in ["nn", "nn_s"] {
            for k in self.named(name) {
                let shaped = self.shape(&k.member.result, &k.cx, 0);
                if let (_, false, false) = self.keys.symbols.empties(&shaped, &k.cx) {
                    continue;
                }
                let detail = format!("`{name}` is `{}`", text::print_type(&shaped));
                return Err(self.fail(relation, detail));
            }
        }
        Ok(())
    }

    /// §9, "the producer decides how many states a TS union keeps, once":
    /// a type means the same inside another. A type argument is its box
    /// (§13), which is the same type.
    fn nested(&self) -> Result<(), Failure> {
        let relation = "a type nested in another lowers as it does alone";
        let err = Path::err;
        let func = |params: Vec<Type>, result: Type| {
            Type::Fn(Box::new(FnType {
                params,
                rest: false,
                result,
                throws: None,
            }))
        };
        if let Some(p) = self.param("lead") {
            let holder = Type::Named(TypeRef {
                path: Path::new(["Holder"]),
                args: vec![p.clone()],
            });
            self.is(relation, "elem", true, &Type::Array(Box::new(p.clone())))?;
            self.is(
                relation,
                "field",
                true,
                &Type::Tuple(vec![p.clone(), Type::Str]),
            )?;
            self.is(relation, "arg", true, &holder)?;
            self.is(relation, "cbp", true, &func(vec![p], Type::Unit))?;
        }
        let relation = "a result nested in another lowers as it does alone";
        match self.result("res") {
            None | Some(Type::Unit | Type::Never | Type::Future(..)) => Ok(()),
            Some(r) => {
                self.is(relation, "res_e", false, &Type::Array(Box::new(r.clone())))?;
                self.is(
                    relation,
                    "later",
                    false,
                    &Type::Future(Box::new(r.clone()), err()),
                )?;
                self.is(relation, "cbr", true, &func(Vec::new(), r))
            }
        }
    }

    /// §9: `@tw-nullish` "tells the producer to collapse a declaration's
    /// `null` into `undefined`, so reads and writes are plain `T?`".
    fn nullish(&self) -> Result<(), Failure> {
        self.alike("`@tw-nullish` reads through `type S = T`", "nul", "nul_s")?;
        let relation = "`@tw-nullish` leaves no `!`";
        for name in ["nul", "nul_s"] {
            for k in self.named(name) {
                let m = k.member;
                for t in m.params.iter().map(|p| &p.ty).chain([&m.result]) {
                    let shaped = self.shape(t, &k.cx, 0);
                    let mut null = false;
                    shaped.walk(&mut |t| null |= matches!(t, Type::Nullable(_, true)));
                    if null {
                        let detail = format!("`{name}` has `{}`", text::print_type(&shaped));
                        return Err(self.fail(relation, detail));
                    }
                }
            }
        }
        Ok(())
    }

    /// LOWERING.md, "Deprecation" and "Features": a tag is stated on
    /// what it is written on, a property's on its getter and its setter,
    /// one overload's on that overload and a constant's on the constant,
    /// and leaves the doc.
    fn stated(&self) -> Result<(), Failure> {
        let relation = "a member states the `@deprecated` and the `@tw-feature`s written on it, and no other does";
        let deprecated = |note: Option<&str>| {
            Some(Deprecated {
                note: note.map(String::from),
            })
        };
        // How many members each name lowers to.
        let mut found: HashMap<&str, usize> = HashMap::new();
        let calls = self.members.iter().map(|k| (k.member, Some(k)));
        let constants = self.constants.iter().map(|m| (*m, None));
        for (m, call) in calls.chain(constants) {
            let name = js_name(m);
            let text = matches!(m.params.first(), Some(p) if p.ty == Type::Str);
            let (wants, features): (_, &[&str]) = match name {
                "dep" | "dep_p" | "DEP_K" => (deprecated(None), &[]),
                "dep_n" => (deprecated(Some("Use `dep`: it stays.")), &[]),
                "DEP_KN" => (deprecated(Some("Use `FEAT_K`.")), &[]),
                "dep_o" if text => (deprecated(None), &[]),
                "feat" => (None, &["f1"]),
                "feat_two" => (None, &["f1", "f2"]),
                "feat_p" => (None, &["f2"]),
                "FEAT_K" => (None, &["f2", "f1"]),
                _ => (None, &[]),
            };
            let attrs = &m.meta.attrs;
            let doc = m.meta.doc.as_deref().unwrap_or_default();
            let tagged = doc.contains("@deprecated") || doc.contains("@tw-feature");
            // A constant is a call's, where it lowers as a getter.
            let constant = matches!(name, "DEP_K" | "DEP_KN" | "FEAT_K");
            let lowered = constant == call.is_none();
            if attrs.deprecated != wants || attrs.feature != features || tagged || !lowered {
                let reading = match call {
                    Some(k) => self.reading(k),
                    None => member_text(m),
                };
                return Err(self.fail(relation, format!("`{name}` is\n{reading}")));
            }
            *found.entry(name).or_default() += 1;
        }
        let rows = [
            ("dep", 1),
            ("dep_n", 1),
            ("dep_p", 2),
            ("dep_o", 2),
            ("feat", 1),
            ("feat_two", 1),
            ("feat_p", 2),
            ("DEP_K", 1),
            ("DEP_KN", 1),
            ("FEAT_K", 1),
        ];
        for (name, members) in rows {
            if found.get(name) != Some(&members) {
                let detail = format!("`{name}` isn't {members} of the members");
                return Err(self.fail(relation, detail));
            }
        }
        Ok(())
    }

    /// What the future `name` returns rejects with.
    fn rejection(&self, name: &str) -> Option<Path> {
        match self.result(name)? {
            Type::Future(_, e) => Some(e),
            _ => None,
        }
    }

    /// `name` is `base` but for what its future rejects with, `rejects`.
    fn fails(&self, relation: &str, name: &str, base: &str, rejects: &Path) -> Result<(), Failure> {
        let (Some(k), Some(b)) = (self.plain(name), self.plain(base)) else {
            return Ok(());
        };
        let mut want = b.member.clone();
        let Type::Future(_, e) = &mut want.result else {
            return Ok(());
        };
        *e = rejects.clone();
        let (got, want) = (self.reading(k), self.reading_of(want, b));
        if got == want {
            return Ok(());
        }
        let detail = format!("`{name}` is\n{got}\nand `{base}` with these would be\n{want}");
        Err(self.fail(relation, detail))
    }

    /// LOWERING.md, "`@throws` JSDoc": "on a callable
    /// returning a `Promise`, `@throws` names what the promise rejects
    /// with", in its forms: "`@throws {never | TypeError}` collapse to
    /// `@throws {TypeError}`", "multiple `@throws` lines aggregate into
    /// one effective union", and "pure prose, no structured type
    /// extracted", beside which `never` on another line stands.
    fn rejects(&self) -> Result<(), Failure> {
        let never = Path::never();
        let (Some(e), Some(x)) = (self.rejection("later_te"), self.rejection("later_tx")) else {
            return Ok(());
        };
        let relation = "`@throws {E}` names a `Promise`'s rejection";
        for (name, rejects) in [("later_te", &e), ("later_tx", &x)] {
            if rejects.is_err() || rejects.is_never() {
                let rejects = text::print_path(rejects);
                let detail = format!("`{name}` rejects with `{rejects}`");
                return Err(self.fail(relation, detail));
            }
        }
        let relation =
            "a `Promise`'s `@throws` changes what it rejects with, and its call throws nothing";
        let rows = [("later_tn", &never), ("later_te", &e), ("later_tx", &x)];
        for (name, rejects) in rows {
            self.fails(relation, name, "later", rejects)?;
        }
        let relation = "`never` beside a type names the type, lines are one union, and a line with no type names nothing";
        for (a, b) in [
            ("later_tm", "later_te"),
            ("later_tx_te", "later_tu"),
            ("later_tp", "later"),
            ("later_tn_tp", "later_tn"),
        ] {
            self.alike(relation, a, b)?;
        }
        // §3: an alias is another name for its type.
        let relation = "a `Promise`'s `@throws` reads through `type SP = Promise<T>`";
        for name in rows.iter().map(|(name, _)| *name).chain(["later"]) {
            self.alike(relation, name, &format!("{name}_s"))?;
        }
        Ok(())
    }
}

/// What the spec says of the members of `Sib`, which holds or fails.
type Relation = fn(&Sib<'_>) -> Result<(), Failure>;

const RELATIONS: &[Relation] = &[
    |s| s.alias(),
    |s| s.generic(),
    |s| s.table(),
    |s| s.setter(),
    |s| s.optional(),
    |s| s.trailing(),
    |s| s.non_nullable(),
    |s| s.nested(),
    |s| s.nullish(),
    |s| s.rejects(),
    |s| s.stated(),
];

/// LOWERING.md, "`--annotate` side files": "the tags are applied to
/// the input's declarations by declaration name and member name", so a
/// member reads under a side file's `@throws` and `@tw-feature` as it
/// does with them written on it, and a constant states the same.
fn annotated(sided: &dts::Sided, inline: &Sib<'_>) -> Result<(), Failure> {
    let relation = "a member reads the same under a side file's tags as with them written on it";
    let strict = inline.strict;
    let text = format!(
        "{}\n// the text without its tags, under --annotate:\n{}",
        sided.inline, sided.side
    );
    let fail =
        |detail: String| Failure::new(format!("{relation}\n{}\n\n{detail}", mode(strict)), &text);
    let parse = |dts: &str| {
        let parsed = ts_gen::parse_source(dts, None).map_err(|e| e.to_string());
        parsed.and_then(|(module, gctx)| match gctx.diagnostics.has_errors() {
            true => Err(gctx.diagnostics.render(false)),
            false => Ok((module, gctx)),
        })
    };
    let (module, mut gctx) = parse(&sided.plain).map_err(&fail)?;
    let (annotations, agctx) =
        parse(&sided.side).map_err(|e| fail(format!("the side file has errors\n{e}")))?;
    let errors = ts_gen::parse::annotate::apply(&mut gctx, &module, &annotations, &agctx);
    if !errors.is_empty() {
        let detail = format!("the side file doesn't apply\n{}", errors.join("\n"));
        return Err(fail(detail));
    }
    let opts = ts_gen::lower::Options {
        strict_nullable: strict,
        ..Default::default()
    };
    let ir = lower_with(&module, &gctx, &opts).ir;
    let keys = Keys::new(&ir);
    let (members, constants) = of_sib(&keys);
    let side = Sib {
        keys: &keys,
        members,
        constants,
        input: "",
        ..*inline
    };
    let mut names: Vec<&str> = inline.members.iter().map(|k| js_name(k.member)).collect();
    names.sort_unstable();
    names.dedup();
    for name in names {
        let (a, b) = (inline.readings(name), side.readings(name));
        if a != b {
            let detail = format!(
                "`{name}` is\n{}\nand under the side file\n{}",
                a.join("\n"),
                b.join("\n")
            );
            return Err(fail(detail));
        }
    }
    let constants =
        |sib: &Sib<'_>| -> Vec<String> { sib.constants.iter().map(|m| member_text(m)).collect() };
    let (a, b) = (constants(inline), constants(&side));
    if a != b {
        let detail = format!(
            "its constants are\n{}\nand under the side file\n{}",
            a.join("\n"),
            b.join("\n")
        );
        return Err(fail(detail));
    }
    Ok(())
}

fn lower_siblings(src: &mut Source) -> Result<(), Failure> {
    let strict = src.flip();
    let sided = dts::sided(src, For::Ir { strict });
    let dts = &sided.inline;
    stage(dts);
    dump(dts);
    // Which relation is checked first, so that one a type always breaks
    // doesn't hide the others.
    let first = src.below(RELATIONS.len());
    let ir = lower(dts, strict)?;
    let input = format!("{dts}\n// {}:\n{}", mode(strict), text::print(&ir));
    let keys = Keys::new(&ir);
    let (members, constants) = of_sib(&keys);
    let sib = Sib {
        keys: &keys,
        members,
        constants,
        strict,
        input: &input,
    };
    for i in 0..RELATIONS.len() {
        RELATIONS[(first + i) % RELATIONS.len()](&sib)?;
    }
    annotated(&sided, &sib)
}

pub const RUST: Oracle = Oracle {
    name: "rust-total",
    about: "a `.d.ts` generates Rust that parses, with a binding for every member of its IR",
    check: rust_total,
    cost: 100,
};

pub const RUST_SIBLINGS: Oracle = Oracle {
    name: "rust-siblings",
    about: "a member has the same Rust types written out and through an alias",
    check: rust_siblings,
    cost: 100,
};

/// How the generator ran: its output and its warnings.
pub(crate) struct Generated {
    pub(crate) rust: String,
    warnings: Vec<String>,
    /// The `[features]` table of a run with `--cargo-features`.
    pub(crate) features: Option<String>,
}

fn fails(e: impl std::fmt::Display, dts: &str) -> Failure {
    Failure::new(format!("the generator fails\n{e}"), dts)
}

/// The IR of `dts`, as `ts-gen` hands it to `ts-gen-wasm-bindgen`.
pub(crate) fn handed(dts: &str) -> Result<Ir, Failure> {
    static STD: std::sync::OnceLock<ts_gen_abi::ir::Ir> = std::sync::OnceLock::new();
    let std = STD.get_or_init(|| ts_gen_abi::text::parse(ts_gen_abi::STD_IR).unwrap());
    let (module, gctx) = ts_gen::parse_source(dts, None).map_err(|e| fails(e, dts))?;
    let opts = Options {
        with: vec![std.clone()],
        ..Default::default()
    };
    Ok(lower_with(&module, &gctx, &opts).ir)
}

/// The Rust of `ir`, which `dts` lowers to, by default or with
/// `--experimental-generic-mono`, and with `--cargo-features` if `gates`.
pub(crate) fn generate_from(
    ir: Ir,
    dts: &str,
    mono: bool,
    gates: bool,
) -> Result<Generated, Failure> {
    let options = ts_gen_wasm_bindgen::GenerateOptions::new()
        .experimental_generic_mono(mono)
        .features(gates)
        .rustfmt(false);
    let made = ts_gen_wasm_bindgen::generate(ir, None, |_| {}, &options);
    let made = made.map_err(|e| fails(e, dts))?;
    Ok(Generated {
        rust: made.rust,
        warnings: made.diagnostics.warnings,
        features: made.features,
    })
}

/// The Rust of `dts`, as `ts-gen-wasm-bindgen` generates it from the IR
/// `ts-gen` hands it, by default or with `--experimental-generic-mono`.
fn generate(dts: &str, mono: bool) -> Result<Generated, Failure> {
    generate_from(handed(dts)?, dts, mono, false)
}

pub(crate) fn config(mono: bool) -> &'static str {
    match mono {
        true => "--experimental-generic-mono",
        false => "by default",
    }
}

/// The skips that are the generator's to make, by the end of their
/// warning. Any other warning of a skip is a failure.
const SKIPS: &[&str] = &["a required field without a setter; `new` and `builder` skipped"];

/// The warnings of a skip that isn't the generator's to make.
fn skipped(warnings: &[String]) -> impl Iterator<Item = &String> {
    let listed = |w: &String| SKIPS.iter().any(|s| w.ends_with(s));
    warnings
        .iter()
        .filter(move |w| w.contains("skipped") && !listed(w))
}

/// The warning of a binding that names a struct "where no wrapper
/// converts it" (CONVENTIONS.md, "Structs"), which is the generator's to
/// skip where [`unconverted`] holds.
const UNCONVERTED: &str = "where no wrapper converts it";

/// Whether `t` names a struct, through its aliases.
fn names_struct(keys: &Keys<'_>, t: &Type, cx: &Context<'_>, depth: u32) -> bool {
    let mut found = false;
    t.walk(&mut |t| {
        let Type::Named(r) = t else { return };
        found |= match keys.symbols.unfold(r, cx) {
            Some((_, body)) => depth < 8 && names_struct(keys, &body, cx, depth + 1),
            None => matches!(
                keys.symbols.resolve(&r.path, cx),
                Some(Target::Decl(_, TypeDecl::Struct(_)))
            ),
        };
    });
    found
}

/// CONVENTIONS.md, "Structs": a wrapper converts a struct that is a
/// parameter, a result, either with an empty, the element of a list, a
/// promise that a call awaits, and a field of a struct that is one of
/// these. "Anywhere else a struct has no binding": in a function type, a
/// type argument, a tuple, a list of anything but the struct itself, and
/// a promise that is no result (`awaited`). Whether `t` names one there.
fn unconverted(keys: &Keys<'_>, t: &Type, cx: &Context<'_>, awaited: bool, depth: u32) -> bool {
    let named = |t: &Type| names_struct(keys, t, cx, 0);
    let under = |t: &Type| unconverted(keys, t, cx, false, depth + 1);
    match t {
        _ if depth > 8 => false,
        Type::Named(r) => {
            if let Some((_, body)) = keys.symbols.unfold(r, cx) {
                return unconverted(keys, &body, cx, awaited, depth + 1);
            }
            match keys.symbols.resolve(&r.path, cx) {
                Some(Target::Decl(_, TypeDecl::Struct(s))) => {
                    let inside = keys.symbols.inside(&r.path, cx);
                    let field =
                        |f: &Field| unconverted(keys, &f.ty, cx_of(&inside, cx), false, depth + 1);
                    s.fields.iter().any(field)
                }
                // An enum with an arm of a struct is any value.
                Some(Target::Decl(_, TypeDecl::Enum(_))) => false,
                _ => r.args.iter().any(named),
            }
        }
        Type::Nullable(inner, _) => unconverted(keys, inner, cx, awaited, depth),
        Type::Array(elem) => match &**elem {
            Type::Named(_) => under(elem),
            elem => named(elem),
        },
        Type::Future(value, _) if awaited => under(value),
        t => named(t),
    }
}

fn cx_of<'a, 'b>(inside: &'a Option<Context<'b>>, cx: &'a Context<'b>) -> &'a Context<'b> {
    inside.as_ref().unwrap_or(cx)
}

/// Whether a binding of `k` has a struct where no wrapper converts it.
fn skips(keys: &Keys<'_>, k: &Keyed<'_>) -> bool {
    let m = k.member;
    let awaited = !matches!(m.kind, MemberKind::Get(_));
    m.params
        .iter()
        .any(|p| unconverted(keys, &p.ty, &k.cx, false, 0))
        || unconverted(keys, &m.result, &k.cx, awaited, 0)
}

/// Whether `ir` has a member of the JS name `name` that [`skips`], or a
/// struct or an alias of the name with a struct no wrapper converts,
/// which a warning of [`UNCONVERTED`] is then about.
fn skips_named(ir: &Ir, name: &str) -> bool {
    fn types<'a>(items: &'a [Decl], name: &str, out: &mut Vec<&'a Type>) {
        for d in items {
            match d {
                Decl::Namespace(n) => types(&n.items, name, out),
                Decl::Module(m) => types(&m.items, name, out),
                Decl::Struct(s) if s.name == name => out.extend(s.fields.iter().map(|f| &f.ty)),
                Decl::Alias(a) if a.name == name => out.push(&a.ty),
                _ => {}
            }
        }
    }
    let keys = Keys::new(ir);
    let member = keys.members().iter().any(|k| {
        // A constructor is warned of by its class's name.
        let named = match (&k.member.kind, k.class()) {
            (MemberKind::New(None), Some(c)) => c.name == name,
            _ => js_name(k.member) == name,
        };
        named && skips(&keys, k)
    });
    let mut all = Vec::new();
    types(&ir.items, name, &mut all);
    let cx = Context::default();
    member || all.iter().any(|t| unconverted(&keys, t, &cx, false, 0))
}

/// The lines of `dts` that declare `name`.
fn declaring<'a>(dts: &'a str, name: &str) -> Vec<&'a str> {
    let declares = |l: &&str| {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        l.match_indices(name).any(|(at, _)| {
            let (before, after) = (&l[..at], &l[at + name.len()..]);
            !before.ends_with(word) && !after.starts_with(word)
        })
    };
    dts.lines().filter(declares).collect()
}

/// What a Rust import binds: a method, a getter, a setter or a
/// constructor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Form {
    Method,
    Get,
    Set,
    New,
}

/// A Rust import of a JS member, with its types as tokens.
struct Binding {
    /// The type whose member it is; `None` for a function or a variable.
    owner: Option<String>,
    form: Form,
    /// The JS name; empty for a constructor.
    name: String,
    params: Vec<String>,
    result: String,
}

/// `t`'s tokens, a space between each, without the comma that ends a
/// list of arguments broken over lines.
fn tokens(t: &impl quote::ToTokens) -> String {
    let tokens = t.to_token_stream().to_string();
    tokens.replace(" , >", " >").replace(" ,)", ")")
}

/// The imports of a generated file, and its type aliases by name.
#[derive(Default)]
struct Bindings {
    imports: Vec<Binding>,
    aliases: HashMap<String, String>,
    /// The name a type declared under another is exported as: one
    /// js-sys declares too is `Promise_`, and `pub use Promise_ as
    /// Promise`.
    exported: HashMap<String, String>,
}

impl Bindings {
    fn of(file: &syn::File) -> Bindings {
        let mut out = Bindings::default();
        out.items(&file.items);
        out
    }

    fn items(&mut self, items: &[syn::Item]) {
        for item in items {
            match item {
                syn::Item::Mod(m) => {
                    if let Some((_, items)) = &m.content {
                        self.items(items);
                    }
                }
                syn::Item::Type(t) => {
                    self.aliases.insert(t.ident.to_string(), tokens(&t.ty));
                }
                syn::Item::ForeignMod(block) => self.block(block),
                syn::Item::Use(syn::ItemUse {
                    tree: syn::UseTree::Rename(r),
                    ..
                }) => {
                    self.exported
                        .insert(r.ident.to_string(), r.rename.to_string());
                }
                _ => {}
            }
        }
    }

    /// An `extern "C"` block: a type's with its members, or a function's.
    fn block(&mut self, block: &syn::ItemForeignMod) {
        let declared = block.items.iter().find_map(|i| match i {
            syn::ForeignItem::Type(t) => Some(t.ident.to_string()),
            _ => None,
        });
        for item in &block.items {
            let syn::ForeignItem::Fn(f) = item else {
                continue;
            };
            let (attrs, ident) = (&f.attrs, &f.sig.ident);
            let (mut flags, mut js_name, mut static_of) = (Vec::new(), None, None);
            for attr in attrs.iter().filter(|a| a.path().is_ident("wasm_bindgen")) {
                let _ = attr.parse_nested_meta(|meta| {
                    let key = meta.path.get_ident().map(ToString::to_string);
                    let key = key.unwrap_or_default();
                    if !meta.input.peek(syn::Token![=]) {
                        flags.push(key);
                        return Ok(());
                    }
                    match (key.as_str(), meta.value()?.parse::<syn::Expr>()?) {
                        ("js_name", syn::Expr::Lit(l)) => {
                            if let syn::Lit::Str(s) = l.lit {
                                js_name = Some(s.value());
                            }
                        }
                        ("static_method_of", e) => static_of = Some(tokens(&e)),
                        _ => {}
                    }
                    Ok(())
                });
            }
            let flag = |f: &str| flags.iter().any(|g| g == f);
            let form = match () {
                _ if flag("constructor") => Form::New,
                _ if flag("getter") => Form::Get,
                _ if flag("setter") => Form::Set,
                _ => Form::Method,
            };
            let ident = ident.to_string();
            let name = match form {
                Form::New => String::new(),
                Form::Set => js_name.unwrap_or(ident.trim_start_matches("set_").into()),
                _ => js_name.unwrap_or(ident),
            };
            let owned = flag("method") || form == Form::New;
            let owner = static_of.or(declared.clone().filter(|_| owned));
            let ty = |a: &syn::FnArg| match a {
                syn::FnArg::Typed(p) => tokens(&p.ty),
                syn::FnArg::Receiver(r) => tokens(r),
            };
            let this = usize::from(flag("method"));
            let params = f.sig.inputs.iter().skip(this).map(ty).collect();
            let result = match &f.sig.output {
                syn::ReturnType::Default => String::new(),
                syn::ReturnType::Type(_, t) => tokens(t),
            };
            self.imports.push(Binding {
                owner,
                form,
                name,
                params,
                result,
            });
        }
    }

    fn named(&self, owner: Option<&str>, form: Form, name: &str) -> Vec<&Binding> {
        let owned = |b: &Binding| {
            let declared = b.owner.as_ref();
            let exported = declared.and_then(|o| self.exported.get(o));
            declared.map(String::as_str) == owner || exported.map(String::as_str) == owner
        };
        let named = |b: &&Binding| owned(b) && b.form == form && b.name == name;
        self.imports.iter().filter(named).collect()
    }
}

/// What `rust-total` finds of the members of a text's IR in its Rust.
#[derive(Default)]
struct Looked {
    /// How many members it looked for an import of.
    members: usize,
    /// The members that have none.
    unbound: Vec<String>,
    /// The members of a `type interface` that have one.
    bound: Vec<String>,
}

/// The members of `dts`'s IR that have no import in `rust`: one with as
/// many parameters, or any at all where the member passes constants. A
/// dictionary's `new` is written in Rust. And the members of a `type
/// interface` that have one, where "no import is made for it"
/// (CONVENTIONS.md, "Type interfaces").
fn looked(dts: &str, bindings: &Bindings) -> Result<Looked, Failure> {
    let ir = lower(dts, false)?;
    let mut out = Looked::default();
    if validate(&ir).is_err() {
        return Ok(out);
    }
    let keys = Keys::new(&ir);
    for k in keys.members() {
        let m = k.member;
        let js = |c: &'_ Class| c.meta.attrs.js.rename().unwrap_or(&c.name).to_string();
        let owner = k.class().map(js);
        let owner = owner.as_deref();
        let declared = |name: &str| {
            let declares = |kind: &str| !declaring(dts, &format!("{kind} {name}")).is_empty();
            declares("class") || declares("interface")
        };
        if owner.is_some_and(|name| gaps::owner_unlooked(name, declared(name))) {
            continue;
        }
        // A getter or setter method is bound as the property it reads or
        // writes.
        let js = &m.meta.attrs.js;
        let form = match m.kind {
            MemberKind::Method(_) if js.contains(&JsEntry::Getter) => Form::Get,
            MemberKind::Method(_) if js.contains(&JsEntry::Setter) => Form::Set,
            MemberKind::Method(_) => Form::Method,
            MemberKind::Get(_) => Form::Get,
            MemberKind::Set(_) => Form::Set,
            MemberKind::New(_) => Form::New,
            MemberKind::Const(..) => continue,
        };
        let written = m.meta.attrs.js.object().is_some();
        if written {
            continue;
        }
        let name = match form {
            Form::New => "",
            _ => js_name(m),
        };
        let arity = |b: &&Binding| args(m).is_some() || b.params.len() == m.params.len();
        let named = bindings.named(owner, form, name);
        let line = || format!("{}: {}", owner.unwrap_or("the module"), member_text(m));
        if k.class().is_some_and(|c| c.type_level) {
            out.bound.extend((!named.is_empty()).then(line));
            continue;
        }
        if skips(&keys, &k) {
            continue;
        }
        out.members += 1;
        if !named.iter().any(arity) {
            out.unbound.push(line());
        }
    }
    Ok(out)
}

/// How many members of `dts`'s IR `rust-total` looks for an import of,
/// by default. The smoke test holds that it's most of them.
pub fn looked_for(dts: &str) -> usize {
    let Ok(generated) = generate(dts, false) else {
        return 0;
    };
    let Ok(file) = syn::parse_file(&generated.rust) else {
        return 0;
    };
    looked(dts, &Bindings::of(&file)).map_or(0, |looked| looked.members)
}

fn rust_total(src: &mut Source) -> Result<(), Failure> {
    let dts = dts::file(src, For::Rust);
    stage(&dts);
    dump(&dts);
    for mono in [false, true] {
        let generated = generate(&dts, mono)?;
        let input = format!("{dts}\n// {}:\n{}", config(mono), generated.rust);
        let fail = |m: String| Failure::new(m, &input);
        let file = syn::parse_file(&generated.rust)
            .map_err(|e| fail(format!("the Rust doesn't parse\n{e}")))?;
        let ir = lower(&dts, false)?;
        // `Owner.member` (form): what was skipped.
        let about = |w: &String| {
            let (at, what) = w
                .split_once("`: ")
                .or(w.split_once("` "))
                .unwrap_or(("", w));
            let name = at.rsplit(['.', ':', '`']).next().unwrap_or_default();
            (name.to_string(), what.to_string())
        };
        let own = |w: &&String| {
            let (name, what) = about(w);
            what.contains(UNCONVERTED) && skips_named(&ir, &name)
        };
        if let Some(w) = skipped(&generated.warnings).find(|w| !own(w)) {
            let (name, what) = about(w);
            let name = name.as_str();
            let lines = declaring(&dts, name).join("\n");
            return Err(fail(format!(
                "a binding is skipped\n{what}\n\n{w}\n{lines}"
            )));
        }
        let Looked { unbound, bound, .. } = looked(&dts, &Bindings::of(&file))?;
        if !bound.is_empty() {
            return Err(fail(format!(
                "a member of a `type interface` has a binding\n{}\n\n{}",
                config(mono),
                bound.join("\n")
            )));
        }
        if let Some(first) = unbound.first() {
            let form = first.split(['(', '<']).next().unwrap_or_default();
            let form: String = form.chars().filter(|c| !c.is_ascii_digit()).collect();
            let kind = form
                .split(' ')
                .filter(|w| !w.ends_with('x'))
                .collect::<Vec<_>>();
            return Err(fail(format!(
                "a member of the IR has no binding\n{} {}\n\n{}",
                config(mono),
                kind.join(" "),
                unbound.join("\n")
            )));
        }
    }
    Ok(())
}

impl Bindings {
    /// `tokens` with the alias `S` written out, as the generator
    /// declares it.
    fn unfolded(&self, tokens: &str) -> String {
        let Some(body) = self.aliases.get("S") else {
            return tokens.to_string();
        };
        let word = |w: &str| {
            if w == "S" {
                body.clone()
            } else {
                w.to_string()
            }
        };
        let words: Vec<String> = tokens.split(' ').map(word).collect();
        words.join(" ")
    }

    /// The imports of `Sib`'s member `name` of one form, as their types.
    fn readings(&self, form: Form, name: &str) -> Vec<String> {
        let reading = |b: &&Binding| {
            let params = self.unfolded(&b.params.join(" , "));
            format!("{form:?} ( {params} ) -> {}", self.unfolded(&b.result))
        };
        let named = self.named(Some("Sib"), form, name);
        let mut out: Vec<String> = named.iter().map(reading).collect();
        out.sort();
        out
    }

    /// The members of `Sib` to compare: each with an import, written out
    /// and through `S`, in one form, as (name, written out, through `S`).
    fn pairs(&self) -> Vec<(&'static str, Vec<String>, Vec<String>)> {
        let own = |r: &String| r.split(' ').any(|w| w == "S");
        let mut out = Vec::new();
        for name in ["lead", "last", "opt", "res", "prop", "maybe"] {
            for form in [Form::Method, Form::Get, Form::Set] {
                let a = self.readings(form, name);
                let b = self.readings(form, &format!("{name}_s"));
                if !a.is_empty() && !b.is_empty() && !b.iter().any(own) {
                    out.push((name, a, b));
                }
            }
        }
        out
    }
}

/// How many members of `dts` `rust-siblings` compares with the one
/// through `S`, by default. The smoke test holds that it's some.
pub fn compared(dts: &str) -> usize {
    let Ok(generated) = generate(dts, false) else {
        return 0;
    };
    let file = syn::parse_file(&generated.rust);
    file.map_or(0, |file| Bindings::of(&file).pairs().len())
}

/// The relations of `lower-siblings` that are about an alias, read off
/// the Rust: a member has the same types written out and through
/// `type S`, and `S` itself, which the generator declares, is the type
/// where it's an argument. A form one of the two has no import of is
/// `rust-total`'s to find, and where `S` is a type of its own (an enum,
/// a dictionary) the two name different types of one shape.
fn rust_siblings(src: &mut Source) -> Result<(), Failure> {
    let dts = dts::siblings(src, For::Rust);
    stage(&dts);
    dump(&dts);
    for mono in [false, true] {
        let generated = generate(&dts, mono)?;
        let input = format!("{dts}\n// {}:\n{}", config(mono), generated.rust);
        let fail = |relation: &str, detail: String| {
            Failure::new(format!("{relation}\n{}\n\n{detail}", config(mono)), &input)
        };
        let Ok(file) = syn::parse_file(&generated.rust) else {
            return Ok(());
        };
        let bindings = Bindings::of(&file);
        let relation = "a member has the same Rust types through `type S = T`";
        for (name, a, b) in bindings.pairs() {
            if a != b {
                let detail = format!(
                    "`{name}` is\n{}\nand `{name}_s` is\n{}",
                    a.join("\n"),
                    b.join("\n")
                );
                return Err(fail(relation, detail));
            }
        }
        // With `--experimental-generic-mono` an argument is its own type.
        if mono {
            continue;
        }
        let relation = "`type S = T` is declared as `T` is as a type argument";
        let later = bindings.named(Some("Sib"), Form::Method, "later");
        let argument = later.iter().find_map(|b| {
            let inner = b.result.strip_prefix("Promise < ")?;
            Some(inner.strip_suffix(" >")?.trim_end_matches(" ,"))
        });
        if let (Some(alias), Some(argument)) = (bindings.aliases.get("S"), argument) {
            if alias != argument {
                let detail =
                    format!("`S` is `{alias}`, and `later` gives a `Promise` of `{argument}`");
                return Err(fail(relation, detail));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text whose predicate names the map its function keys.
    const NAMED: &str = "interface E { type: string }
interface M { a: E; b: E }
declare function k<K extends keyof M>(k: K): void;
declare function f(x: unknown): x is M;
";

    /// What `NAMED` would lower to were the predicate not read:
    /// `M` as what keys it reaches it, a map alone.
    const REDUCED: &str = "ir 1;

interface E {
  @js(object = { type = type })
  new(type: str);
  get type(): str;
  set type(value: str);
}

type interface M {
  get a(): E;
  get b(): E;
}

k<K in keyof M>(k: K) throws;
f(x: Any): bool throws;
";

    /// `reduced` finds a map the text names where the IR states less
    /// that is a `type interface` of it, once, and none in the IR the
    /// producer lowers the text to.
    #[test]
    fn a_reduced_map_is_found() {
        let whole = ["M".to_string(), "M".to_string()];
        let ir = text::parse(REDUCED).unwrap();
        assert!(validate(&ir).is_ok());
        let found: Vec<String> = reduced(&ir, &whole).into_iter().map(|(_, e)| e).collect();
        assert_eq!(found, ["`M` is a `type interface`"]);
        // A map the text doesn't name so is one alone.
        assert_eq!(reduced(&ir, &["E".to_string()]), []);
        assert_eq!(reduced(&ir, &[]), []);
        let lowered = lower(NAMED, false).unwrap();
        assert_eq!(reduced(&lowered, &whole), []);
    }
}
