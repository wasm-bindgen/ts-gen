//! The arrows before the IR and beside it: TypeScript to the IR (the
//! producer), and TypeScript to Rust (the Rust generator, which reads the
//! parse and the IR together).
//!
//! The metamorphic oracles state what IR.md §9, §16 and CONVENTIONS.md
//! say of one TypeScript type in two positions, or under two doc
//! comments, and compare what the producer made of each.

use std::collections::HashMap;

use ts_gen::lower::{lower_with, Options};
use ts_gen::util::diagnostics::DiagnosticLevel;
use ts_gen_abi::ir::*;
use ts_gen_abi::key::{Keyed, Keys};
use ts_gen_abi::resolve::{Context, Target, TypeDecl};
use ts_gen_abi::text;
use ts_gen_abi::validate::validate;

use crate::gen::dts::{self, For};
use crate::{gaps, stage, Failure, Oracle, Source};

pub const LOWER: Oracle = Oracle {
    name: "lower-total",
    about: "a `.d.ts` lowers, strict or not, to an IR that validates and reads back",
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
fn dump(text: &str) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    if let Some(dir) = std::env::var_os("FUZZ_DUMP") {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(std::path::Path::new(&dir).join(format!("{n}.d.ts")), text);
    }
}

/// The IR of `dts`, as `ts-gen --ir` lowers it.
fn lower(dts: &str, strict: bool) -> Result<Ir, Failure> {
    let parsed = ts_gen::parse_source(dts, None);
    let (module, gctx) =
        parsed.map_err(|e| Failure::new(format!("the text doesn't parse\n{e}"), dts))?;
    if gctx.diagnostics.has_errors() {
        let errors = gctx.diagnostics.render(false);
        return Err(Failure::new(format!("the text has errors\n{errors}"), dts));
    }
    let opts = Options {
        strict_nullable: strict,
        ..Default::default()
    };
    Ok(lower_with(&module, &gctx, &opts).ir)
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

fn lower_total(src: &mut Source) -> Result<(), Failure> {
    let dts = dts::file(src, For::Ir { strict: false });
    stage(&dts);
    dump(&dts);
    for strict in [false, true] {
        let ir = lower(&dts, strict)?;
        let unsound = unsound(&ir);
        let Some((what, _)) = unsound.first() else {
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
    strict: bool,
    input: &'a str,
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

    /// The one overload of `name`, when it passes each parameter as it
    /// is: no constant, and no `union` to expand.
    fn plain(&self, name: &str) -> Option<&Keyed<'a>> {
        match self.named(name).as_slice() {
            [k] if args(k.member).is_none() && !k.member.params.iter().any(|p| p.union) => Some(k),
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
                        Some(l) => format!("{l:?}"),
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
        if value.union {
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
                    let union = if p.union { "union " } else { "" };
                    let ty = match self.shape(&p.ty, &k.cx, 0) {
                        Type::Nullable(t, true) if but_null => *t,
                        t => t,
                    };
                    arms.push(format!("{union}{}", text::print_type(&ty)));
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

    /// What the future `name` returns rejects with.
    fn rejection(&self, name: &str) -> Option<Path> {
        match self.result(name)? {
            Type::Future(_, e) => Some(e),
            _ => None,
        }
    }

    /// `name` is `base` but for what its future rejects with, `rejects`,
    /// and what calling it throws.
    fn fails(
        &self,
        relation: &str,
        name: &str,
        base: &str,
        rejects: &Path,
        throws: Option<&Path>,
    ) -> Result<(), Failure> {
        let (Some(k), Some(b)) = (self.plain(name), self.plain(base)) else {
            return Ok(());
        };
        let mut want = b.member.clone();
        let Type::Future(_, e) = &mut want.result else {
            return Ok(());
        };
        *e = rejects.clone();
        want.throws = throws.cloned();
        let (got, want) = (self.reading(k), self.reading_of(want, b));
        if got == want {
            return Ok(());
        }
        let detail = format!("`{name}` is\n{got}\nand `{base}` with these would be\n{want}");
        Err(self.fail(relation, detail))
    }

    /// CONVENTIONS.md, "`@tw-rejects {E}`": the table of what a
    /// callable returning a `Promise` lowers to under each of its two
    /// tags, where `E` is the enum a tag's type names, the same under
    /// either. Its forms are `@throws`'s: "`@throws {never | TypeError}`
    /// collapse to `@throws {TypeError}`", "several lines as one union",
    /// and "a line that names no type ... names no rejection ... `never`,
    /// on another line or in the `@throws` beside it, then stands".
    fn rejects(&self) -> Result<(), Failure> {
        let never = Path::never();
        let (Some(e), Some(x)) = (self.rejection("later_re"), self.rejection("later_tx")) else {
            return Ok(());
        };
        let relation = "`@throws {E}` and `@tw-rejects {E}` name a `Promise`'s rejection";
        for (name, rejects) in [("later_re", &e), ("later_tx", &x)] {
            if rejects.is_err() || rejects.is_never() {
                let rejects = text::print_path(rejects);
                let detail = format!("`{name}` rejects with `{rejects}`");
                return Err(self.fail(relation, detail));
            }
        }
        let relation = "a `Promise`'s tags change what it rejects with and what its call throws, as the table of `@tw-rejects` has them";
        let rows = [
            ("later_tn", &never, None),
            ("later_rn", &never, None),
            ("later_te", &e, None),
            ("later_re", &e, None),
            ("later_tx", &x, None),
            ("later_tx_re", &e, Some(&x)),
            ("later_tn_re", &e, None),
            ("later_tx_rn", &never, Some(&x)),
        ];
        for (name, rejects, throws) in rows {
            self.fails(relation, name, "later", rejects, throws)?;
        }
        let relation = "`never` beside a type names the type, lines of one tag are one union, and a line with no type names nothing";
        for (a, b) in [
            ("later_rm", "later_re"),
            ("later_rx_re", "later_ru"),
            ("later_ru", "later_tu"),
            ("later_rp", "later"),
            ("later_rn_rp", "later_rn"),
            ("later_tn_rp", "later_tn"),
        ] {
            self.alike(relation, a, b)?;
        }
        // §3: an alias is another name for its type.
        let relation = "a `Promise`'s tags read through `type SP = Promise<T>`";
        for name in rows.iter().map(|(name, ..)| *name).chain(["later"]) {
            self.alike(relation, name, &format!("{name}_s"))?;
        }
        Ok(())
    }

    /// CONVENTIONS.md, "`@tw-rejects {E}`": "only a method or a function
    /// takes the tag. On one that doesn't return a `Promise` it's
    /// ignored ... so it is on a property".
    fn unrejected(&self) -> Result<(), Failure> {
        let relation = "`@tw-rejects` is ignored where no `Promise` is returned, and on a property";
        self.alike(relation, "last", "last_re")?;
        self.alike(relation, "prop", "prop_re")?;
        match (self.result("res"), self.rejection("later_re")) {
            (Some(Type::Future(..)), Some(e)) => {
                let relation = "`@tw-rejects {E}` names a `Promise`'s rejection";
                self.fails(relation, "res_re", "res", &e, None)
            }
            (Some(Type::Future(..)), None) => Ok(()),
            _ => self.alike(relation, "res", "res_re"),
        }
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
    |s| s.unrejected(),
];

/// CONVENTIONS.md, "`--annotate` side files": "the tags are applied to
/// the input's declarations by declaration name and member name", so a
/// member reads under a side file's `@throws` and `@tw-rejects` as it
/// does with them written on it.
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
    let of_sib = |k: &Keyed<'_>| k.owner.is_some_and(|c| c.name == "Sib");
    let side = Sib {
        keys: &keys,
        members: keys.members().into_iter().filter(of_sib).collect(),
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
    let of_sib = |k: &Keyed<'_>| k.owner.is_some_and(|c| c.name == "Sib");
    let sib = Sib {
        keys: &keys,
        members: keys.members().into_iter().filter(of_sib).collect(),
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
    about: "a member has the same Rust types written out and through an alias, and under `@tw-rejects` and `@throws`",
    check: rust_siblings,
    cost: 100,
};

/// How the generator ran: its output and its warnings.
struct Generated {
    rust: String,
    warnings: Vec<String>,
}

/// The Rust of `dts`, as `ts-gen-wasm-bindgen` generates it, by default
/// or with `--experimental-generic-mono --fallible`.
fn generate(dts: &str, mono: bool) -> Result<Generated, Failure> {
    let fails = |e: String| Failure::new(format!("the generator fails\n{e}"), dts);
    let (module, gctx) = ts_gen::parse_source(dts, None).map_err(|e| fails(e.to_string()))?;
    generated(&module, &gctx, mono).map_err(fails)
}

/// The Rust of a parse, or the generator's error.
fn generated(
    module: &ts_gen::ir::Module,
    gctx: &ts_gen::context::GlobalContext,
    mono: bool,
) -> Result<Generated, String> {
    let options = ts_gen_wasm_bindgen::GenerateOptions::new()
        .experimental_generic_mono(mono)
        .fallible(mono);
    let (rust, diagnostics) =
        ts_gen_wasm_bindgen::generate_with_diagnostics(module, gctx, &options)
            .map_err(|e| e.to_string())?;
    let warnings = diagnostics
        .diagnostics
        .into_iter()
        .filter(|d| d.level == DiagnosticLevel::Warning)
        .map(|d| d.message)
        .collect();
    Ok(Generated { rust, warnings })
}

fn config(mono: bool) -> &'static str {
    match mono {
        true => "--experimental-generic-mono --fallible",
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
            let (attrs, ident) = match item {
                syn::ForeignItem::Fn(f) => (&f.attrs, &f.sig.ident),
                syn::ForeignItem::Static(s) => (&s.attrs, &s.ident),
                _ => continue,
            };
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
                _ if matches!(item, syn::ForeignItem::Static(_)) => Form::Get,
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
            let (params, result) = match item {
                syn::ForeignItem::Fn(f) => {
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
                    (params, result)
                }
                syn::ForeignItem::Static(s) => (Vec::new(), tokens(&s.ty)),
                _ => continue,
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
        let named = |b: &&Binding| b.owner.as_deref() == owner && b.form == form && b.name == name;
        self.imports.iter().filter(named).collect()
    }
}

/// The members of `dts`'s IR that have no import in `rust`: one with as
/// many parameters, or any at all where the member passes constants. A
/// dictionary's `new` is written in Rust.
///
/// Gives how many members it looked for, too.
fn unbound(dts: &str, bindings: &Bindings) -> Result<(usize, Vec<String>), Failure> {
    let ir = lower(dts, false)?;
    if validate(&ir).is_err() {
        return Ok((0, Vec::new()));
    }
    let keys = Keys::new(&ir);
    let (mut looked, mut out) = (0, Vec::new());
    for k in keys.members() {
        let m = k.member;
        let js = |c: &'_ Class| c.meta.attrs.js.rename().unwrap_or(&c.name).to_string();
        let owner = k.owner.map(js);
        let owner = owner.as_deref();
        let declared = |name: &str| {
            let declares = |kind: &str| !declaring(dts, &format!("{kind} {name}")).is_empty();
            declares("class") || declares("interface")
        };
        if owner.is_some_and(|name| gaps::owner_unlooked(name, declared(name))) {
            continue;
        }
        let form = match m.kind {
            MemberKind::Method(_) => Form::Method,
            MemberKind::Get(_) => Form::Get,
            MemberKind::Set(_) => Form::Set,
            MemberKind::New(_) => Form::New,
        };
        let written = m.meta.attrs.js.object().is_some();
        if written || gaps::setter_unlooked(form == Form::Set && owner.is_none()) {
            continue;
        }
        let name = match form {
            Form::New => "",
            _ => js_name(m),
        };
        let arity = |b: &&Binding| args(m).is_some() || b.params.len() == m.params.len();
        looked += 1;
        if !bindings.named(owner, form, name).iter().any(arity) {
            let ir = Ir {
                items: vec![Decl::Member(m.clone())],
                ..Default::default()
            };
            let text = text::print(&ir).replace("ir 1;", "");
            out.push(format!(
                "{}: {}",
                owner.unwrap_or("the module"),
                text.trim()
            ));
        }
    }
    Ok((looked, out))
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
    unbound(dts, &Bindings::of(&file)).map_or(0, |(looked, _)| looked)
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
        if let Some(w) = skipped(&generated.warnings).next() {
            // `Owner.member` (form): what was skipped.
            let (at, what) = w
                .split_once("`: ")
                .or(w.split_once("` "))
                .unwrap_or(("", w));
            let name = at.rsplit(['.', ':', '`']).next().unwrap_or_default();
            let lines = declaring(&dts, name).join("\n");
            return Err(fail(format!(
                "a binding is skipped\n{what}\n\n{w}\n{lines}"
            )));
        }
        let (_, unbound) = unbound(&dts, &Bindings::of(&file))?;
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
/// a dictionary) the two name different types of one shape. And what
/// CONVENTIONS.md says of `@tw-rejects` in Rust: it binds as `@throws`.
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
        // CONVENTIONS.md, "`@tw-rejects {E}`": "Rust has one error for
        // what a call throws and what its promise rejects with, so
        // `@tw-rejects` binds as the `@throws` of the same types does
        // ... and both tags as the classes of the two together. `never`
        // in one of the two leaves the other's"; and the tag is ignored
        // where no `Promise` is returned, and on a property. A throw
        // beside a rejection is apart from it: "the catching form [is] a
        // `Result<Promise<T, E>, E>`, whose `Err` is the throw".
        let relation = "`@tw-rejects` binds as the `@throws` of the same types does";
        // Whether `a` is `b` but for one sync form, a `Result` of the
        // promise `b` returns.
        let apart_of = |a: &[String], b: &[String]| {
            let mut a: Vec<&String> = a.iter().collect();
            let mut rest = Vec::new();
            for reading in b {
                match a.iter().position(|r| *r == reading) {
                    Some(at) => drop(a.remove(at)),
                    None => rest.push(reading),
                }
            }
            let (&[a], &[b]) = (&a[..], &rest[..]) else {
                return a.is_empty() && rest.is_empty();
            };
            let promise = b
                .split_once("-> ")
                .filter(|(_, p)| p.starts_with("Promise < "));
            promise.is_some_and(|(head, promise)| {
                let result = a
                    .strip_prefix(head)
                    .and_then(|r| r.strip_prefix("-> Result < "));
                let error = result.and_then(|r| r.strip_prefix(promise));
                error.is_some_and(|e| e.starts_with(" , "))
            })
        };
        for (rejects, throws, apart) in [
            ("later_rn", "later_tn", false),
            ("later_re", "later_te", false),
            ("later_ru", "later_tu", false),
            ("later_tx_re", "later_tu", true),
            ("later_tn_re", "later_te", false),
            ("later_tx_rn", "later_tx", true),
            ("last_re", "last", false),
            ("prop_re", "prop", false),
        ] {
            for form in [Form::Method, Form::Get, Form::Set] {
                let a = bindings.readings(form, rejects);
                let b = bindings.readings(form, throws);
                let alike = a == b || apart && apart_of(&a, &b);
                if !a.is_empty() && !b.is_empty() && !alike {
                    let detail = format!(
                        "`{rejects}` is\n{}\nand `{throws}` is\n{}",
                        a.join("\n"),
                        b.join("\n")
                    );
                    return Err(fail(relation, detail));
                }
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
