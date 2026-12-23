//! Every oracle holds over a fixed range of seeds, so a regression in a
//! stage, or in a generator, fails here with the seed that replays it:
//! `cargo run -p ts-gen-fuzz -- <oracle> --seed <n>`. `FUZZ_SEEDS` widens
//! the range.

use ts_gen_abi::text;
use ts_gen_abi::validate::validate;
use ts_gen_fuzz::gen::mutate::{each_member, MUTATIONS};
use ts_gen_fuzz::gen::{data, syntax, valid};
use ts_gen_fuzz::oracle::downstream::{generate, Outcome};
use ts_gen_fuzz::oracle::runtime;
use ts_gen_fuzz::oracle::text::{corpus_files, reads_back};
use ts_gen_fuzz::{run_seed, seed_bytes, Source, ORACLES};

fn seeds() -> u64 {
    std::env::var("FUZZ_SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5000)
}

#[test]
fn oracles_hold() {
    for o in ORACLES {
        for seed in 0..seeds() / o.cost {
            if let Err(f) = run_seed(o, seed, true) {
                panic!("{} --seed {seed}\n{}\n\n{}", o.name, f.message, f.input);
            }
        }
    }
}

#[test]
fn corpus_reads_back() {
    let files = corpus_files();
    assert!(files.len() > 20, "the corpus moved: {} files", files.len());
    for path in files {
        let src = std::fs::read_to_string(&path).unwrap();
        let ir = text::parse(&src).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        if let Err(f) = reads_back(&ir, "the IR") {
            panic!("{}: {}", path.display(), f.message);
        }
    }
}

/// Each construct's name in the model's debug rendering.
const CONSTRUCTS: &[&str] = &[
    "Namespace",
    "Class",
    "Enum",
    "Module",
    "Member",
    "Alias",
    "Assoc",
    "Interface",
    "ExportName",
    "Method",
    "Get",
    "Set",
    "New",
    "Const",
    "Float",
    "Subtype",
    "In",
    "KeyOf",
    "Int",
    "Alias",
    "Lexical",
    "Root",
    "Unit",
    "Never",
    "Scalar",
    "Str",
    "Any",
    "ScalarBox",
    "StrBox",
    "BigInt",
    "BigIntBox",
    "Buffer",
    "UnitBox",
    "Vec",
    "VecBox",
    "Array",
    "ArrBox",
    "Tuple",
    "TupleBox",
    "Future",
    "Fn",
    "View",
    "Nullable",
    "Named",
    "Lit",
    "Index",
    "Literal",
    "InstancePred",
    "There",
    "Kind",
    "Number",
    "Name",
    "Object",
    "Delete",
    "Symbol",
    "This",
    "Args",
    "Super",
    "Let",
    "Cancel",
    "Undefined",
    "Spread",
    "Fill",
    "Ref",
    "Bool",
    "Null",
    "Deprecated",
];

/// The constructs of `CONSTRUCTS` that `generate` never writes.
fn never_generated(generate: fn(&mut Source) -> ts_gen_abi::ir::Ir) -> Vec<&'static str> {
    let mut seen = String::new();
    for seed in 0..2000 {
        let bytes = seed_bytes(seed);
        seen.push_str(&format!("{:?}", generate(&mut Source::new(&bytes))));
    }
    let words: std::collections::HashSet<&str> =
        seen.split(|c: char| !c.is_alphanumeric()).collect();
    let missing = CONSTRUCTS.iter().filter(|c| !words.contains(**c));
    missing.copied().collect()
}

/// The generator reaches every construct of the model, so no production of
/// the grammar goes unchecked.
#[test]
fn syntax_covers_the_model() {
    assert_eq!(never_generated(syntax::ir), [""; 0]);
}

/// What the valid generator doesn't build yet, so the stages past
/// validation aren't fuzzed on it: associated types (§13), `@js(this)`,
/// which isn't supported, and the templates past a permutation and a path
/// through a parameter (§7). The one fill it builds is `@js(object)`'s,
/// of no field.
const NOT_BUILT_VALID: &[&str] = &["Assoc", "This", "Super", "Let", "Cancel"];

#[test]
fn valid_covers_the_model() {
    assert_eq!(never_generated(valid::ir), NOT_BUILT_VALID);
}

/// A unit arm's literal is of each kind (§8), and one enum has literals
/// of more than one.
#[test]
fn unit_arms_have_literals_of_each_kind() {
    use ts_gen_abi::ir::{Decl, JsEntries, Literal};
    fn enums<'a>(items: &'a [Decl], out: &mut Vec<&'a ts_gen_abi::ir::Enum>) {
        for d in items {
            match d {
                Decl::Enum(e) => out.push(e),
                Decl::Namespace(n) => enums(&n.items, out),
                Decl::Module(m) => enums(&m.items, out),
                _ => {}
            }
        }
    }
    let (mut kinds, mut mixed) = ([false; 3], false);
    for seed in 0..200 {
        let bytes = seed_bytes(seed);
        let ir = valid::ir(&mut Source::new(&bytes));
        let mut found = Vec::new();
        enums(&ir.items, &mut found);
        for e in found {
            let mut of = [false; 3];
            for a in &e.arms {
                match a.meta.attrs.js.literal() {
                    Some(Literal::Str(_)) => of[0] = true,
                    Some(Literal::Int(_)) => of[1] = true,
                    Some(Literal::Bool(_)) => of[2] = true,
                    _ => {}
                }
            }
            mixed |= of.iter().filter(|k| **k).count() > 1;
            for (kind, has) in kinds.iter_mut().zip(of) {
                *kind |= has;
            }
        }
    }
    assert_eq!((kinds, mixed), ([true; 3], true));
}

/// A valid IR's element access (§6) is a read, a write and a delete, each
/// of an instance and of a class's value, and its key a string, an index,
/// and each of them as two overloads.
#[test]
fn elements_are_accessed_each_way() {
    use std::collections::HashSet;
    let (mut ways, mut keys, mut overloaded) = (HashSet::new(), HashSet::new(), false);
    for seed in 0..2000 {
        let bytes = seed_bytes(seed);
        let mut ir = valid::ir(&mut Source::new(&bytes));
        let mut names = HashSet::new();
        each_member(&mut ir, &mut |m, _, _| {
            if let Some(access) = m.indexing() {
                ways.insert((access, m.is_static));
                keys.insert(m.params[0].ty.clone());
                overloaded |= !names.insert(m.kind.name().map(str::to_string));
            }
        });
    }
    let reached = (ways.len(), keys.len(), overloaded);
    assert_eq!(reached, (6, 2, true), "{ways:?}, by {keys:?}");
}

/// A class implements interfaces (§4): at type arguments, one that
/// extends another, one whose members it declares, which an exported class
/// does too, and one with a property the class has from the class above it.
#[test]
fn classes_implement_interfaces() {
    use ts_gen_abi::ir::{Class, Decl};
    fn classes<'a>(items: &'a [Decl], out: &mut Vec<&'a Class>) {
        for d in items {
            match d {
                Decl::Class(c) => out.push(c),
                Decl::Namespace(n) => classes(&n.items, out),
                Decl::Module(m) => classes(&m.items, out),
                _ => {}
            }
        }
    }
    let mut reached = [false; 5];
    for seed in 0..2000 {
        let bytes = seed_bytes(seed);
        let ir = valid::ir(&mut Source::new(&bytes));
        let mut found = Vec::new();
        classes(&ir.items, &mut found);
        // Each declaration has a name of its own, and each member too.
        let named = |r: &ts_gen_abi::ir::TypeRef| {
            let name = r.path.segments.last();
            *found.iter().find(|c| Some(&c.name) == name).unwrap()
        };
        let has = |c: &Class, m| c.members.iter().any(|own| own.kind == m);
        for c in &found {
            for i in &c.implements {
                let interface = named(i);
                let instance = interface.members.iter().filter(|m| !m.is_static);
                let (declared, inherited): (Vec<_>, Vec<_>) =
                    instance.partition(|m| has(c, m.kind.clone()));
                let above = c.extends.first().map(named);
                let reaches = [
                    !i.args.is_empty(),
                    !interface.extends.is_empty(),
                    !declared.is_empty(),
                    c.export && !declared.is_empty(),
                    above.is_some_and(|p| inherited.iter().any(|m| has(p, m.kind.clone()))),
                ];
                for (reached, reaches) in reached.iter_mut().zip(reaches) {
                    *reached |= reaches;
                }
            }
        }
    }
    assert_eq!(reached, [true; 5]);
}

/// A constant is of each number scalar at each edge of what it holds
/// (§6), and of each place one is declared in: nothing exported, which
/// holds none. It states a feature and a deprecation as any member does.
#[test]
fn constants_reach_every_edge() {
    use std::collections::BTreeSet;
    use ts_gen_abi::ir::{ClassKind, Decl, Member, MemberKind, Type};
    type Found = Vec<(String, Member)>;
    fn put(at: String, members: &[Member], out: &mut Found) {
        let constant = |m: &&Member| matches!(m.kind, MemberKind::Const(..));
        let constants = members.iter().filter(constant);
        out.extend(constants.map(|m| (at.clone(), m.clone())));
    }
    fn constants(items: &[Decl], at: &str, out: &mut Found) {
        for d in items {
            match d {
                Decl::Namespace(n) if n.export => constants(&n.items, "an exported namespace", out),
                Decl::Namespace(n) => constants(&n.items, "a namespace", out),
                Decl::Module(m) => constants(&m.items, "a module", out),
                Decl::Class(c) if c.export => put("an exported class".into(), &c.members, out),
                Decl::Class(c) if c.kind == ClassKind::Interface => {
                    put(format!("an interface of {at}"), &c.members, out)
                }
                Decl::Class(c) => put(format!("a class of {at}"), &c.members, out),
                Decl::Enum(e) => put(format!("an enum of {at}"), &e.members, out),
                Decl::Member(m) => put(at.to_string(), std::slice::from_ref(m), out),
                Decl::Alias(_) => {}
            }
        }
    }
    let (mut places, mut values) = (BTreeSet::new(), BTreeSet::new());
    let mut stated = BTreeSet::new();
    for seed in 0..2000 {
        let bytes = seed_bytes(seed);
        let ir = valid::ir(&mut Source::new(&bytes));
        let mut found = Vec::new();
        constants(&ir.items, "the top level", &mut found);
        for (at, m) in found {
            places.insert(at);
            let attrs = &m.meta.attrs;
            stated.extend(attrs.feature.first().map(|_| "a feature"));
            stated.extend(attrs.deprecated.as_ref().map(|d| match d.note {
                Some(_) => "a deprecation with a note",
                None => "a deprecation",
            }));
            if let (MemberKind::Const(_, value), Type::Scalar(s)) = (&m.kind, &m.result) {
                values.insert((s.name(), text::print_literal(value)));
            }
        }
    }
    let unreached: Vec<(&str, String)> = valid::NUMBERS
        .into_iter()
        .flat_map(|s| valid::edges(s).into_iter().map(move |n| (s, n)))
        .map(|(s, n)| (s.name(), text::print_literal(&n)))
        .filter(|edge| !values.contains(edge))
        .collect();
    assert_eq!(unreached, []);
    let stated: Vec<&str> = stated.into_iter().collect();
    assert_eq!(
        stated,
        ["a deprecation", "a deprecation with a note", "a feature"]
    );
    let places: Vec<&str> = places.iter().map(String::as_str).collect();
    assert_eq!(
        places,
        [
            "a class of a module",
            "a class of a namespace",
            "a class of the top level",
            "a module",
            "a namespace",
            "an enum of a module",
            "an enum of a namespace",
            "an enum of the top level",
            "an interface of a namespace",
            "an interface of the top level",
            "the top level",
        ]
    );
}

/// Each mutation finds a site in some valid IR, and the validator rejects
/// what it leaves, for the mutation's rule.
#[test]
fn every_mutation_applies() {
    for m in MUTATIONS {
        let rejected = (0..2000).any(|seed| {
            let bytes = seed_bytes(seed);
            let mut src = Source::new(&bytes);
            let mut ir = valid::ir(&mut src);
            (m.apply)(&mut ir, &mut src)
                && validate(&ir).is_err_and(|es| es.iter().any(|e| e.message.contains(m.rule)))
        });
        assert!(rejected, "{} never applies", m.name);
    }
}

/// Most valid IRs get a bridge, so `bridge-total` checks the generator
/// and not its refusals.
#[test]
fn bridges_generate() {
    let mut tally = std::collections::BTreeMap::new();
    for seed in 0..1000 {
        let bytes = seed_bytes(seed);
        let outcome = match generate(&mut Source::new(&bytes)) {
            Ok(Outcome::Unsupported(m)) => {
                let digits = |c: char| c.is_ascii_digit();
                format!("unsupported: {}", m.replace(digits, ""))
            }
            Ok(o) => format!("{o:?}"),
            Err(f) => panic!("bridge-total --seed {seed}\n{}", f.message),
        };
        *tally.entry(outcome).or_insert(0) += 1;
    }
    assert!(tally["Generated"] > 700, "{tally:#?}");
}

/// Most echo IRs run, under most of their profiles, so `runtime-echo`
/// checks values and not what a profile doesn't carry, and some of them
/// through element access.
#[test]
fn values_echo() {
    let (mut ran, mut profiles, mut elements) = (0, 0, 0);
    for seed in 0..200 {
        let bytes = seed_bytes(seed);
        match runtime::run(&mut Source::new(&bytes)) {
            Ok(runtime::Outcome::Ran(n)) => {
                ran += 1;
                profiles += n;
                let case = data::echo(&mut Source::new(&bytes));
                elements += usize::from(case.at.is_some());
            }
            Ok(runtime::Outcome::Skipped) => {}
            Ok(runtime::Outcome::NoNode) => return,
            Err(f) => panic!("runtime-echo --seed {seed}\n{}", f.message),
        }
    }
    assert!(
        ran > 180 && profiles > 500 && elements > 30,
        "{ran} ran, {elements} through element access, under {profiles} profiles"
    );
}

/// The layouts `gen::valid` reaches: each kind of one, a host value by
/// what it is, in each position a layout stands in.
mod reach {
    use std::collections::BTreeSet;

    use ts_gen_abi::ir::Type;
    use ts_gen_abi::key::{Keys, Role};
    use ts_gen_abi::layout::{EnumLayout, Host, Kind, Layouts, Pos, Repr};
    use ts_gen_abi::resolve::TypeDecl;
    use ts_gen_abi::{enums, union};
    use ts_gen_fuzz::gen::{profile, valid};
    use ts_gen_fuzz::{gaps, lang, seed_bytes, Source};

    type Cell = (&'static str, &'static str);

    const KINDS: [&str; 19] = [
        "Unit",
        "Lit",
        "Never",
        "Scalar",
        "NullScalar",
        "Str",
        "Vec",
        "Array",
        "Tuple",
        "Enum",
        "Host::Class",
        "Host::Any",
        "Host::Box",
        "Host::Future",
        "Handle",
        "Fn",
        "Erased",
        "View",
        "Rec",
    ];

    const POSITIONS: [&str; 10] = [
        "import parameter",
        "import result",
        "export parameter",
        "export result",
        "arm payload",
        "array element",
        "tuple field",
        "future value",
        "callback parameter",
        "callback result",
    ];

    /// The cells no valid IR has: `arr<unit>` is invalid, a literal type
    /// is a key's and an arm names no key (§13), `never` is a result or a
    /// future's value and a view an import's parameter (§3), and a
    /// member's own type is laid out from its alias's start, so a
    /// back-edge only stands inside one.
    const NEVER_STANDS: &[Cell] = &[
        ("Unit", "array element"),
        ("Lit", "arm payload"),
        ("Never", "import parameter"),
        ("Never", "export parameter"),
        ("Never", "arm payload"),
        ("Never", "array element"),
        ("Never", "tuple field"),
        ("Never", "callback parameter"),
        ("View", "import result"),
        ("View", "export parameter"),
        ("View", "export result"),
        ("View", "arm payload"),
        ("View", "array element"),
        ("View", "tuple field"),
        ("View", "future value"),
        ("View", "callback parameter"),
        ("View", "callback result"),
        ("Rec", "import parameter"),
        ("Rec", "import result"),
        ("Rec", "export parameter"),
        ("Rec", "export result"),
    ];

    fn kind(k: &Kind) -> &'static str {
        match k {
            Kind::Unit => "Unit",
            Kind::Lit(_) => "Lit",
            Kind::Never => "Never",
            Kind::Scalar(_) => "Scalar",
            Kind::NullScalar(..) => "NullScalar",
            Kind::Str { .. } => "Str",
            Kind::Vec { .. } => "Vec",
            Kind::Array { .. } => "Array",
            Kind::Tuple { .. } => "Tuple",
            Kind::Enum { .. } => "Enum",
            Kind::Host { of, .. } => match of {
                Host::Class { .. } => "Host::Class",
                Host::Any => "Host::Any",
                Host::Box(_) => "Host::Box",
                Host::Future { .. } => "Host::Future",
            },
            Kind::Handle { .. } => "Handle",
            Kind::Fn { .. } => "Fn",
            Kind::Erased { .. } => "Erased",
            Kind::View { .. } => "View",
            Kind::Rec { .. } => "Rec",
        }
    }

    fn arms(e: &EnumLayout, depth: usize, out: &mut BTreeSet<Cell>) {
        for r in e.arms.iter().flat_map(|a| &a.payload) {
            walk(r, "arm payload", depth, out);
        }
    }

    /// `r` at `at`, and what it holds, each where it stands. A back-edge
    /// is where the walk of a recursive alias ends.
    fn walk(r: &Repr, at: &'static str, depth: usize, out: &mut BTreeSet<Cell>) {
        out.insert((kind(&r.kind), at));
        inside(r, depth, out);
    }

    fn inside(r: &Repr, depth: usize, out: &mut BTreeSet<Cell>) {
        let Some(depth) = depth.checked_sub(1) else {
            return;
        };
        match &r.kind {
            Kind::Array { elem, .. } => walk(elem, "array element", depth, out),
            Kind::Tuple { elems, .. } => {
                for e in elems {
                    walk(e, "tuple field", depth, out);
                }
            }
            Kind::Enum { layout, .. } => arms(layout, depth, out),
            // A box stands where its value would, so only what the value
            // holds has a position of its own.
            Kind::Host {
                of: Host::Box(value),
                ..
            } => inside(value, depth, out),
            Kind::Host {
                of: Host::Future { value, error },
                ..
            } => {
                walk(value, "future value", depth, out);
                arms(error, depth, out);
            }
            Kind::Fn { sig, .. } => {
                for p in &sig.params {
                    walk(p, "callback parameter", depth, out);
                }
                walk(&sig.result, "callback result", depth, out);
                if let Some(e) = &sig.throws {
                    arms(e, depth, out);
                }
            }
            _ => {}
        }
    }

    fn reached() -> BTreeSet<Cell> {
        let mut out = BTreeSet::new();
        for seed in 0..2000 {
            let bytes = seed_bytes(seed);
            let mut src = Source::new(&bytes);
            let ir = valid::ir(&mut src);
            let profile = profile::profile(&mut src);
            let keys = Keys::new(&ir);
            let l = Layouts::new(&ir, &profile);
            for k in keys.members() {
                let (param, result) = match k.role {
                    Role::Import(_) => ("import parameter", "import result"),
                    _ => ("export parameter", "export result"),
                };
                // A literal type has a layout in a mono variant only (§13).
                let variants = lang::keyed_variants(&keys, &k);
                let variants = variants.iter().map(|(_, targs)| l.member(&k, targs));
                for sig in variants.chain([l.member(&k, &[])]).flatten() {
                    for p in sig.params.iter().chain(&sig.results) {
                        match p.role {
                            Pos::Param(_) => walk(&p.repr, param, 6, &mut out),
                            Pos::Result => walk(&p.repr, result, 6, &mut out),
                            _ => {}
                        }
                    }
                    // A `unit` result has no position.
                    if sig.results.is_empty() {
                        out.insert(("Unit", result));
                    }
                    if let Some(e) = &sig.throws {
                        arms(e, 6, &mut out);
                    }
                }
            }
        }
        out
    }

    /// The generator's layouts reach every kind in every position it can
    /// stand in, but for `gaps::not_reached`, so a stage past the layout
    /// meets each.
    #[test]
    fn layouts_reach_every_position() {
        let reached = reached();
        let cells = KINDS
            .iter()
            .flat_map(|k| POSITIONS.iter().map(move |p| (*k, *p)));
        let missing: Vec<Cell> = cells
            .filter(|c| !reached.contains(c) && !NEVER_STANDS.contains(c))
            .collect();
        assert_eq!(missing, gaps::not_reached());
        let stood: Vec<&Cell> = NEVER_STANDS
            .iter()
            .filter(|c| reached.contains(c))
            .collect();
        assert_eq!(stood, [&("", ""); 0]);
    }

    /// How an import's parameter takes a payload enum (§7): expanded,
    /// or whole where two arms derive one variant or none holds a value,
    /// an enum whose arms the bridge tells apart (§8) or one with two
    /// arms of one test, under each empty.
    const TAKEN: [&str; 16] = [
        "whole, apart",
        "whole, apart?",
        "whole, apart!",
        "whole, apart?!",
        "whole, of one test",
        "whole, of one test?",
        "whole, of one test!",
        "whole, of one test?!",
        "expanded, apart",
        "expanded, apart?",
        "expanded, apart!",
        "expanded, apart?!",
        "expanded, of one test",
        "expanded, of one test?",
        "expanded, of one test!",
        "expanded, of one test?!",
    ];

    /// What an arm of an expanded parameter's enum is, each of which
    /// derives a variant key (§7).
    const ARMS: [&str; 7] = [
        "a base's",
        "a `@fallback`",
        "of several payloads",
        "of an alias",
        "of a nested enum",
        "of a class",
        "of an empty",
    ];

    fn enum_parameters() -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for seed in 0..4000 {
            let bytes = seed_bytes(seed);
            let ir = valid::ir(&mut Source::new(&bytes));
            let keys = Keys::new(&ir);
            let symbols = &keys.symbols;
            for k in keys.members() {
                let params = k.member.params.iter();
                for p in params.filter(|_| matches!(k.role, Role::Import(_))) {
                    let path = union::enum_path(&p.ty);
                    let Some(e) = path.and_then(|path| enums::resolve(symbols, path, &k.cx)) else {
                        continue;
                    };
                    let flat = enums::flatten(symbols, e).expect("a valid enum");
                    if flat.shape != enums::Shape::Payload {
                        continue;
                    }
                    let expands = union::expands(&keys, &p.ty, &k.cx);
                    let reading = if expands { "expanded" } else { "whole" };
                    let told = match union::indistinct(symbols, &flat).is_empty() {
                        true => "apart",
                        false => "of one test",
                    };
                    let empties = match &p.ty {
                        Type::Nullable(t, true) if matches!(**t, Type::Nullable(..)) => "?!",
                        Type::Nullable(_, true) => "!",
                        Type::Nullable(..) => "?",
                        _ => "",
                    };
                    out.insert(format!("{reading}, {told}{empties}"));
                    for a in flat.arms.iter().filter(|_| expands) {
                        let cx = a.owner.loc.as_ref().map(|l| l.context());
                        let cx = cx.unwrap_or_default();
                        let what = match a.arm.payload.as_slice() {
                            [] => continue,
                            _ if a.is_fallback() => "a `@fallback`",
                            [Type::Nullable(..)] => "of an empty",
                            [Type::Named(r)] => match symbols.resolve_decl(&r.path, &cx) {
                                Some((_, TypeDecl::Alias(_))) => "of an alias",
                                Some((_, TypeDecl::Enum(_))) => "of a nested enum",
                                _ => "of a class",
                            },
                            [_] => continue,
                            _ => "of several payloads",
                        };
                        out.insert(what.to_string());
                        if a.owner.decl.name != flat.this.decl.name {
                            out.insert("a base's".to_string());
                        }
                    }
                }
            }
        }
        out
    }

    /// The generator's imports take a payload enum each way §7 has one
    /// taken, so a stage past validation meets an expanded enum the
    /// bridge can't tell the arms of, and a whole one it can.
    #[test]
    fn enum_parameters_reach_each_reading() {
        let reached = enum_parameters();
        let wanted = TAKEN.iter().chain(&ARMS);
        let missing: Vec<&&str> = wanted.filter(|w| !reached.contains(**w)).collect();
        assert_eq!(missing, [&""; 0]);
    }
}

/// `gen::dts` and the oracles over it check what they say they do.
mod front {
    use ts_gen_fuzz::gen::dts::{self, For};
    use ts_gen_fuzz::oracle::front::{compared, looked_for};
    use ts_gen_fuzz::oracle::gates::gated;
    use ts_gen_fuzz::{seed_bytes, Source};

    /// What marks each shape `gen::dts` writes, in a text.
    const SHAPES: &[&str] = &[
        "declare class ",
        "interface ",
        "declare function ",
        "declare namespace ",
        "declare var ",
        "declare let ",
        "declare const ",
        "type T",
        "<X> = ",
        "<T> {",
        "<U>(",
        "readonly ",
        "static ",
        "constructor(",
        "get p",
        "set p",
        "x?: ",
        "x?(",
        "?: ",
        "...rest: ",
        " | null",
        " | undefined",
        " | null | undefined",
        "null | ",
        ": any",
        ": unknown",
        ": void",
        ": never",
        ": null;",
        ": undefined;",
        "\"a\" | \"b\"",
        "[]",
        ": [",
        "Array<",
        "Promise<",
        "Record<string, ",
        "Map<string, ",
        ") => ",
        "Holder<",
        "NonNullable<",
        "Exclude<",
        "Partial<",
        "[\"",
        "/** @tw-nullish */",
        "): Promise<",
        "/** @throws {never} */",
        " * @throws {",
        "{TypeError}",
        "{Error}",
        "{@link Fault}",
        "{Missing}",
        "{never | RangeError}",
        "{string} a message",
        "@throws when it fails",
        "declare class Fault extends Error {}",
        "*/ constructor(",
        "*/ get p",
        "static readonly k",
        "declare const k",
        "  const k",
        "  prototype: I",
        "declare var O",
        "/** @tw-abi ",
        ": 0x8000;",
        ": 1e21;",
    ];

    fn texts(target: For, write: fn(&mut Source, For) -> String) -> Vec<String> {
        let text = |seed| write(&mut Source::new(&seed_bytes(seed)), target);
        (0..2000).map(text).collect()
    }

    /// The generator writes every shape it's about, for each stage, so a
    /// step around a gap doesn't leave a whole shape unchecked.
    #[test]
    fn dts_covers_its_shapes() {
        let unwritten = |target| {
            let texts = texts(target, dts::file);
            let written = |shape: &&&str| !texts.iter().any(|t| t.contains(**shape));
            let unwritten: Vec<&str> = SHAPES.iter().filter(written).copied().collect();
            unwritten
        };
        assert_eq!(unwritten(For::Ir { strict: false }), [""; 0]);
        assert_eq!(unwritten(For::Rust), [""; 0]);
    }

    /// Most sibling members are written, for each stage: a gap leaves
    /// out the members it's about, and not the rest.
    #[test]
    fn siblings_are_written() {
        let (default, strict) = (For::Ir { strict: false }, For::Ir { strict: true });
        for target in [default, strict, For::Rust] {
            let texts = texts(target, dts::siblings);
            let members = [
                "lead_s(",
                "res_g(",
                "later(",
                "nn(",
                "nul(",
                "later_tx_te(",
                "later_tn_s(",
            ];
            for member in members {
                let written = texts.iter().filter(|t| t.contains(member)).count();
                let most = written > texts.len() / 3;
                assert!(most, "`{member}` is in {written} texts");
            }
        }
    }

    /// A side file has the tags its text is without, and no other.
    #[test]
    fn side_files_take_the_tags() {
        let mut taken = 0;
        for seed in 0..200 {
            let bytes = seed_bytes(seed);
            let sided = dts::sided(&mut Source::new(&bytes), For::Ir { strict: false });
            let tags = |text: &str| text.matches("@throws").count();
            assert_eq!(tags(&sided.plain), 0, "seed {seed}");
            assert_eq!(tags(&sided.inline), tags(&sided.side), "seed {seed}");
            taken += usize::from(tags(&sided.side) > 0);
        }
        assert!(taken > 100, "{taken} side files have a tag");
    }

    /// `rust-total` looks for an import of most members, and
    /// `rust-siblings` has two imports to compare in most texts.
    #[test]
    fn rust_is_compared() {
        let (mut looked, mut pairs) = (0, 0);
        for seed in 0..40 {
            let bytes = seed_bytes(seed);
            looked += looked_for(&dts::file(&mut Source::new(&bytes), For::Rust));
            pairs += compared(&dts::siblings(&mut Source::new(&bytes), For::Rust));
        }
        assert!(looked > 200, "`rust-total` looked for {looked} members");
        assert!(pairs > 100, "`rust-siblings` compared {pairs} members");
    }

    /// Where `dts::featured` states a feature, what it has a declaration
    /// extend, and the bytes it has a member return.
    const FEATURED: &[&str] = &[
        "*/ declare class A ",
        "*/ declare class B ",
        "*/ interface D ",
        "*/ declare class C",
        "*/ interface I",
        "*/ declare namespace N",
        "*/ type T",
        "*/ class C",
        " * @tw-feature kv\n * @tw-feature ",
        " * @throws {TypeError}\n * @tw-feature ",
        "@tw-feature r2 */ declare function f",
        "@tw-feature r2 */ declare var v",
        "@tw-feature r2 */ m",
        "@tw-feature r2 */ static m",
        "@tw-feature r2 */ readonly p",
        "@tw-feature r2 */ constructor(",
        "@tw-feature r2 */ get p",
        "@tw-feature r2 */ static readonly k",
        "@tw-feature r2 */ readonly k",
        "@tw-feature r2 */ declare const k",
        "@tw-feature r2 */ const k",
        "*/ declare var O",
        "/** @deprecated */ static readonly k",
        "/** @deprecated Use another. */ declare const k",
        " * @tw-abi u8\n * @deprecated\n * @tw-feature ",
        "@tw-feature web-socket",
        "@tw-feature v1.2",
        "@tw-feature x+y",
        "@tw-feature _z",
        "@tw-feature 9p",
        "@tw-feature été",
        "): ArrayBuffer | ArrayBufferView;",
        " extends A {",
        " extends C",
        " extends I",
        " extends N",
    ];

    /// `rust-gates` has gates to read: `dts::featured` states a feature
    /// in each place it can, most of its texts state one, and their Rust
    /// is gated.
    #[test]
    fn gates_are_read() {
        let texts = texts(For::Rust, dts::featured);
        let written = |shape: &&&str| !texts.iter().any(|t| t.contains(**shape));
        let unwritten: Vec<&str> = FEATURED.iter().filter(written).copied().collect();
        assert_eq!(unwritten, [""; 0]);
        let (mut gates, mut stating, mut features) = (0, 0, 0);
        for text in &texts[..40] {
            let (gated, stated) = gated(text);
            gates += gated;
            stating += usize::from(stated > 0);
            features += stated;
        }
        assert!(stating > 25, "{stating} texts of 40 state a feature");
        assert!(features > 50, "the texts state {features} features");
        assert!(gates > 150, "the texts have {gates} gates");
    }
}
