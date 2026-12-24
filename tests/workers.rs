//! `workers/workers.tw` is `@cloudflare/workers-types`' `index.d.ts`
//! lowered against std, as a fixture of `tests/fixtures/` is,
//! `workers/workers.d.ts` its fixture, `workers/features.d.ts` the side
//! file that states the feature of each API and `workers/throws.d.ts` the
//! one that states what never throws. The IR is checked in, headed by how
//! many declarations each feature has, by what the file declares under
//! none and by how many signatures never throw. To regenerate it:
//!
//! ```sh
//! BLESS=1 cargo test --test workers
//! ```

use std::collections::BTreeMap;

use ts_gen::context::GlobalContext;
use ts_gen::ir::{Member, Module, ModuleContext, Throws, TypeKind};
use ts_gen_abi::ir::{Decl, Ir};

mod common;
use common::root;

const TAG: &str = "@tw-feature";

fn name(kind: &TypeKind) -> &str {
    match kind {
        TypeKind::Class(c) => &c.name,
        TypeKind::Interface(i) => &i.name,
        TypeKind::DiscriminatedUnion(d) => &d.name,
        TypeKind::TypeAlias(a) => &a.name,
        TypeKind::StringEnum(e) => &e.name,
        TypeKind::NumericEnum(e) => &e.name,
        TypeKind::TsEnum(e) => &e.name,
        TypeKind::Function(f) => &f.js_name,
        TypeKind::Variable(v) => &v.js_name,
        TypeKind::Namespace(n) => &n.name,
    }
}

/// The globals and the modules the file declares that the side file
/// states no feature of, each once and in the file's order.
fn unfeatured(module: &Module, gctx: &GlobalContext) -> Vec<String> {
    let tagged = |doc: &Option<String>| doc.as_deref().is_some_and(|d| d.contains(TAG));
    let mut names: Vec<String> = Vec::new();
    for &id in &module.types {
        let decl = gctx.get_type(id);
        let derived = gctx.hoisted_type_ids.contains(&id) || gctx.evaluated_type_ids.contains(&id);
        let name = name(&decl.kind).to_string();
        if decl.module_context == ModuleContext::Global
            && !derived
            && !tagged(&decl.doc)
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    for specifier in gctx.scopes.module_specifiers() {
        if !gctx.scopes.module_docs(specifier).iter().any(tagged) {
            names.push(format!("{specifier:?}"));
        }
    }
    names
}

/// How many signatures of a method, a function or a constructor the side
/// file states never to throw.
fn infallible(module: &Module, gctx: &GlobalContext) -> usize {
    let never = |throws: &Throws| usize::from(*throws == Throws::Never);
    let member = |m: &Member| match m {
        Member::Method(m) => never(&m.throws),
        Member::StaticMethod(m) => never(&m.throws),
        Member::Constructor(c) => never(&c.throws),
        _ => 0,
    };
    let of = |&id: &_| match &gctx.get_type(id).kind {
        TypeKind::Class(c) => c.members.iter().map(member).sum(),
        TypeKind::Interface(i) => i.members.iter().map(member).sum(),
        TypeKind::Function(f) => {
            never(&f.throws) + f.overloads.iter().map(|o| never(&o.throws)).sum::<usize>()
        }
        _ => 0,
    };
    module.types.iter().map(of).sum()
}

/// How many top-level declarations of `ir` state each feature, those the
/// producer makes up of a featured one among them.
fn featured(ir: &Ir) -> BTreeMap<&str, usize> {
    let mut counts = BTreeMap::new();
    for decl in &ir.items {
        let meta = match decl {
            Decl::Namespace(n) => &n.meta,
            Decl::Module(m) => &m.meta,
            Decl::Class(c) => &c.meta,
            Decl::Enum(e) => &e.meta,
            Decl::Alias(a) => &a.meta,
            Decl::Member(m) => &m.meta,
        };
        for feature in &meta.attrs.feature {
            *counts.entry(feature.as_str()).or_default() += 1;
        }
    }
    counts
}

/// `words` as comment lines of at most 100 columns.
fn wrapped(words: &[String]) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in words {
        match lines.last_mut() {
            Some(line) if line.len() + word.len() < 96 => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(format!("  {word}")),
        }
    }
    lines
}

#[test]
fn workers_ir_is_current() {
    let parsed = common::parse(&root().join("workers/workers.d.ts"), false).unwrap();
    let none = unfeatured(&parsed.module, &parsed.gctx);
    let infallible = infallible(&parsed.module, &parsed.gctx);
    let mut notes = vec![
        "@cloudflare/workers-types' index.d.ts, with workers/workers-types.patch applied, as \
         tests/workers.rs lowers it."
            .to_string(),
        "The features workers/features.d.ts states, with how many declarations are under each, \
         those made up of one too:"
            .to_string(),
    ];
    let text = parsed
        .lower(true, |ir| {
            let counts = featured(ir);
            notes.extend(counts.iter().map(|(f, n)| format!("{n:>6}  {f}")));
            Ok(())
        })
        .unwrap_or_else(|e| panic!("{}", e.lines().take(12).collect::<Vec<_>>().join("\n")));
    let declared = none.len();
    notes.push(format!(
        "The {declared} globals and modules the file declares under no feature:"
    ));
    notes.extend(wrapped(&none));
    notes.push(format!(
        "The {infallible} signatures of a method, a function or a constructor that \
         workers/throws.d.ts states never to throw are plain calls: every other is a `Result`."
    ));
    // The notes follow the generator's line, as its diagnostics do.
    let (generator, ir) = text.split_once('\n').unwrap();
    let notes: String = notes.iter().map(|n| format!("// {n}\n")).collect();
    let text = format!("{generator}\n{notes}{ir}");
    let path = root().join("workers/workers.tw");
    if std::env::var_os("BLESS").is_some() {
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    if current != text {
        let diff = similar::TextDiff::from_lines(&current, &text);
        let diff = diff.unified_diff().context_radius(2).to_string();
        let head: Vec<&str> = diff.lines().take(80).collect();
        panic!(
            "workers/workers.tw differs (BLESS=1 cargo test --test workers to update)\n{}",
            head.join("\n")
        );
    }
}
