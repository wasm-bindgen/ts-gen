//! A dictionary's factories and builder: Rust helpers over the setters
//! its extern block declares.
//!
//! An object constructor of the IR (`@js(object = { … }) new(…)`, IR.md
//! §7) is one factory: it takes what the constructor takes, and its fill
//! says which setter writes each argument and which constants it writes
//! itself. The builder holds the writable fields that not every
//! constructor fills.

use std::collections::HashMap;

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use ts_gen_abi::ir::{
    Attrs, Class, Expr, JsEntries, JsEntry, Literal, Member, MemberKind, Meta, Param, Type,
    TypeParam, TypeRef,
};
use ts_gen_abi::resolve::{Context, Location, Target, TypeDecl};

use crate::callables::{doc, names, Owner};
use crate::decls::{member_base, overloads};
use crate::families::Family;
use crate::names::{cased, fn_ident, ident, At};
use crate::naming::{self, rustify, Kind};
use crate::overloads::{js_name, Arg, Arm, Given, Variant, LIMIT};
use crate::scopes::{public, Key, Naming, Scope};
use crate::types::{Pos, Unbound};
use crate::wrappers::{Binding, Slot, Wrapper};
use crate::Gen;

/// Whether `m` builds a plain object.
pub(crate) fn is_object_new(m: &Member) -> bool {
    matches!(m.kind, MemberKind::New(_)) && m.meta.attrs.js.object().is_some()
}

/// Whether `a` and `b` are one member: one kind and JS name, and an
/// element access one key type's.
fn same_member(a: &Member, b: &Member) -> bool {
    let key = |m: &Member| m.indexing().and(m.params.first().map(|p| p.ty.clone()));
    std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind)
        && a.is_static == b.is_static
        && js_name(a) == js_name(b)
        && a.indexing() == b.indexing()
        && key(a) == key(b)
}

/// The name a method call finds `m` by, which its overloads share.
fn found_by(m: &Member) -> String {
    let snake = naming::snake_ident(js_name(m));
    match m.kind {
        MemberKind::Set(_) => format!("set_{snake}"),
        _ => snake,
    }
}

/// Whether `own` declares `inherited` again.
pub(crate) fn redeclared(own: &[&Member], inherited: &Member) -> bool {
    own.iter().any(|m| same_member(m, inherited))
}

/// `inherited`, less what `own` declares again, then `own`.
fn inherit_into(inherited: Vec<Member>, own: Vec<Member>) -> Vec<Member> {
    let refs: Vec<&Member> = own.iter().collect();
    let kept = inherited.into_iter().filter(|m| !redeclared(&refs, m));
    let mut out: Vec<Member> = kept.collect();
    out.extend(own);
    out
}

/// The names of the bindings of setters, by the property each writes.
type Names = Vec<(String, Vec<String>)>;

/// The instance members a type inherits, each read where the type is
/// declared: its parents' type parameters are the arguments `extends`
/// passes them.
#[derive(Default)]
pub(crate) struct Inherited {
    /// Of the first parent and its ancestors, which the type derefs to.
    pub first: Vec<Member>,
    /// Of every other parent and its ancestors, the earliest parent's
    /// where two declare one.
    pub beyond: Vec<Member>,
    /// The names of the bindings of each setter of `first`, by its
    /// property: as its own block names them, from its types as it
    /// writes them.
    names: Names,
    /// The type's own element accesses that overload one of `beyond`,
    /// each read as an inherited member is.
    own: Vec<(*const Member, Member)>,
}

impl Inherited {
    /// The type's own member `m` as its overloads read it.
    pub(crate) fn own<'m>(&'m self, m: &'m Member) -> &'m Member {
        let read = self.own.iter().find(|(of, _)| std::ptr::eq(*of, m));
        read.map_or(m, |(_, read)| read)
    }
}

/// Whether a value of `t` can be `undefined`.
fn undefinable(t: &Type) -> bool {
    match t {
        Type::Nullable(_, false) => true,
        Type::Nullable(t, true) => undefinable(t),
        _ => false,
    }
}

/// A member only a dictionary's helpers name.
fn synthetic(kind: MemberKind, is_static: bool, js: Vec<JsEntry>, params: Vec<Param>) -> Member {
    let attrs = Attrs {
        js,
        ..Attrs::default()
    };
    Member {
        meta: Meta {
            attrs,
            ..Meta::default()
        },
        export: false,
        is_static,
        kind,
        tparams: Vec::new(),
        params,
        result: Type::Unit,
        throws: None,
    }
}

/// A binding of a setter, as its extern block declares it.
pub(crate) struct Setter<'m> {
    pub variant: Variant<'m>,
    pub name: String,
}

/// Whether two arguments are given alike: the same constant, or a
/// parameter of the same Rust type.
fn alike(a: &Arg, b: &Arg) -> bool {
    let taken = |a: &Arg| a.arm.given.taken().map(|ty| ty.to_string());
    a.constant() == b.constant() && taken(a) == taken(b)
}

impl Setter<'_> {
    /// Whether it sets what `arg` gives.
    fn sets(&self, arg: &Arg) -> bool {
        matches!(&self.variant.args[..], [a] if alike(a, arg))
    }
}

/// A property of a dictionary: a getter, its own or a parent's.
struct Field<'f> {
    js: &'f str,
    doc: Option<&'f str>,
    /// What its getter is named from, as its factory argument and its
    /// builder method are.
    base: String,
    /// What its setters are named from, `set_<base>`.
    setter: String,
    /// Whether the type declares a setter of it.
    writable: bool,
    /// The bindings of its setters.
    setters: Vec<Setter<'f>>,
    /// The parameters the constructors write it as where no setter
    /// does, each type once: the overloads of its private setter.
    written: Vec<Param>,
}

/// What an object constructor writes to a field.
enum Written<'f> {
    Constant(&'f Literal),
    /// The parameter, by its place among those the factory takes.
    Argument(usize),
}

/// An object constructor: the fields it fills, in the fill's order, and
/// the parameters its factory takes, each with its field.
struct Constructor<'f> {
    /// The member it is, for what it states of itself.
    member: &'f Member,
    name: Option<&'f str>,
    fills: Vec<(&'f Field<'f>, Written<'f>)>,
    args: Vec<(&'f Field<'f>, &'f Param)>,
}

impl<'f> Constructor<'f> {
    fn constants(&self) -> Vec<(&'f str, &'f Literal)> {
        let constant = |(f, w): &(&'f Field<'f>, Written<'f>)| match w {
            Written::Constant(l) => Some((f.js, *l)),
            Written::Argument(_) => None,
        };
        self.fills.iter().filter_map(constant).collect()
    }
}

/// One factory: a `new*`, and the `builder*` beside it.
struct Factory {
    /// What follows `new` in its name.
    suffix: String,
    /// The part of it that names what the factory takes (`_with_slice`).
    variant: String,
    params: Vec<(syn::Ident, TokenStream)>,
    /// The parameters it takes, as the IR types each.
    taken: Vec<Param>,
    /// The writes of the object it makes.
    calls: Vec<TokenStream>,
    /// `` `field: constant` `` of each constant it writes.
    inlined: Vec<String>,
    inlined_bullets: Vec<String>,
    inlined_documented: bool,
    argument_bullets: Vec<String>,
    /// The features and the deprecation its constructor states.
    stated: TokenStream,
}

impl Factory {
    /// The factory's doc: `verb` with the constants it inlines, or
    /// `summary` when it inlines none.
    fn doc(&self, verb: &str, summary: &str) -> TokenStream {
        let mut sections = Vec::new();
        match self.inlined.is_empty() {
            true => sections.push(summary.to_string()),
            false => sections.push(format!("{verb} with {}.", join_with_and(&self.inlined))),
        }
        if self.inlined_documented {
            let bullets = self.inlined_bullets.join("\n");
            sections.push(format!("## Inlined fields\n\n{bullets}"));
        }
        if !self.argument_bullets.is_empty() {
            let bullets = self.argument_bullets.join("\n");
            sections.push(format!("## Arguments\n\n{bullets}"));
        }
        let doc = doc(&Some(sections.join("\n\n")));
        let stated = &self.stated;
        quote! { #doc #stated }
    }
}

/// `a`, `a and b`, `a, b and c`.
fn join_with_and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// The suffix of a branch's factories, which are named for its literal.
fn branch(name: &str) -> String {
    match name.parse::<f64>() {
        Ok(n) => format!("_{}", naming::number_literal_snake(n)),
        Err(_) => format!("_{}", rustify(Kind::Value, name)),
    }
}

/// A constant as a name part: `inline`, `200`, `neg_1`, `true`.
fn literal_word(l: &Literal) -> String {
    match l {
        Literal::Str(s) => naming::literal_snake(s),
        Literal::Int(n) => naming::number_literal_snake(*n as f64),
        Literal::Float(n) => naming::number_literal_snake(n.0),
        Literal::Bool(b) => b.to_string(),
        Literal::Null => "null".to_string(),
    }
}

/// The setters only the helpers of a dictionary call, by name, and the
/// wrappers of those that pass a constant.
#[derive(Default)]
struct Private {
    items: Vec<(String, TokenStream)>,
    wrappers: Vec<Wrapper>,
    /// The setter written in place of each that catches, by the
    /// property and the name of the one that does.
    uncaught: Vec<((String, String), String)>,
}

impl Private {
    /// Whether another setter is declared as `name`.
    fn clashes(&self, name: &str, bound: &[Binding]) -> bool {
        let item = imports(bound).to_string();
        let other =
            |(n, declared): &(String, TokenStream)| n == name && declared.to_string() != item;
        self.items.iter().any(other)
    }

    /// Declare `bound` as `name`, unless it is already.
    fn declare(&mut self, name: &str, bound: Vec<Binding>) {
        if !self.items.iter().any(|(n, _)| n == name) {
            self.items.push((name.to_string(), imports(&bound)));
            self.wrappers
                .extend(bound.into_iter().filter_map(|b| b.wrapper));
        }
    }
}

fn imports(bound: &[Binding]) -> TokenStream {
    let imports = bound.iter().map(|b| &b.import);
    quote! { #(#imports)* }
}

/// A dictionary being emitted.
struct Dictionary<'d, 'a> {
    gen: &'d Gen<'a>,
    class: &'d Class,
    cx: Context<'d>,
    at: &'d At<'a>,
    owner: &'d Owner<'d>,
    /// The type with its parameters, `Foo<T>`.
    path: &'d TokenStream,
    /// The names of its extern block.
    scope: &'d Scope,
    /// The names of the setters it inherits ([`Inherited::names`]).
    names: &'d Names,
}

impl<'a> Gen<'a> {
    /// The instance members `c`, written in `cx`, inherits.
    pub(crate) fn inherited(&self, c: &Class, cx: &Context<'_>) -> Inherited {
        let mut out = Inherited::default();
        let none = HashMap::new();
        let mut unread = Vec::new();
        // The first parent's members as `extends` gives it its arguments.
        let mut given = Vec::new();
        let mut first = None;
        let read = |parent: &TypeRef, bare: bool, unread: &mut Vec<String>| {
            let (mut members, mut names) = (Vec::new(), Vec::new());
            let state = (&mut Vec::new(), unread, &mut names);
            self.parent_members(parent, cx, bare, &mut members, state);
            (members, names)
        };
        for (i, parent) in c.extends.iter().enumerate() {
            let parent = self
                .symbols
                .absolute(&Type::Named(parent.clone()), cx, &none);
            let Type::Named(mut parent) = parent else {
                continue;
            };
            // Erased, the deref is to the parent the attribute names
            // bare: at its defaults, whatever `extends` passes it.
            let bare = i == 0 && !self.options.experimental_generic_mono;
            if bare && c.extends.len() > 1 {
                given = read(&parent, false, &mut Vec::new()).0;
            }
            if bare {
                first = Some(parent.clone());
                parent.args.clear();
            }
            let (members, names) = read(&parent, bare, &mut unread);
            if i == 0 {
                if !bare {
                    given = members.clone();
                }
                (out.first, out.names) = (members, names);
                continue;
            }
            let present: Vec<Member> = out.beyond.clone();
            let present: Vec<&Member> = present.iter().collect();
            for m in members.into_iter().filter(|m| !redeclared(&present, m)) {
                // The earliest parent provides what two declare: the
                // first's is declared here in the later one's place.
                let first: Vec<&Member> = given.iter().filter(|f| same_member(f, &m)).collect();
                let added: Vec<&Member> = out.beyond[present.len()..].iter().collect();
                match (first.is_empty(), redeclared(&added, &m)) {
                    (true, _) => out.beyond.push(m),
                    (false, true) => {}
                    (false, false) => out.beyond.extend(first.into_iter().cloned()),
                }
            }
        }
        for name in unread {
            self.not_bound(
                &format!("{}.{name}", c.name),
                "an associated type of a parent",
            );
        }
        // A member declared here is found in place of an element access
        // of its name the deref reaches, so the access is declared here
        // too. A setter and another member of its name are numbered in
        // their block, so the first parent's are declared here, where a
        // factory names the setter it calls.
        let own = |m: &&Member| !m.is_static && !matches!(m.kind, MemberKind::New(_));
        let own: Vec<&Member> = c.members.iter().filter(own).collect();
        let reached = out.first.iter().filter(|m| !redeclared(&own, m));
        let here = out.beyond.iter().filter(|m| !redeclared(&own, m));
        let here: Vec<&Member> = here.chain(own.iter().copied()).collect();
        let mut found: HashMap<String, Vec<&Member>> = HashMap::new();
        let called = |m: &&Member| m.indexing().is_none();
        for m in reached.clone().chain(here.iter().copied()).filter(called) {
            let of = found.entry(found_by(m)).or_default();
            if !of.iter().any(|f| same_member(f, m)) {
                of.push(m);
            }
        }
        let sets = |m: &&Member| matches!(m.kind, MemberKind::Set(_));
        found.retain(|_, of| of.len() > 1 && of.iter().any(sets));
        let hidden = |m: &Member| {
            let name = found_by(m);
            match m.indexing() {
                Some(_) => (here.iter()).any(|h| found_by(h) == name && !same_member(h, m)),
                None => found.contains_key(&name),
            }
        };
        if reached.clone().any(hidden) {
            if let Some(first) = first.filter(|_| given.is_empty()) {
                given = read(&first, false, &mut Vec::new()).0;
            }
            let declared = |m: &Member| out.beyond.iter().any(|b| same_member(b, m));
            let again = |m: &Member| hidden(m) && !redeclared(&own, m) && !declared(m);
            let again: Vec<Member> = given.into_iter().filter(|m| again(m)).collect();
            out.beyond.splice(0..0, again);
        }
        // An inherited member's types are absolute, and a name tells
        // its overloads apart by their types.
        let overloads = |m: &Member| {
            let of = |b: &Member| found_by(b) == found_by(m) && !same_member(b, m);
            m.indexing().is_some() && out.beyond.iter().any(of)
        };
        let none = HashMap::new();
        for m in own.into_iter().filter(|m| overloads(m)) {
            let mcx = cx.with_tparams(&m.tparams);
            let params = m.params.iter().map(|p| Param {
                ty: self.symbols.absolute(&p.ty, &mcx, &none),
                ..p.clone()
            });
            let read = Member {
                params: params.collect(),
                result: self.symbols.absolute(&m.result, &mcx, &none),
                ..m.clone()
            };
            out.own.push((m as *const Member, read));
        }
        out
    }

    /// The instance members of `parent` and its ancestors into `out`, an
    /// ancestor's before its child's, each as `cx` reads it. A lib's
    /// class binds its own members, under names the IR doesn't state.
    /// `bare` reads every ancestor at its defaults, `seen` are the
    /// parents read, `unread` takes the members whose types `cx` can't
    /// name, and `names` each setter's bindings' ([`Inherited::names`]).
    fn parent_members(
        &self,
        parent: &TypeRef,
        cx: &Context<'_>,
        bare: bool,
        out: &mut Vec<Member>,
        (seen, unread, names): (&mut Vec<Location>, &mut Vec<String>, &mut Names),
    ) {
        let symbols = &self.symbols;
        let Some(Target::Decl(loc, TypeDecl::Class(p))) = symbols.resolve(&parent.path, cx) else {
            return;
        };
        if symbols.lib_of(&parent.path, cx).is_some() || seen.contains(loc) {
            return;
        }
        seen.push(loc.clone());
        let Some(inside) = symbols.inside(&parent.path, cx) else {
            return;
        };
        let mut pcx = inside.with_class(p);
        let mut subst: HashMap<&str, Type> = HashMap::new();
        for (i, tp) in p.tparams.iter().enumerate() {
            let t = match (parent.args.get(i), &tp.default) {
                (Some(t), _) => t.clone(),
                (None, Some(d)) => symbols.absolute(d, &pcx, &subst),
                (None, None) => Type::Any,
            };
            subst.insert(tp.name.as_str(), t);
        }
        // An associated type reads as a row of its table (IR.md §13):
        // the first erased, and under mono its parameter's argument's.
        let none = HashMap::new();
        let mut rows = Vec::new();
        for a in &p.assoc {
            let arg = subst.get(a.param.as_str());
            let row = match self.options.experimental_generic_mono {
                true => arg.and_then(|arg| self.row(a, &pcx, arg, cx)),
                false => a.rows.first().map(|(_, row)| row),
            };
            rows.extend(row.map(|ty| (a.name.as_str(), symbols.absolute(ty, &pcx, &none))));
        }
        // A row replaces the name as a type parameter's argument does.
        pcx.tparams.extend(rows.iter().map(|(name, _)| *name));
        subst.extend(rows);
        let mut ancestors = Vec::new();
        for grand in &p.extends {
            let grand = symbols.absolute(&Type::Named(grand.clone()), &pcx, &subst);
            if let Type::Named(mut grand) = grand {
                if bare {
                    grand.args.clear();
                }
                let state = (&mut *seen, &mut *unread, &mut *names);
                self.parent_members(&grand, cx, bare, &mut ancestors, state);
            }
        }
        let instance = |m: &&Member| {
            !m.is_static && !matches!(m.kind, MemberKind::New(_) | MemberKind::Const(..))
        };
        let read = |m: &Member| {
            let mcx = pcx.with_tparams(&m.tparams);
            let mut open = false;
            let types = m.params.iter().map(|p| &p.ty).chain([&m.result]);
            // One without a row is read through the child's parameter.
            let rowless = |r: &TypeRef| mcx.assoc(&r.path).is_some() && cx.assoc(&r.path).is_none();
            types.for_each(|t| t.walk(&mut |t| open |= matches!(t, Type::Named(r) if rowless(r))));
            if open {
                unread.push(js_name(m).to_string());
                return None;
            }
            let params = m.params.iter().map(|p| Param {
                ty: symbols.absolute(&p.ty, &mcx, &subst),
                ..p.clone()
            });
            Some(Member {
                params: params.collect(),
                result: symbols.absolute(&m.result, &mcx, &subst),
                throws: m.throws.as_ref().map(|t| symbols.absolute_path(t, &mcx)),
                ..m.clone()
            })
        };
        let own: Vec<Member> = (p.members.iter().filter(instance))
            .filter_map(read)
            .collect();
        *out = inherit_into(std::mem::take(out), inherit_into(ancestors, own));
        let all: Vec<&Member> = p.members.iter().filter(instance).collect();
        let setter = |m: &&Member| matches!(m.kind, MemberKind::Set(_));
        for set in overloads(all.iter().copied().filter(setter)) {
            let base = member_base(set[0], &Scope::default(), None);
            let at = At::default();
            let named = self.variants(&set, &base, &pcx, &at, &|_| None, &mut |_, _| ());
            let named = named.iter().map(|v| public(&v.name)).collect();
            names.push((js_name(set[0]).to_string(), named));
        }
    }

    /// The factories and builder of `c`, where it has an object
    /// constructor. `inherited` holds the members its first parent chain
    /// declares, which the deref reaches, and `declared` are those of its
    /// own extern block, named in `scope` and their setters bound as
    /// `setters`.
    pub(crate) fn dictionary<'m>(
        &self,
        c: &Class,
        at: &At<'a>,
        owner: &Owner<'_>,
        (inherited, declared): (&'m Inherited, &[&'m Member]),
        scope: &Scope,
        setters: Vec<Setter<'m>>,
    ) -> TokenStream {
        let Owner::Type { path, .. } = owner else {
            return quote! {};
        };
        if !c.members.iter().any(is_object_new) {
            return quote! {};
        }
        let reached = inherited.first.iter();
        let reached = reached.filter(|m| !redeclared(declared, m));
        let members: Vec<&Member> = reached.chain(declared.iter().copied()).collect();
        Dictionary {
            gen: self,
            class: c,
            cx: self.class_cx(c, at),
            at,
            owner,
            path,
            scope,
            names: &inherited.names,
        }
        .emit(&members, declared.len(), setters)
    }
}

impl<'d, 'a> Dictionary<'d, 'a> {
    fn family(&self) -> Option<&'d Family> {
        match self.owner {
            Owner::Type { loc, .. } => self.gen.family(loc),
            Owner::Free => None,
        }
    }

    fn not_bound(&self, name: &str, why: &str) {
        self.gen
            .not_bound(&format!("{}.{name}", self.class.name), why);
    }

    /// The bindings of `v`, named apart from the type's own.
    fn bind(&self, v: &Variant<'_>, owner: &Owner<'_>) -> Result<Vec<Binding>, Unbound> {
        let apart = Scope::default();
        let naming = Naming::new(&apart, None);
        self.gen.callable(v, owner, &self.cx, self.at, &naming)
    }

    /// The variants of the overloads `set` that bind, named from `base`:
    /// setters, or a factory, whose parameters each write a field.
    /// `whole` says which take each parameter as one arm.
    fn variants<'m>(
        &self,
        set: &[&'m Member],
        base: &str,
        owner: &Owner<'_>,
        whole: &dyn Fn(&Member) -> bool,
        skipped: &mut dyn FnMut(Unbound),
    ) -> Vec<Variant<'m>> {
        let unbound = |v: &Variant<'_>| self.bind(v, owner).err();
        let skipped = &mut |_: &Member, why| skipped(why);
        (self.gen).field_variants(set, base, whole, &self.cx, self.at, &unbound, skipped)
    }

    /// The fields of `members`, the last `declared` of them the type's
    /// own, whose setters are bound as `setters`. A parent's, which the
    /// deref reaches, are named as their JS names are.
    fn fields<'f>(
        &self,
        members: &[&'f Member],
        declared: usize,
        setters: Vec<Setter<'f>>,
    ) -> Vec<Field<'f>> {
        let reached = members.len() - declared;
        let sets = overloads(members[..reached].iter().copied());
        let apart = Scope::default();
        let mut setters: Vec<Option<Setter<'f>>> = setters.into_iter().map(Some).collect();
        let mut fields: Vec<Field<'f>> = Vec::new();
        for (i, getter) in members.iter().enumerate() {
            let js = js_name(getter);
            let read = matches!(getter.kind, MemberKind::Get(_)) && !getter.is_static;
            if !read || fields.iter().any(|f| f.js == js) {
                continue;
            }
            let writes = |s: &Member| {
                matches!(s.kind, MemberKind::Set(_)) && !s.is_static && js_name(s) == js
            };
            let own = i >= reached;
            let key = Key::member(getter).filter(|_| own);
            let (scope, key) = (if own { self.scope } else { &apart }, key.as_ref());
            let base = member_base(getter, scope, key);
            let writable = members.iter().any(|m| writes(m));
            // A parent's field is set through a setter of this block
            // where the type declares one.
            let set = members[reached..].iter().find(|m| writes(m));
            let set = set.and_then(|m| Key::member(m));
            let mut field = Field {
                js,
                doc: getter.meta.doc.as_deref(),
                // A field no setter writes has a private one, named
                // apart from the type's members.
                setter: match set.and_then(|k| self.scope.setter(&k)) {
                    Some(setter) => setter,
                    None if own || !writable => self.scope.declare(&format!("set_{base}")),
                    None => format!("set_{base}"),
                },
                base,
                writable,
                setters: Vec::new(),
                written: Vec::new(),
            };
            let constructors = self.class.members.iter().filter(|m| is_object_new(m));
            for m in constructors.filter(|_| !field.writable) {
                let Some(Expr::Fill { fields: fill, .. }) = m.meta.attrs.js.object() else {
                    continue;
                };
                let of = fill.iter().filter(|(key, _)| key == js);
                let names = of.filter_map(|(_, value)| value.as_name());
                let params = names.filter_map(|n| m.params.iter().find(|p| p.name == n));
                for p in params.filter(|p| !undefinable(&p.ty)) {
                    if !field.written.iter().any(|w| w.ty == p.ty) {
                        field.written.push(p.clone());
                    }
                }
            }
            let bound = setters
                .iter_mut()
                .filter(|s| s.as_ref().is_some_and(|s| writes(s.variant.member)));
            field.setters.extend(bound.filter_map(Option::take));
            // The parent's block reports a setter it doesn't bind.
            for set in sets.iter().filter(|set| writes(set[0])) {
                let variants =
                    self.variants(set, &field.setter, self.owner, &|_| false, &mut |_| ());
                // The nearest parent's names, where it binds as many.
                let nearest = self.names.iter().rev().find(|(of, _)| of == js);
                let named = nearest.filter(|(_, names)| names.len() == variants.len());
                let named = |i: usize| named.map(|(_, names)| names[i].clone());
                let bound = variants.into_iter().enumerate().map(|(i, variant)| Setter {
                    name: named(i).unwrap_or_else(|| public(&variant.name)),
                    variant,
                });
                // A parent's arguments can make a literal of its type
                // parameter, whose constant its generic setter doesn't bind.
                let binds =
                    |s: &Setter<'_>| nearest.is_none_or(|(_, names)| names.contains(&s.name));
                field.setters.extend(bound.filter(binds));
            }
            fields.push(field);
        }
        fields
    }

    /// The constructor `m` states, over `fields`.
    fn constructor<'f>(
        &self,
        m: &'f Member,
        fields: &'f [Field<'f>],
    ) -> Result<Constructor<'f>, Unbound> {
        let Some(Expr::Fill {
            over: None,
            fields: fill,
        }) = m.meta.attrs.js.object()
        else {
            return Err("an object constructor without a fill".into());
        };
        let mut c = Constructor {
            member: m,
            name: m.kind.name(),
            fills: Vec::new(),
            args: Vec::new(),
        };
        for (key, value) in fill {
            let named = |n: &str| m.params.iter().find(|p| p.name == n);
            let param = value.as_name().and_then(named);
            // An argument that can be absent is the builder's to set.
            if param.is_some_and(|p| undefinable(&p.ty)) {
                continue;
            }
            let Some(field) = fields.iter().find(|f| f.js == key) else {
                return Err(format!("the fill of `{key}`, which no getter reads"));
            };
            match (value, param) {
                (Expr::Lit(l), _) => c.fills.push((field, Written::Constant(l))),
                (_, Some(p)) => {
                    c.fills.push((field, Written::Argument(c.args.len())));
                    c.args.push((field, p));
                }
                _ => return Err(format!("the fill of `{key}` by an expression")),
            }
        }
        Ok(c)
    }

    /// The type as the owner of the setters only its helpers call.
    fn privately(&self) -> Result<Owner<'d>, Unbound> {
        let Owner::Type {
            ident,
            path,
            tparams,
            loc,
            js_class,
            ..
        } = *self.owner
        else {
            return Err("a dictionary of no type".into());
        };
        Ok(Owner::Type {
            ident,
            path,
            tparams,
            loc,
            js_class,
            private: true,
        })
    }

    /// The binding a helper writes `field` by, for the public `setter`
    /// of it: the setter itself, or for one that catches a private one
    /// of the same write that doesn't. A factory and a builder return no
    /// `Result`, so a write of theirs catches nothing, and no error is
    /// made of what it throws.
    fn write(
        &self,
        field: &Field<'_>,
        setter: &Setter<'_>,
        private: &mut Private,
    ) -> Result<syn::Ident, Unbound> {
        let m = setter.variant.member;
        let failure = (self.gen).asked(|| self.gen.fails_after_result(m, &self.cx, self.at));
        if !failure.is_ok_and(|f| f.is_some()) {
            return Ok(ident(&setter.name));
        }
        let key = (field.js.to_string(), setter.name.clone());
        if let Some((_, name)) = private.uncaught.iter().find(|(of, _)| *of == key) {
            return Ok(ident(name));
        }
        let uncaught = Member {
            meta: Meta {
                doc: None,
                ..m.meta.clone()
            },
            throws: None,
            ..m.clone()
        };
        // A name of the type's own block, which holds a private setter's
        // name but not the suffixes its variants take.
        let name = loop {
            let name = self.scope.declare(&format!("{}_uncaught", setter.name));
            if !private.items.iter().any(|(n, _)| *n == name) {
                break name;
            }
        };
        let v = Variant {
            member: &uncaught,
            name: name.clone(),
            args: setter.variant.args.clone(),
            whole: setter.variant.whole,
            keyed: None,
        };
        let bound = self.bind(&v, &self.privately()?)?;
        private.declare(&name, bound);
        private.uncaught.push((key, name.clone()));
        Ok(ident(&name))
    }

    /// The write of the constant `l` to `field`: through the public
    /// setter that takes its primitive or passes it, else a private one
    /// of that primitive.
    fn constant(
        &self,
        field: &Field<'_>,
        l: &Literal,
        private: &mut Private,
    ) -> Result<TokenStream, Unbound> {
        let slot = Slot::constant("val", l);
        let value = slot.constant.map(|c| c.value);
        let primitive = match l {
            Literal::Null => None,
            l => {
                let t = ts_gen_abi::keyed::base(l);
                self.gen.ty(&t, &self.cx, self.at, Pos::Arg).ok()
            }
        };
        for setter in &field.setters {
            let [Arg { arm, .. }] = &setter.variant.args[..] else {
                continue;
            };
            let passed = match (&arm.given, &primitive) {
                (Given::Const(passed), _) if passed == l => None,
                (Given::Param(t), Some(p)) if t.to_string() == p.to_string() => value.as_ref(),
                _ => continue,
            };
            let id = self.write(field, setter, private)?;
            return Ok(quote! { #id(#passed) });
        }
        let word = match l {
            Literal::Str(_) => "str",
            Literal::Int(_) | Literal::Float(_) => "f64",
            Literal::Bool(_) => "bool",
            Literal::Null => "null",
        };
        let name = format!("__{}_{word}", field.setter);
        let id = ident(&name);
        let ids: Vec<syn::Ident> = self
            .class
            .tparams
            .iter()
            .map(|p| cased(Kind::Type, &p.name))
            .collect();
        let generics = match (ids.is_empty(), self.gen.options.experimental_generic_mono) {
            (true, _) => quote! {},
            (false, true) => quote! { <#(#ids),*> },
            (false, false) => quote! { <#(#ids: ::wasm_bindgen::JsGeneric),*> },
        };
        let (js, path, ty) = (field.js, self.path, &slot.ty);
        let item = quote! {
            #[wasm_bindgen(method, setter, js_name = #js)]
            fn #id #generics (this: &#path, val: #ty);
        };
        private.declare(&name, vec![Binding::import(item)]);
        Ok(quote! { #id(#value) })
    }

    /// The setter that writes `arg`, an arm of the parameter `p` the
    /// constructor `index` takes, or with `whole` the parameter as one,
    /// to `field`: the public one that sets it, else a private one of
    /// the constructor's.
    fn argument(
        &self,
        field: &Field<'_>,
        (p, arg): (&Param, &Arg),
        (index, whole): (usize, bool),
        private: &mut Private,
    ) -> Result<syn::Ident, Unbound> {
        if let Some(setter) = field.setters.iter().find(|s| s.sets(arg)) {
            return self.write(field, setter, private);
        }
        if field.writable && field.setters.is_empty() {
            return Err(format!("`{}`, which no setter writes", field.js));
        }
        let fills = self.fills(field, p, (index, whole), private)?;
        let name = fills.iter().find(|(a, _)| alike(a, arg));
        let name = name.map(|(_, name)| ident(name));
        name.ok_or_else(|| format!("private setter of `{}`", field.js))
    }

    /// The private setters of `field` for the parameter `p` of the
    /// constructor `index`: each arm no public setter sets, or with
    /// `whole` the parameter as one, as the argument it takes and its
    /// name.
    fn fills(
        &self,
        field: &Field<'_>,
        p: &Param,
        (index, whole): (usize, bool),
        private: &mut Private,
    ) -> Result<Vec<(Arg, String)>, Unbound> {
        let owner = self.privately()?;
        // A field without a setter has one private setter, an overload
        // for each type a constructor writes it as.
        let same = |w: &&Param| w.ty == p.ty;
        let written: Vec<&Param> = match field.written.iter().position(|w| same(&w)) {
            Some(_) => field.written.iter().collect(),
            None => vec![p],
        };
        let setter = |p: &&Param| {
            let value = Param {
                name: "value".into(),
                ..(*p).clone()
            };
            let js = vec![JsEntry::Name(field.js.to_string())];
            let kind = MemberKind::Set(field.js.to_string());
            synthetic(kind, false, js, vec![value])
        };
        let setters: Vec<Member> = written.iter().map(setter).collect();
        let set: Vec<&Member> = setters.iter().collect();
        let own = written.iter().position(same).map(|i| set[i]);
        let base = match field.writable {
            true => format!("__{}", field.setter),
            false => field.setter.clone(),
        };
        let mut why = format!("private setter of `{}`", field.js);
        let mut out = Vec::new();
        for mut v in self.variants(&set, &base, &owner, &|_| whole, &mut |w| why = w) {
            let [arg] = &v.args[..] else {
                continue;
            };
            let arg = arg.clone();
            if field.setters.iter().any(|s| s.sets(&arg)) {
                continue;
            }
            let mut bound = self.bind(&v, &owner)?;
            // Two constructors writing a field as different types have a
            // setter each.
            if private.clashes(&v.name, &bound) {
                v.name = format!("{}_{index}", v.name);
                bound = self.bind(&v, &owner)?;
            }
            private.declare(&v.name, bound);
            if own.is_some_and(|own| std::ptr::eq(own, v.member)) {
                out.push((arg, v.name));
            }
        }
        match out.is_empty() {
            true => Err(why),
            false => Ok(out),
        }
    }

    /// `params`, each as one type where their arms multiply past
    /// [`LIMIT`] factories, which the result says: an enum whole, and
    /// no `null` in place of a value. The builder's methods still set a
    /// field every way.
    fn capped(&self, mut params: Vec<Param>) -> (Vec<Param>, bool) {
        let arms = |p: &Param, whole| self.gen.arms(p, whole, &self.cx, self.at);
        let each: Result<Vec<_>, _> = params.iter().map(|p| arms(p, false)).collect();
        // The enums whole beside their arms go first, as an overload's do.
        let count = |arms: &Vec<Arm>| arms.iter().filter(|a| !a.held).count();
        let count = each.map(|a| a.iter().fold(1usize, |n, a| n.saturating_mul(count(a))));
        let Some(count) = count.ok().filter(|count| *count > LIMIT) else {
            return (params, false);
        };
        self.gen.warn(format!(
            "dictionary `{}`: its factory's arguments expand to {count} factories (above the \
             {LIMIT}-binding limit), so each is taken as one type, an enum whole",
            self.class.name
        ));
        for p in &mut params {
            if let Some(first) = arms(p, true).ok().and_then(|a| a.into_iter().next()) {
                p.ty = first.ty;
            }
        }
        (params, true)
    }

    /// The factories of the constructors `group`, which fill the same
    /// constants and so are named as the overloads of one callable are.
    fn factories(
        &self,
        group: &[(usize, &Constructor<'_>)],
        private: &mut Private,
    ) -> Vec<Factory> {
        let Some((_, first)) = group.first() else {
            return Vec::new();
        };
        let branch = first.name.map(branch).unwrap_or_default();
        let base = format!("new{branch}");
        // The callable layer binds a constructor's parameters, each
        // under the name of its field.
        let callable = |(_, c): &(usize, &Constructor<'_>)| {
            let params = c.args.iter().map(|(f, p)| Param {
                name: f.base.clone(),
                ..(*p).clone()
            });
            let (params, whole) = self.capped(params.collect());
            let method = MemberKind::Method(base.clone());
            (synthetic(method, true, Vec::new(), params), whole)
        };
        let (callables, capped): (Vec<Member>, Vec<bool>) = group.iter().map(callable).unzip();
        let set: Vec<&Member> = callables.iter().collect();
        let whole = |m: &Member| {
            let capped = callables
                .iter()
                .zip(&capped)
                .find(|(c, _)| std::ptr::eq(*c, m));
            capped.is_some_and(|(_, whole)| *whole)
        };
        let mut skipped = Vec::new();
        let skip = &mut |why| skipped.push(why);
        let mut variants = self.variants(&set, &base, self.owner, &whole, skip);
        // A constructor's factories are in its arms' order, a later
        // argument's turning first.
        let place = |v: &Variant<'_>| {
            let of = set.iter().position(|m| std::ptr::eq(*m, v.member));
            let arm = |(p, a): (&Param, &Arg)| {
                let arms = self.gen.arms(p, v.whole, &self.cx, self.at);
                let arms = arms.unwrap_or_default();
                let same = |arm: &Arm| {
                    arm.ty == a.arm.ty
                        && matches!(arm.given, Given::Const(_))
                            == matches!(a.arm.given, Given::Const(_))
                };
                // A copy Rust derives is no arm of the parameter's, and
                // comes after them.
                arms.iter().position(same).unwrap_or(usize::MAX)
            };
            let arms: Vec<_> = v.member.params.iter().zip(&v.args).map(arm).collect();
            (of, arms)
        };
        variants.sort_by_cached_key(place);
        let mut out = Vec::new();
        for v in &variants {
            let of = |(_, m): &(&(usize, &Constructor<'_>), &Member)| std::ptr::eq(*m, v.member);
            let Some(((index, c), _)) = group.iter().zip(&callables).find(of) else {
                continue;
            };
            match self.factory(*index, c, v, private) {
                Ok(mut factory) => {
                    factory.variant = factory.suffix[branch.len()..].to_string();
                    out.push(factory)
                }
                Err(why) => skipped.push(why),
            }
        }
        skipped.iter().for_each(|why| self.not_bound(&base, why));
        out
    }

    /// The factory of the constructor `c` that the variant `v` of its
    /// parameters names and types.
    fn factory(
        &self,
        index: usize,
        c: &Constructor<'_>,
        v: &Variant<'_>,
        private: &mut Private,
    ) -> Result<Factory, Unbound> {
        let mut f = Factory {
            suffix: v.name.strip_prefix("new").unwrap_or(&v.name).to_string(),
            variant: String::new(),
            params: Vec::new(),
            taken: Vec::new(),
            calls: Vec::new(),
            inlined: Vec::new(),
            inlined_bullets: Vec::new(),
            inlined_documented: false,
            argument_bullets: Vec::new(),
            stated: {
                let features = crate::gates::feature_attr(&c.member.meta.attrs.feature);
                let deprecated = self.gen.deprecated(&c.member.meta);
                quote! { #features #deprecated }
            },
        };
        // A field's summary, its doc's first paragraph: the rest, and its
        // sections, are on its getter, and would break the list.
        // A doc that opens with a section has no summary.
        let bullet = |head: &str, doc: Option<&str>| {
            let summary = doc
                .and_then(|d| d.trim().split("\n\n").next())
                .filter(|s| !s.is_empty() && !s.starts_with('#'));
            match summary {
                Some(s) => format!("* {head} - {}", s.replace('\n', "\n  ")),
                None => format!("* {head}"),
            }
        };
        for (field, written) in &c.fills {
            let i = match written {
                Written::Constant(l) => {
                    let call = self.constant(field, l, private)?;
                    f.calls.push(quote! { inner.#call; });
                    let display = match l {
                        Literal::Str(s) => format!("\"{s}\""),
                        Literal::Int(n) => n.to_string(),
                        Literal::Float(n) => n.to_string(),
                        Literal::Bool(b) => b.to_string(),
                        Literal::Null => "null".to_string(),
                    };
                    let head = format!("`{}: {display}`", field.js);
                    f.inlined_documented |= field.doc.is_some();
                    f.inlined_bullets.push(bullet(&head, field.doc));
                    f.inlined.push(head);
                    continue;
                }
                Written::Argument(i) => *i,
            };
            let (arg, (_, p)) = (v.args.get(i).zip(c.args.get(i))).ok_or("factory arguments")?;
            let setter = self.argument(field, (p, arg), (index, v.whole), private)?;
            let Some(ty) = arg.arm.given.taken() else {
                // An arm that passes a constant only names the factory
                // (`new_with_null`).
                f.calls.push(quote! { inner.#setter(); });
                continue;
            };
            // The helpers' own local is `inner`, and a constant in scope
            // can't be a parameter's name.
            let name = match field.base.as_str() {
                "inner" => "inner_",
                base => base,
            };
            let name = (self.gen.names).param(&self.gen.rust_mod_at(self.at), name);
            let name = ident(&name);
            f.calls.push(quote! { inner.#setter(#name); });
            f.params.push((name, ty));
            f.taken.push(Param {
                name: field.base.clone(),
                ty: arg.arm.ty.clone(),
                ..(*p).clone()
            });
            if field.doc.is_some() {
                let head = format!("`{}`", field.base);
                f.argument_bullets.push(bullet(&head, field.doc));
            }
        }
        Ok(f)
    }

    /// What follows `new` in the name of `given` as an overload of
    /// `first`, which has its name.
    fn apart(&self, first: &Factory, given: &Factory) -> Option<String> {
        let base = format!("new{}", given.suffix);
        let of = |f: &Factory| {
            synthetic(
                MemberKind::Method(base.clone()),
                true,
                Vec::new(),
                f.taken.clone(),
            )
        };
        let (first, given) = (of(first), of(given));
        let variants = self.variants(&[&first, &given], &base, self.owner, &|_| true, &mut |_| ());
        let named = variants.iter().find(|v| std::ptr::eq(v.member, &given))?;
        named.name.strip_prefix("new").map(str::to_string)
    }

    /// The bound of each type parameter in a helper `impl`: the extern
    /// declaration's erased, and under mono what a setter's argument
    /// needs.
    fn helper_bounds(&self, members: &[&Member]) -> Vec<TokenStream> {
        let mono = self.gen.options.experimental_generic_mono;
        let sliced = |name: &str| {
            members.iter().any(|m| match (&m.kind, &m.params[..]) {
                (MemberKind::Set(_), [p]) => {
                    let written = match &p.ty {
                        Type::Nullable(t, _) => t,
                        t => t,
                    };
                    matches!(written, Type::Array(e) if **e == Type::named([name]))
                }
                _ => false,
            })
        };
        let bound = |p: &TypeParam| {
            let abi = match (mono, sliced(&p.name)) {
                (false, _) => quote! { ::wasm_bindgen::JsGeneric },
                (true, false) => quote! { ::wasm_bindgen::convert::IntoWasmAbi },
                (true, true) => quote! {
                    ::wasm_bindgen::convert::IntoWasmAbi + ::wasm_bindgen::convert::RefIntoWasmAbi
                },
            };
            Family::declared(self.family(), p, abi)
        };
        self.class.tparams.iter().map(bound).collect()
    }

    /// The instantiation a factory naming only `mentioned` makes: those
    /// parameters by name and the rest at their declared defaults. Its
    /// `impl` generics, and its arguments.
    fn open_instantiation(
        &self,
        mentioned: &[&str],
        bounds: &[TokenStream],
    ) -> (TokenStream, TokenStream) {
        let mut subst: HashMap<&str, Type> = HashMap::new();
        let (mut decl, mut args) = (Vec::new(), Vec::new());
        for (p, bound) in self.class.tparams.iter().zip(bounds) {
            if mentioned.contains(&p.name.as_str()) {
                let id = cased(Kind::Type, &p.name);
                decl.push(bound.clone());
                args.push(quote! { #id });
                continue;
            }
            let default = match Family::default(self.family(), p) {
                Some(d) => self.gen.symbols.absolute(d, &self.cx, &subst),
                None => Type::Any,
            };
            let element = self.family().is_some_and(|f| f.param == p.name);
            let lowered = self.gen.default_arg(&default, element, &self.cx, self.at);
            args.push(lowered.unwrap_or_else(|_| quote! { JsValue }));
            subst.insert(&p.name, default.clone());
        }
        let decl = match decl.is_empty() {
            true => quote! {},
            false => quote! { <#(#decl),*> },
        };
        (decl, quote! { <#(#args),*> })
    }

    fn emit<'m>(
        &self,
        members: &[&'m Member],
        declared: usize,
        setters: Vec<Setter<'m>>,
    ) -> TokenStream {
        let c = self.class;
        let fields = self.fields(members, declared, setters);
        let mut constructors: Vec<Constructor<'_>> = Vec::new();
        for m in c.members.iter().filter(|m| is_object_new(m)) {
            match self.constructor(m, &fields) {
                Ok(constructor) => constructors.push(constructor),
                Err(why) => self.not_bound("new", &why),
            }
        }
        let filled = |f: &Field<'_>| {
            let fills = |c: &Constructor<'_>| c.fills.iter().any(|(g, _)| g.js == f.js);
            constructors.iter().all(fills)
        };
        // A builder sets what a constructor leaves unset: without any
        // such field it would carry `build()` alone.
        let optional: Vec<&Field<'_>> =
            (fields.iter().filter(|f| f.writable && !filled(f))).collect();
        let build = !optional.is_empty();

        // The constructors of a branch that fill the same constants are
        // the overloads of one factory.
        let mut groups: Vec<Vec<(usize, &Constructor<'_>)>> = Vec::new();
        for (i, c) in constructors.iter().enumerate() {
            let same = |g: &&mut Vec<(usize, &Constructor<'_>)>| {
                g[0].1.name == c.name && g[0].1.constants() == c.constants()
            };
            match groups.iter_mut().find(same) {
                Some(group) => group.push((i, c)),
                None => groups.push(vec![(i, c)]),
            }
        }
        let mut private = Private::default();
        // What fills a field without a setter has its own, each arm's.
        for f in fields.iter().filter(|f| !f.writable) {
            for (index, c) in constructors.iter().enumerate() {
                if let Some((_, p)) = c.args.iter().find(|(g, _)| g.js == f.js) {
                    let _ = self.fills(f, p, (index, false), &mut private);
                }
            }
        }
        let mut factories: Vec<Factory> = Vec::new();
        // The names of the constructors that aren't bound are theirs
        // still.
        let mut unbound: Vec<String> = Vec::new();
        for group in &groups {
            let made = self.factories(group, &mut private);
            if made.is_empty() {
                unbound.push(group[0].1.name.map(branch).unwrap_or_default());
            }
            for mut f in made {
                let taken = |suffix: &str| {
                    let named = |g: &Factory| g.suffix == suffix;
                    factories.iter().any(named) || unbound.iter().any(|u| u == suffix)
                };
                // A constructor whose name an earlier one has is named
                // for the constants it fills (`new_auto`).
                if taken(&f.suffix) {
                    let constants = group[0].1.constants();
                    let words = constants.into_iter().map(|(_, l)| literal_word(l));
                    let constants: String = words.map(|w| format!("_{w}")).collect();
                    f.suffix = format!("{constants}{}", f.variant);
                }
                // One still taken is told from the factory that has the
                // name as an overload of it is (`new_1_with_maybe`).
                let first = factories.iter().find(|g| g.suffix == f.suffix);
                if let Some(apart) = first.and_then(|g| self.apart(g, &f)) {
                    f.suffix = apart;
                }
                match taken(&f.suffix) {
                    true => {
                        self.not_bound(&format!("new{}", f.suffix), "a factory named as another")
                    }
                    false => factories.push(f),
                }
            }
        }
        if factories.is_empty() && !build {
            return quote! {};
        }

        let generic = !c.tparams.is_empty();
        let path = self.path;
        let loc = self.at.loc(&c.name);
        let id = self.gen.type_ident(&loc);
        let name = self.gen.type_name(&loc);
        let builder = format!("{name}Builder");
        // A type declared beside it under that name keeps it.
        let module = self.gen.rust_mod_at(self.at);
        let builder = match self.gen.names.declares(&module, &builder) {
            true => format_ident!("{builder}_"),
            false => ident(&builder),
        };
        let ids: Vec<syn::Ident> = c
            .tparams
            .iter()
            .map(|p| cased(Kind::Type, &p.name))
            .collect();
        let args = match generic {
            true => quote! { <#(#ids),*> },
            false => quote! {},
        };
        let bounds = self.helper_bounds(members);
        let decl = match generic {
            true => quote! { <#(#bounds),*> },
            false => quote! {},
        };
        let typed = |name: String, open: bool| match open {
            true => format_ident!("{name}_typed"),
            false => format_ident!("{name}"),
        };

        let (mut news, mut builders) = (Vec::new(), Vec::new());
        // The plain factories of each open instantiation, by the type
        // parameters its arguments name.
        let mut open_impls: Vec<(Vec<&str>, Vec<TokenStream>)> = Vec::new();
        let mut bare = false;
        for f in &factories {
            bare |= f.suffix.is_empty() && f.params.is_empty();
            let mut views = Vec::new();
            let params = f.params.iter().zip(&f.taken).map(|((arg, ty), p)| {
                let view = self.gen.typed_array_of(&p.ty, &self.cx, &mut views);
                let ty = view.unwrap_or_else(|| ty.clone());
                quote! { #arg: #ty }
            });
            let params: Vec<TokenStream> = params.collect();
            let params = quote! { #(#params),* };
            let (views, abi) = self.gen.typed_array_generics(&views);
            let passed: Vec<&syn::Ident> = f.params.iter().map(|(arg, _)| arg).collect();
            let named = |p: &&TypeParam| f.params.iter().any(|(_, ty)| names(ty, &p.name));
            let mentioned: Vec<&str> = (c.tparams.iter().filter(named))
                .map(|p| p.name.as_str())
                .collect();
            // A factory whose arguments leave a type parameter open makes
            // the default instantiation, and its `_typed` twin any other.
            let open = mentioned.len() < c.tparams.len();
            let new = typed(format!("new{}", f.suffix), open);
            let start = typed(format!("builder{}", f.suffix), open);
            let (new_doc, builder_doc) = (
                f.doc("Construct", &format!("Construct a new [`{name}`].")),
                f.doc(
                    "Start a builder",
                    &format!("Start building a new [`{name}`]."),
                ),
            );
            let calls = &f.calls;
            let made = quote! { JsCast::unchecked_into(js_sys::Object::new()) };
            let mut plain = Vec::new();
            if open {
                let plain_new = typed(format!("new{}", f.suffix), false);
                plain.push(quote! {
                    #new_doc
                    pub fn #plain_new #views (#params) -> Self #abi {
                        Self::#new(#(#passed),*)
                    }
                });
            }
            if build {
                let body = match calls.is_empty() {
                    true => quote! { #builder { inner: #made } },
                    false => quote! {
                        let inner: #path = #made;
                        #(#calls)*
                        #builder { inner }
                    },
                };
                builders.push(quote! {
                    #builder_doc
                    pub fn #start #views (#params) -> #builder #args #abi {
                        #body
                    }
                });
                news.push(quote! {
                    #new_doc
                    pub fn #new #views (#params) -> #path #abi {
                        Self::#start(#(#passed),*).build()
                    }
                });
                if open {
                    let (_, args) = self.open_instantiation(&mentioned, &bounds);
                    let plain_start = typed(format!("builder{}", f.suffix), false);
                    plain.push(quote! {
                        #builder_doc
                        pub fn #plain_start #views (#params) -> #builder #args #abi {
                            Self::#start(#(#passed),*)
                        }
                    });
                }
            } else {
                let body = match calls.is_empty() {
                    true => made,
                    false => quote! {
                        let inner: #path = #made;
                        #(#calls)*
                        inner
                    },
                };
                news.push(quote! {
                    #new_doc
                    pub fn #new #views (#params) -> #path #abi {
                        #body
                    }
                });
            }
            if open {
                match open_impls.iter_mut().find(|(m, _)| *m == mentioned) {
                    Some((_, fns)) => fns.extend(plain),
                    None => open_impls.push((mentioned, plain)),
                }
            }
        }
        let open_impls = open_impls.iter().map(|(mentioned, fns)| {
            let (decl, args) = self.open_instantiation(mentioned, &bounds);
            quote! {
                impl #decl #id #args {
                    #(#fns)*
                }
            }
        });
        let default = bare.then(|| {
            let new = typed("new".into(), generic);
            quote! {
                impl #decl Default for #path {
                    fn default() -> Self {
                        Self::#new()
                    }
                }
            }
        });
        let struct_decl = match (generic, self.gen.options.experimental_generic_mono) {
            (false, _) => quote! {},
            (true, true) => quote! { <#(#ids),*> },
            (true, false) => decl.clone(),
        };
        // A builder method per binding of an optional field's setters,
        // named as the getter is with the setter's own suffix.
        let mut methods = Vec::new();
        for f in &optional {
            for setter in &f.setters {
                // The builder has no methods of its own to avoid, so it
                // follows the getter's name, with the setter's suffix.
                let method = match setter.name == f.setter {
                    true => ident(&public(&f.base)),
                    false => fn_ident(setter.name.strip_prefix("set_").unwrap_or(&setter.name)),
                };
                let mut views = Vec::new();
                let given = |a: &Arg| {
                    let ty = a.arm.given.taken()?;
                    let view = self.gen.typed_array_of(&a.arm.ty, &self.cx, &mut views);
                    Some((cased(Kind::Value, &a.name), view.unwrap_or(ty)))
                };
                let (pats, tys): (Vec<_>, Vec<_>) =
                    setter.variant.args.iter().filter_map(given).unzip();
                let (views, abi) = self.gen.typed_array_generics(&views);
                let call = match self.write(f, setter, &mut private) {
                    Ok(call) => call,
                    Err(why) => {
                        self.not_bound(&method.to_string(), &why);
                        continue;
                    }
                };
                // As the setter it calls is.
                let deprecated = self.gen.deprecated(&setter.variant.member.meta);
                let doc = doc(&f.doc.map(str::to_string));
                methods.push(quote! {
                    #doc
                    #deprecated
                    pub fn #method #views (self, #(#pats: #tys),*) -> Self #abi {
                        self.inner.#call(#(#pats),*);
                        self
                    }
                });
            }
        }
        let private = (!private.items.is_empty()).then(|| {
            let items = private.items.iter().map(|(_, item)| item);
            let block = self.gen.extern_block(self.at, quote! { #(#items)* });
            let wrappers = crate::wrappers::impls(&private.wrappers, &id, path, &struct_decl);
            quote! { #block #wrappers }
        });
        let factories = (!factories.is_empty()).then(|| {
            quote! {
                impl #decl #path {
                    #(#news)*
                    #(#builders)*
                }
            }
        });
        if !build {
            return quote! { #factories #(#open_impls)* #default #private };
        }

        let struct_doc = doc(&Some(format!(
            "Builds a new [`{name}`]: set its optional fields, then [`build`](Self::build) it."
        )));
        let build_doc = doc(&Some(format!("The [`{name}`] built.")));
        quote! {
            #factories
            #(#open_impls)*
            #default
            #private
            #struct_doc
            pub struct #builder #struct_decl {
                inner: #path,
            }
            impl #decl #builder #args {
                #(#methods)*
                #build_doc
                pub fn build(self) -> #path {
                    self.inner
                }
            }
            impl #decl From<#path> for #builder #args {
                fn from(inner: #path) -> Self {
                    Self { inner }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, GenerateOptions};

    fn erased(ir: &str) -> String {
        rust(&format!("ir 1;\n{ir}"), &GenerateOptions::new())
    }

    fn mono(ir: &str) -> String {
        let options = GenerateOptions::new().experimental_generic_mono(true);
        rust(&format!("ir 1;\n{ir}"), &options)
    }

    #[track_caller]
    fn has(out: &str, items: &[&str]) {
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        for item in items {
            assert!(flat(out).contains(&flat(item)), "no `{item}` in:\n{out}");
        }
    }

    #[test]
    fn a_builder_is_named_as_its_type_is_declared() {
        let out = erased(
            "@js(name = \"I8\") interface I8_ { @js(object = { a = a }) new(a: f64?);
             get a(): f64?; set a(value: f64); }
             interface Map { @js(object = { a = a }) new(a: f64?);
             get a(): f64?; set a(value: f64); }",
        );
        has(
            &out,
            &[
                "pub type I8;",
                "pub struct I8Builder { inner: I8, }",
                "pub type Map_;",
                "pub struct MapBuilder { inner: Map_, }",
            ],
        );
    }

    #[test]
    fn a_builder_named_as_a_type_beside_it_is_moved_aside() {
        let out = erased(
            "interface Options { @js(object) new();
             get builder(): OptionsBuilder?; set builder(value: OptionsBuilder); }
             enum OptionsBuilder { @js(\"a\") A; @js(\"b\") B; }",
        );
        has(
            &out,
            &[
                "pub enum OptionsBuilder {",
                "pub struct OptionsBuilder_ { inner: Options, }",
                "pub fn builder() -> OptionsBuilder_ {",
            ],
        );
    }

    #[test]
    fn required_fields_are_arguments_and_the_rest_chain() {
        let out = erased(
            "interface Message { @js(object = { from = from, to = to }) new(from: str, to: str);
             get from(): str; set from(value: str); get to(): str; set to(value: str);
             get text(): str?; set text(value: str); }",
        );
        has(
            &out,
            &[
                "impl Message { #[doc = \" Construct a new [`Message`].\"] pub fn new(from: &str, to: &str) -> Message { Self::builder(from, to).build() }",
                "#[doc = \" Start building a new [`Message`].\"] pub fn builder(from: &str, to: &str) -> MessageBuilder {
                    let inner: Message = JsCast::unchecked_into(js_sys::Object::new());
                    inner.set_from(from); inner.set_to(to); MessageBuilder { inner } }",
                "#[doc = \" Builds a new [`Message`]: set its optional fields, then [`build`](Self::build) it.\"] pub struct MessageBuilder { inner: Message, }",
                "impl MessageBuilder { pub fn text(self, val: &str) -> Self { self.inner.set_text(val); self }
                    #[doc = \" The [`Message`] built.\"] pub fn build(self) -> Message { self.inner } }",
                "impl From<Message> for MessageBuilder { fn from(inner: Message) -> Self { Self { inner } } }",
            ],
        );
        assert!(!out.contains("impl Default"), "{out}");
    }

    #[test]
    fn a_constant_is_no_field_of_a_dictionary() {
        let dictionary = |of_base: &str, of_init: &str| {
            let ir = format!(
                "interface Base {{ {of_base} get a(): str?; set a(value: str); }}
                 interface Init extends Base {{ @js(object) new(); {of_init}
                 get status(): f64?; set status(value: f64); }}"
            );
            (erased(&ir), mono(&ir))
        };
        let (erased, mono) = dictionary("static const A: u8 = 1;", "static const STATUS: u8 = 2;");
        let (plain_erased, plain_mono) = dictionary("", "");
        let constants = [
            "impl Base {\n    pub const A: u8 = 1;\n}\n",
            "impl Init {\n    pub const STATUS: u8 = 2;\n}\n",
        ];
        for (out, plain) in [(erased, plain_erased), (mono, plain_mono)] {
            has(&out, &constants);
            let rest = constants.iter().fold(out, |out, c| out.replace(c, ""));
            assert_eq!(rest, plain);
        }
    }

    #[test]
    fn a_write_a_setter_catches_is_through_a_private_one_that_does_not() {
        let ir = "enum RangeErr { @js(instance = RangeError) RangeError(Str); @fallback Error(Str); }
             interface Base { @js(object) new(); get id(): str?; set id(value: str) throws RangeErr; }
             interface Init extends Base { @js(object = { kind = \"user\", name = name }) new(name: str);
             get kind(): str; set kind(value: str) throws RangeErr;
             get name(): str; set name(value: str) throws RangeErr;
             get text(): str?; set text(value: str) throws;
             get held(): Base?; set held(value: Base!) throws; }";
        let private = |js: &str, ty: &str| {
            format!("#[wasm_bindgen(method, setter, js_name = \"{js}\")] fn set_{js}_uncaught(this: &Init, val: {ty});")
        };
        let out = erased(ir);
        has(
            &out,
            &[
                "pub fn set_name(this: &Init, val: &str) -> Result<(), RangeError>;",
                "pub fn set_id(this: &Base, val: &str) -> Result<(), RangeError>;",
                &private("kind", "&str"),
                &private("name", "&str"),
                &private("id", "&str"),
                "inner.set_kind_uncaught(\"user\"); inner.set_name_uncaught(name); InitBuilder { inner }",
                "pub fn id(self, val: &str) -> Self { self.inner.set_id_uncaught(val); self }",
                "pub fn set_text(this: &Init, val: &str) -> Result<(), JsValue>;",
                &private("text", "&str"),
                "pub fn text(self, val: &str) -> Self { self.inner.set_text_uncaught(val); self }",
                "pub fn set_held_with_null(&self) -> Result<(), JsValue> {",
                "pub fn held_with_null(self) -> Self { self.inner.set_held_with_null_uncaught(); self }",
            ],
        );
        assert_eq!(out.matches("fn set_name_uncaught").count(), 1, "{out}");
        assert!(!out.contains("throw_val"), "{out}");
        // No error is made of what a write throws: `E` is only ever
        // `From<JsValue>`.
        let options = GenerateOptions::new();
        let out = rust(
            &format!("ir 1;\n{ir}"),
            &options.error_type("crate::CaughtError"),
        );
        has(
            &out,
            &[
                "pub fn set_text(this: &Init, val: &str) -> Result<(), crate::CaughtError>;",
                &private("text", "&str"),
                "pub fn text(self, val: &str) -> Self { self.inner.set_text_uncaught(val); self }",
                "pub fn set_held_with_null(&self) -> Result<(), crate::CaughtError> {",
                "#[wasm_bindgen(method, setter, js_name = \"held\")] fn __set_held_with_null_uncaught(this: &Init, val: &::wasm_bindgen::JsValue);",
                "fn set_held_with_null_uncaught(&self) { self.__set_held_with_null_uncaught(&::wasm_bindgen::JsValue::NULL) }",
                "pub fn held_with_null(self) -> Self { self.inner.set_held_with_null_uncaught(); self }",
            ],
        );
        assert!(
            !out.contains("throw_val") && !out.contains(".into()"),
            "{out}"
        );
    }

    #[test]
    fn a_private_setter_is_named_apart_from_the_type_s_own() {
        let options = GenerateOptions::new();
        let out = rust(
            "ir 1;\ninterface Init { @js(object = { a_uncaught = a }) new(a: f64);
             get a_uncaught(): f64; get a(): f64?; set a(value: f64) throws;
             get b(): f64?; set b(value: f64) throws; set_b_uncaught(): f64;
             get c(): f64?; set c(value: f64) throws;
             get set_c_uncaught(): f64?; set set_c_uncaught(value: f64); }",
            &options,
        );
        has(
            &out,
            &[
                "#[wasm_bindgen(method, setter)] fn set_a_uncaught(this: &Init, val: f64);",
                "#[wasm_bindgen(method, setter, js_name = \"a\")] fn set_a_uncaught_2(this: &Init, val: f64);",
                "pub fn a(self, val: f64) -> Self { self.inner.set_a_uncaught_2(val); self }",
                "pub fn set_b_uncaught(this: &Init) -> f64;",
                "#[wasm_bindgen(method, setter, js_name = \"b\")] fn set_b_uncaught_2(this: &Init, val: f64);",
                "pub fn b(self, val: f64) -> Self { self.inner.set_b_uncaught_2(val); self }",
                "pub fn set_c_uncaught(this: &Init) -> Option<f64>;",
                "#[wasm_bindgen(method, setter, js_name = \"c\")] fn set_c_uncaught_2(this: &Init, val: f64);",
                "pub fn c(self, val: f64) -> Self { self.inner.set_c_uncaught_2(val); self }",
            ],
        );
    }

    #[test]
    fn a_dictionary_requiring_nothing_is_default() {
        let out = erased(
            "interface Init { @js(object) new(); get status(): f64?; set status(value: f64); }",
        );
        has(
            &out,
            &[
                "pub fn new() -> Init { Self::builder().build() }",
                "pub fn builder() -> InitBuilder { InitBuilder { inner: JsCast::unchecked_into(js_sys::Object::new()), } }",
                "impl Default for Init { fn default() -> Self { Self::new() } }",
            ],
        );
    }

    #[test]
    fn without_an_optional_field_there_is_no_builder() {
        let out = erased(
            "interface Point { @js(object = { x = x }) new(x: f64); get x(): f64; set x(value: f64); }
             interface Empty { @js(object) new(); }",
        );
        has(
            &out,
            &[
                "impl Point { #[doc = \" Construct a new [`Point`].\"] pub fn new(x: f64) -> Point {
                    let inner: Point = JsCast::unchecked_into(js_sys::Object::new()); inner.set_x(x); inner } }",
                "impl Empty { #[doc = \" Construct a new [`Empty`].\"] pub fn new() -> Empty { JsCast::unchecked_into(js_sys::Object::new()) } }",
            ],
        );
        assert!(!out.contains("Builder"), "{out}");
    }

    #[test]
    fn an_argument_that_can_be_absent_is_the_builders() {
        let out = erased(
            "interface Keep { @js(object = { a = a, b = b }) new(a: str, b: str?);
             get a(): str; set a(value: str); get b(): str?; set b(value: str); }",
        );
        has(
            &out,
            &[
                "pub fn new(a: &str) -> Keep",
                "pub fn b(self, val: &str) -> Self",
            ],
        );
    }

    #[test]
    fn a_constant_goes_through_the_setter_of_its_primitive() {
        let out = erased(
            "interface User { @js(object = { kind = \"user\", level = -3, on = true, tag = \"t\", gone = null })
             new();
             /// What it is.
             get kind(): str; set kind(value: str); get level(): f64; set level(value: f64);
             get on(): bool; set on(value: bool); get tag(): Tag; set tag(value: Tag); get gone(): str!; }
             enum Tag { @js(\"t\") T; }",
        );
        has(
            &out,
            &[
                "inner.set_kind(\"user\"); inner.set_level(-3.0); inner.set_on(true);
                 inner.set_tag_t(); inner.__set_gone_null(&::wasm_bindgen::JsValue::NULL);",
                "#[wasm_bindgen(method, setter, js_name = \"tag\")] fn __set_tag_t(this: &User, val: &str);",
                "pub fn set_tag(this: &User, val: Tag);",
                "#[wasm_bindgen(method, setter, js_name = \"gone\")]
                 fn __set_gone_null(this: &User, val: &::wasm_bindgen::JsValue);",
                "#[doc = \" Construct with `kind: \\\"user\\\"`, `level: -3`, `on: true`, `tag: \\\"t\\\"` and `gone: null`.\"]
                 #[doc = \"\"] #[doc = \" ## Inlined fields\"] #[doc = \"\"]
                 #[doc = \" * `kind: \\\"user\\\"` - What it is.\"] #[doc = \" * `level: -3`\"]",
            ],
        );
    }

    #[test]
    fn a_readonly_field_is_filled_through_a_private_setter() {
        let out = erased(
            "interface Info { @js(object = { id = id, type = type }) new(id: str, type: f64);
             /// Its key.
             get id(): str; get type(): f64; set type(value: f64); get note(): str?; }",
        );
        has(
            &out,
            &[
                "#[doc = \" * `id` - Its key.\"] pub fn new(id: &str, r#type: f64) -> Info {
                    let inner: Info = JsCast::unchecked_into(js_sys::Object::new());
                    inner.set_id(id); inner.set_type(r#type); inner }",
                "extern \"C\" { #[wasm_bindgen(method, setter)] fn set_id(this: &Info, val: &str); }",
            ],
        );
        assert!(!out.contains("Builder"), "{out}");
    }

    #[test]
    fn a_branch_names_its_factory() {
        let out = erased(
            "interface Shape { @js(object = { kind = \"circle\", r = r }) new circle(r: f64);
             @js(object = { kind = 200 }) new \"200\"(); @js(object = { kind = -1 }) new \"-1\"();
             get kind(): str; get r(): f64?; set r(value: f64); }",
        );
        has(
            &out,
            &[
                "pub fn new_circle(r: f64) -> Shape { Self::builder_circle(r).build() }",
                "pub fn new_200() -> Shape { Self::builder_200().build() }",
                "pub fn builder_neg_1() -> ShapeBuilder {
                    let inner: Shape = JsCast::unchecked_into(js_sys::Object::new());
                    inner.__set_kind_f64(-1.0); ShapeBuilder { inner } }",
                "pub fn r(self, val: f64) -> Self",
            ],
        );
        assert!(!out.contains("impl Default"), "{out}");
    }

    #[test]
    fn a_name_an_earlier_constructor_has_is_told_by_the_constants() {
        let out = erased(
            "interface Digits { @js(object = { digits = digits }) new(digits: f64);
             @js(object = { digits = \"auto\" }) new(); get digits(): f64; set digits(value: f64); }
             interface Later { @js(object = { m = m }) new(m: fn()); @js(object = { m = true }) new(); get m(): bool; }",
        );
        has(
            &out,
            &[
                "pub fn new(digits: f64) -> Digits",
                "pub fn new_auto() -> Digits",
                "pub fn new_true() -> Later",
            ],
        );
        assert!(!out.contains("impl Default"), "{out}");
    }

    #[test]
    fn a_constant_names_a_factory_by_its_words() {
        let out = erased(
            "interface Retries { @js(object = { delay = delay }) new(delay: str);
             @js(object = { delay = \"[dynamic]\" }) new(); get delay(): str; set delay(value: str); }
             interface Kind { @js(object = { of = of }) new(of: f64);
             @js(object = { of = \"text/plain\" }) new(); get of(): f64; set of(value: f64); }",
        );
        has(
            &out,
            &[
                "pub fn new_dynamic() -> Retries",
                "pub fn new_text_plain() -> Kind",
            ],
        );
    }

    #[test]
    fn a_factory_that_leaves_a_parameter_open_has_a_typed_twin() {
        let ir = "interface Holder<T, U = Str> { @js(object = { value = value }) new(value: T);
                  get value(): T; set value(value: T); get other(): U?; set other(value: U);
                  get list(): arr<T>?; set list(value: arr<T>); }
                  interface Bag<T> { @js(object) new(); get item(): T?; set item(value: T); }";
        has(
            &erased(ir),
            &[
                "impl<T: ::wasm_bindgen::JsGeneric, U: ::wasm_bindgen::JsGeneric> Holder<T, U> {
                    #[doc = \" Construct a new [`Holder`].\"] pub fn new_typed(value: &T) -> Holder<T, U> { Self::builder_typed(value).build() }",
                "impl<T: ::wasm_bindgen::JsGeneric> Holder<T, JsString> {
                    #[doc = \" Construct a new [`Holder`].\"] pub fn new(value: &T) -> Self { Self::new_typed(value) }
                    #[doc = \" Start building a new [`Holder`].\"] pub fn builder(value: &T) -> HolderBuilder<T, JsString> { Self::builder_typed(value) } }",
                "pub struct HolderBuilder<T: ::wasm_bindgen::JsGeneric, U: ::wasm_bindgen::JsGeneric> {",
                "impl Bag<JsValue> { #[doc = \" Construct a new [`Bag`].\"] pub fn new() -> Self { Self::new_typed() }",
                "impl<T: ::wasm_bindgen::JsGeneric> Default for Bag<T> { fn default() -> Self { Self::new_typed() } }",
            ],
        );
        has(
            &mono(ir),
            &[
                "T: ::wasm_bindgen::convert::IntoWasmAbi + ::wasm_bindgen::convert::RefIntoWasmAbi,
                 U: ::wasm_bindgen::convert::IntoWasmAbi, > Holder<T, U> {
                    #[doc = \" Construct a new [`Holder`].\"] pub fn new_typed(value: T) -> Holder<T, U>",
                "impl<T: ::wasm_bindgen::convert::IntoWasmAbi + ::wasm_bindgen::convert::RefIntoWasmAbi>
                    Holder<T, String> {",
                "pub struct HolderBuilder<T, U> { inner: Holder<T, U>, }",
                "pub fn other(self, val: U) -> Self",
            ],
        );
    }

    #[test]
    fn a_dictionary_sets_its_parents_fields() {
        let out = erased(
            "interface Base { get a(): str?; set a(value: str); }
             interface Side<T> { get s(): T?; set s(value: T); }
             interface Child extends Base, Side<F64> { @js(object) new(); get c(): f64?; set c(value: f64); }",
        );
        has(
            &out,
            &[
                "extends = Base , extends = Side < Number > , extends = Object ,",
                "pub fn s(this: &Child) -> Option<f64>;",
                "pub fn set_s(this: &Child, val: f64);",
                "impl ChildBuilder { pub fn a(self, val: &str) -> Self { self.inner.set_a(val); self }
                    pub fn s(self, val: f64) -> Self { self.inner.set_s(val); self }
                    pub fn c(self, val: f64) -> Self { self.inner.set_c(val); self }",
            ],
        );
        assert!(!out.contains("pub fn a(this: &Child)"), "{out}");
    }

    #[test]
    fn the_arms_of_an_argument_are_factories_a_later_one_turning_first() {
        let out = erased(
            "enum Value { Text(str); Number(f64); }
             interface Pair { @js(object = { a = a, b = b }) new(a: Value, b: str!);
             get a(): Value; set a(value: Value); get b(): str!; set b(value: str!); }",
        );
        let order = [
            "new(",
            "new_with_null(",
            "new_with_f64(",
            "new_with_f64_and_null(",
        ];
        let at = order.map(|name| out.find(&format!("pub fn {name}")).expect(name));
        assert!(at.is_sorted(), "{at:?} in:\n{out}");
        has(
            &out,
            &["pub fn new_with_f64_and_null(a: f64) -> Pair {
                let inner: Pair = JsCast::unchecked_into(js_sys::Object::new());
                inner.set_a_with_f64(a); inner.set_b_with_null(); inner }"],
        );
    }

    #[test]
    fn past_the_limit_each_argument_is_its_first_arm() {
        let fields: Vec<String> = (0..7).map(|i| format!("f{i}")).collect();
        let fill: Vec<String> = fields.iter().map(|f| format!("{f} = {f}")).collect();
        let params: Vec<String> = fields.iter().map(|f| format!("{f}: str!")).collect();
        let members: Vec<String> = (fields.iter())
            .map(|f| format!("get {f}(): str!; set {f}(value: str!);"))
            .collect();
        let out = erased(&format!(
            "interface Wide {{ @js(object = {{ {} }}) new({}); {} }}",
            fill.join(", "),
            params.join(", "),
            members.join(" ")
        ));
        has(&out, &["pub fn new(f0: &str, f1: &str,"]);
        assert!(!out.contains("pub fn new_with"), "{out}");
    }

    #[test]
    fn past_the_limit_an_argument_of_an_enum_takes_it_whole() {
        let fields = ["a", "b", "c", "d"];
        let fill: Vec<String> = fields.iter().map(|f| format!("{f} = {f}")).collect();
        let params: Vec<String> = fields.iter().map(|f| format!("{f}: V")).collect();
        let members: Vec<String> = (fields.iter())
            .map(|f| format!("get {f}(): V; set {f}(value: V);"))
            .collect();
        let ir = format!(
            "ir 1;\nenum V {{ Text(str); Number(f64); Flag(bool); }}\n\
             interface Wide {{ @js(object = {{ {} }}) new({}); {} }}",
            fill.join(", "),
            params.join(", "),
            members.join(" ")
        );
        let out = rust(&ir, &GenerateOptions::new());
        has(
            &out,
            &[
                "pub fn new(a: &V, b: &V, c: &V, d: &V) -> Wide {",
                "inner.set_a(a);",
                "pub fn set_a(this: &Wide, val: &V);",
                "pub fn set_a_with_str(this: &Wide, val: &str);",
                "pub fn set_a_with_f64(this: &Wide, val: f64);",
            ],
        );
        assert!(!out.contains("pub fn new_with"), "{out}");
        let said = crate::warnings(&ir, &GenerateOptions::new());
        let limit = "dictionary `Wide`: its factory's arguments expand to 81 factories (above the \
                     64-binding limit), so each is taken as one type, an enum whole";
        assert_eq!(said, limit);
    }

    #[test]
    fn an_argument_is_named_as_its_getter_apart_from_the_helpers_local() {
        let out = erased(
            "interface Reserved { @js(object = { new = new, inner = inner }) new(new: str, inner: str);
             get new(): str; set new(value: str); get inner(): str; set inner(value: str);
             get build(): bool?; set build(value: bool); }",
        );
        has(
            &out,
            &[
                "pub fn builder(new_: &str, inner_: &str) -> ReservedBuilder {",
                "inner.set_new(new_); inner.set_inner(inner_);",
                "pub fn build_(self, val: bool) -> Self { self.inner.set_build(val); self }",
            ],
        );
    }

    #[test]
    fn an_argument_spelled_as_a_constant_in_scope_is_respelled() {
        let out = erased(
            "const \"値\": u8 = 1;\nnamespace ns {
             interface Init { @js(object = { \"値\" = v }) new(v: str);
             get \"値\"(): str; set \"値\"(value: str); } }",
        );
        has(
            &out,
            &[
                "pub const 値: u8 = 1;",
                "pub fn new(値_: &str) -> Init {",
                "inner.set_値(値_);",
            ],
        );
    }

    #[test]
    fn an_argument_is_respelled_as_the_identifier_it_is_written_as() {
        let out = erased(
            "namespace P { const _1: f64 = 1;
             interface Req { @js(object = { _1 = _1 }) new(_1: str);
             get _1(): str; set _1(value: str); } }",
        );
        has(
            &out,
            &[
                "pub const _1: f64 = 1.0;",
                "pub fn new(_1_: &str) -> Req {",
                "inner.set_1(_1_);",
            ],
        );
    }

    #[test]
    fn erased_a_first_parent_is_read_at_its_defaults() {
        let ir = "enum Units { @js(\"a\") A; @js(\"b\") B; }
             interface Step<S> { type Plural = match S { str => Units, f64 => \"a\" };
             @js(object) new(); get step(): S?; set step(value: S);
             get unit(): Plural?; set unit(value: Plural); }
             interface Minute extends Step<f64> { @js(object) new(); }";
        has(
            &erased(ir),
            &["impl MinuteBuilder { pub fn step(self, val: &JsValue) -> Self {"],
        );
        has(
            &mono(ir),
            &["impl MinuteBuilder { pub fn step(self, val: f64) -> Self {"],
        );
    }

    #[test]
    fn a_literal_a_setter_writes_is_its_constant() {
        let out = erased(
            "enum Digits { @js(\"auto\") Auto; Number(f64); }
             interface Options { @js(object) new(); get digits(): Digits?;
             set digits(value: f64); @js(name = \"digits\", args = (\"auto\")) set digitsAuto(); }",
        );
        has(
            &out,
            &[
                "pub fn set_digits(this: &Options, val: f64);",
                "pub fn set_digits_auto(&self) { self.__set_digits_auto(\"auto\") }",
                "pub fn digits(self, val: f64) -> Self { self.inner.set_digits(val); self }",
                "pub fn digits_auto(self) -> Self { self.inner.set_digits_auto(); self }",
            ],
        );
    }

    #[test]
    fn an_argument_is_the_enum_of_its_own_literals() {
        let out = erased(
            "enum Mode { @js(\"x\") X; @js(\"y\") Y; }
             enum ModeOrBool { Bool(bool); @js(\"x\") X; @js(\"y\") Y; }
             interface Toggle { @js(object = { mode = mode }) new(mode: Mode);
             @js(object = { mode = true }) new(); get mode(): ModeOrBool;
             set mode(value: Mode); @js(name = \"mode\", args = (true)) set modeTrue(); }",
        );
        has(
            &out,
            &[
                "pub fn set_mode(this: &Toggle, val: Mode);",
                "pub fn set_mode_true(&self) { self.__set_mode_true(true) }",
                "pub fn new(mode: Mode) -> Toggle {
                    let inner: Toggle = JsCast::unchecked_into(js_sys::Object::new());
                    inner.set_mode(mode); inner }",
            ],
        );
    }

    #[test]
    fn an_enum_of_literals_is_written_as_itself() {
        let out = erased(
            "enum Code { @js(\"x\") X; @js(\"y\") Y; }
             enum CodeOrNumber { @js(\"x\") X; @js(\"y\") Y; Number(f64); }
             interface Boxed { @js(object) new();
             get code(): CodeOrNumber?; set code(value: Code); }",
        );
        has(&out, &["pub fn set_code(this: &Boxed, val: Code);"]);
    }

    #[test]
    fn an_inherited_setter_is_named_as_its_parent_names_it() {
        let out = erased(
            "namespace NS { class A {} class B {} enum Either { A(A); B(B); }
             interface P { @js(object) new(); get x(): Either?; set x(value: A); set x(value: B); } }
             interface Q extends NS.P { @js(object) new(); }",
        );
        has(
            &out,
            &[
                "pub fn set_x_with_b(this: &P, val: &B);",
                "pub fn x_with_b(self, val: &ns::B) -> Self { self.inner.set_x_with_b(val); self }",
            ],
        );
    }

    #[test]
    fn a_readonly_field_has_one_private_setter_of_every_type_written() {
        let out = erased(
            "class A {} class B {} enum Either { A(A); B(B); }
             interface Item { @js(object = { event = event }) new(event: A);
             @js(object = { event = event }) new(event: B); get event(): Either; }",
        );
        has(
            &out,
            &[
                "pub fn new(event: &A) -> Item {",
                "inner.set_event(event);",
                "pub fn new_with_b(event: &B) -> Item {",
                "inner.set_event_with_b(event);",
                "fn set_event(this: &Item, val: &A);",
                "fn set_event_with_b(this: &Item, val: &B);",
            ],
        );
    }

    #[test]
    fn a_name_still_taken_is_told_apart_as_an_overload_is() {
        let out = erased(
            "enum Code { Text(str); Number(f64); }
             interface Boxed { @js(object = { code = code, maybe = 1 }) new(code: str);
             @js(object = { code = 1, maybe = maybe }) new(maybe: str);
             get code(): Code; set code(value: str); set code(value: f64);
             get maybe(): Code; set maybe(value: str); set maybe(value: f64); }",
        );
        has(
            &out,
            &[
                "pub fn new(code: &str) -> Boxed {",
                "pub fn new_1(maybe: &str) -> Boxed {",
            ],
        );
        let out = erased(
            "enum Code { Text(str); Number(f64); }
             interface Boxed { @js(object = { code = code, maybe = maybe }) new(code: str, maybe: str);
             @js(object = { code = code, maybe = 1 }) new(code: str);
             @js(object = { code = 1, maybe = maybe }) new(maybe: str);
             get code(): Code; set code(value: str); set code(value: f64);
             get maybe(): Code; set maybe(value: str); set maybe(value: f64); }",
        );
        has(
            &out,
            &[
                "pub fn new_1(code: &str) -> Boxed {",
                "pub fn new_1_with_maybe(maybe: &str) -> Boxed {",
            ],
        );
    }

    #[test]
    fn the_object_at_its_defaults_names_each_as_its_declaration_does() {
        let out = mono(
            "interface J<T = unit, U = Any> { @js(object) new(); }
             interface K<T = f64?> { @js(object) new(); }",
        );
        has(
            &out,
            &[
                "pub type J<T = Undefined, U = JsValue>;",
                "impl J<Undefined, JsValue> { #[doc = \" Construct a new [`J`].\"] pub fn new() -> Self {",
                "pub type K<T = JsOption<Number>>;",
                "impl K<JsOption<Number>> { #[doc = \" Construct a new [`K`].\"] pub fn new() -> Self {",
            ],
        );
    }

    #[test]
    fn the_earliest_parent_provides_a_member_two_parents_declare() {
        let out = erased(
            "interface P1 { m(): f64; }\ninterface P2 { m(): str; n(): str; }\ninterface G<T> { g(): T; }\n\
             interface C extends P1, P2 {}\ninterface D<T> extends G<T>, G<Str> {}",
        );
        assert!(out.contains("pub fn m(this: &C) -> f64;"), "{out}");
        assert!(out.contains("pub fn n(this: &C) -> String;"), "{out}");
        // The first parent's is read as `extends` gives it, not at its
        // defaults as the deref is.
        assert!(
            out.contains("pub fn g<T: ::wasm_bindgen::JsGeneric>(this: &D<T>) -> T;"),
            "{out}"
        );
    }
}
