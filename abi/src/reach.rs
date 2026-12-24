//! Where a value crosses as each declaration of an IR (IR.md §4): what
//! the validator holds a `type interface` to.
//!
//! A value crosses as a type where a signature, a property or a parent
//! names it: [`VALUE`]. `keyof M` and the `M` of `M[K]` name a map, and
//! no value of it crosses: [`KEYED`]. An index reads the map's
//! properties, so their types are values where it is one: [`PROPS`]. An
//! alias is the type it stands for, reached as it is.
//!
//! The walk is from every declaration but a `type interface`, and of
//! what the IR states alone: a producer answers for what its source
//! says that the IR doesn't.
//!
//! A type argument is reached as its parameter is named: the `M` of
//! `EventTarget<M>` only as a map where `EventTarget` only indexes it.
//! A declaration's parameter that nothing names says nothing of its
//! argument, which is reached as nothing through it. A signature's own
//! is a value however it is named, and so are its bound and its default.

use std::collections::HashMap;

use crate::ir::*;
use crate::resolve::{Context, Location, Symbols, Target, TypeDecl};

/// A value of the type crosses.
pub const VALUE: u8 = 1;
/// It is the map of a `keyof` or of an index.
pub const KEYED: u8 = 2;
/// It is the map of an index: its properties' types are values.
pub const PROPS: u8 = 4;

const BITS: [u8; 3] = [VALUE, KEYED, PROPS];

/// How each declaration is reached.
#[derive(Clone, Debug, Default)]
pub struct Reach {
    sites: HashMap<(Option<usize>, Location), Reached>,
}

#[derive(Clone, Debug, Default)]
struct Reached {
    bits: u8,
    /// What first reached it as each of [`VALUE`], [`KEYED`] and
    /// [`PROPS`].
    via: [Option<String>; 3],
}

impl Reach {
    /// How the IR's declaration at `loc` is reached: [`VALUE`], [`KEYED`]
    /// and [`PROPS`], or `0` by nothing.
    pub fn bits(&self, loc: &Location) -> u8 {
        self.bits_in(None, loc)
    }

    /// [`Reach::bits`], of a declaration of the lib `lib`.
    pub fn bits_in(&self, lib: Option<usize>, loc: &Location) -> u8 {
        let site = self.sites.get(&(lib, loc.clone()));
        site.map_or(0, |s| s.bits)
    }

    /// What first reached the declaration at `loc` of `lib` as `bit`.
    pub fn via(&self, lib: Option<usize>, loc: &Location, bit: u8) -> Option<&str> {
        let site = self.sites.get(&(lib, loc.clone()))?;
        let at = BITS.iter().position(|b| *b == bit)?;
        site.via[at].as_deref()
    }
}

struct Site<'a> {
    lib: Option<usize>,
    loc: Location,
    decl: TypeDecl<'a>,
    bits: u8,
    via: [Option<String>; 3],
    /// How it names each of its type parameters, reached as each bit.
    usage: [Vec<u8>; 3],
}

impl Site<'_> {
    fn tparams(&self) -> usize {
        match self.decl {
            TypeDecl::Class(c) => c.tparams.len(),
            TypeDecl::Alias(a) => a.tparams.len(),
            TypeDecl::Enum(_) | TypeDecl::Struct(_) => 0,
        }
    }

    fn label(&self) -> String {
        format!("`{}`", self.loc.path.join("."))
    }
}

/// A function, variable or constant of the IR, where it is declared.
struct Value<'a> {
    module: Option<&'a str>,
    ns: Vec<&'a str>,
    member: &'a Member,
}

struct Walk<'s, 'a> {
    sym: &'s Symbols<'a>,
    sites: Vec<Site<'a>>,
    index: HashMap<(Option<usize>, Location), usize>,
    /// The type parameters in scope, innermost last, each with how it is
    /// named so far.
    scope: Vec<(&'a str, u8)>,
    /// The declarations named since the last [`Walk::take`].
    hits: Vec<(usize, u8)>,
    /// The bits a declaration is reached as that aren't followed yet.
    pending: Vec<(usize, u8)>,
}

/// How `ir`, which resolves against `libs` (`with`, §5), is reached from
/// what it declares: its functions, variables and constants, and every
/// declaration of its own but a `type interface`.
pub fn reach(ir: &Ir, libs: &[&Ir]) -> Reach {
    let sym = Symbols::with_libs(ir, libs);
    let mut walk = Walk {
        sym: &sym,
        sites: Vec::new(),
        index: HashMap::new(),
        scope: Vec::new(),
        hits: Vec::new(),
        pending: Vec::new(),
    };
    let mut values = Vec::new();
    walk.collect(&ir.items, None, None, &mut Vec::new(), &mut values);
    for (i, lib) in libs.iter().enumerate() {
        walk.collect(&lib.items, Some(i), None, &mut Vec::new(), &mut Vec::new());
    }
    walk.usages();

    for v in &values {
        let cx = Context {
            module: v.module,
            namespace: v.ns.clone(),
            ..Context::default()
        };
        walk.member(v.member, &cx);
        let name = v.member.kind.name().unwrap_or("new");
        let from = v.ns.iter().copied().chain([name]).collect::<Vec<_>>();
        walk.take(&format!("`{}`", from.join(".")));
    }
    for i in 0..walk.sites.len() {
        let site = &walk.sites[i];
        let stated = match site.decl {
            TypeDecl::Class(c) => !c.type_level,
            TypeDecl::Enum(_) | TypeDecl::Struct(_) => true,
            TypeDecl::Alias(_) => false,
        };
        if site.lib.is_none() && stated {
            walk.hits.push((i, VALUE));
        }
    }
    walk.take("its own declaration");
    walk.close();

    let sites = walk.sites.into_iter().map(|s| {
        let reached = Reached {
            bits: s.bits,
            via: s.via,
        };
        ((s.lib, s.loc), reached)
    });
    Reach {
        sites: sites.collect(),
    }
}

/// Whether something of `c` binds through a JS value of its own: a
/// class, and an interface with a static or with a constructor that is
/// more than an object literal's.
pub fn is_real(c: &Class) -> bool {
    let through = |m: &Member| {
        m.is_static || matches!(m.kind, MemberKind::New(_)) && m.meta.attrs.js.object().is_none()
    };
    c.kind == ClassKind::Class || c.members.iter().any(through)
}

impl<'a> Walk<'_, 'a> {
    fn collect(
        &mut self,
        items: &'a [Decl],
        lib: Option<usize>,
        module: Option<&'a str>,
        ns: &mut Vec<&'a str>,
        values: &mut Vec<Value<'a>>,
    ) {
        for d in items {
            let (name, decl) = match d {
                Decl::Namespace(n) => {
                    ns.push(&n.name);
                    self.collect(&n.items, lib, module, ns, values);
                    ns.pop();
                    continue;
                }
                Decl::Module(m) => {
                    self.collect(&m.items, lib, Some(&m.spec), &mut Vec::new(), values);
                    continue;
                }
                Decl::Member(member) => {
                    values.push(Value {
                        module,
                        ns: ns.clone(),
                        member,
                    });
                    continue;
                }
                Decl::Class(c) => (&c.name, TypeDecl::Class(c)),
                Decl::Enum(e) => (&e.name, TypeDecl::Enum(e)),
                Decl::Alias(a) => (&a.name, TypeDecl::Alias(a)),
                Decl::Struct(s) => (&s.name, TypeDecl::Struct(s)),
            };
            let loc = Location {
                module: module.map(Into::into),
                path: ns
                    .iter()
                    .copied()
                    .chain([name.as_str()])
                    .map(Into::into)
                    .collect(),
            };
            if self.index.contains_key(&(lib, loc.clone())) {
                continue;
            }
            self.index.insert((lib, loc.clone()), self.sites.len());
            let mut site = Site {
                lib,
                loc,
                decl,
                bits: 0,
                via: Default::default(),
                usage: Default::default(),
            };
            site.usage = [0; 3].map(|_: u8| vec![0; site.tparams()]);
            self.sites.push(site);
        }
    }

    /// How each generic declaration names its type parameters: the least
    /// that holds of every declaration at once, one's being through those
    /// of the declarations it names. A parameter that nothing names at
    /// that point, round whatever cycle passes it on, says nothing of its
    /// argument.
    fn usages(&mut self) {
        let generic: Vec<usize> = (0..self.sites.len())
            .filter(|i| self.sites[*i].tparams() > 0)
            .collect();
        self.settle(&generic);
    }

    fn settle(&mut self, generic: &[usize]) {
        loop {
            let mut changed = false;
            for &i in generic {
                for (b, bit) in BITS.into_iter().enumerate() {
                    let used = self.expand(i, bit);
                    self.hits.clear();
                    for (named, used) in self.sites[i].usage[b].iter_mut().zip(used) {
                        changed |= *named | used != *named;
                        *named |= used;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// Reaches each declaration named since the last one as it was named,
    /// from `from`.
    fn take(&mut self, from: &str) {
        for (i, mode) in std::mem::take(&mut self.hits) {
            let site = &mut self.sites[i];
            let new = mode & !site.bits;
            if new == 0 {
                continue;
            }
            site.bits |= new;
            for (b, bit) in BITS.into_iter().enumerate() {
                if new & bit != 0 {
                    site.via[b] = Some(from.to_string());
                    self.pending.push((i, bit));
                }
            }
        }
    }

    /// Follows what each declaration reached names, until nothing is
    /// added. A lib's class, enum or struct reached as a value isn't
    /// followed: the lib states what it names (§5).
    fn close(&mut self) {
        while let Some((i, bit)) = self.pending.pop() {
            let site = &self.sites[i];
            let alias = matches!(site.decl, TypeDecl::Alias(_));
            if site.lib.is_some() && bit == VALUE && !alias {
                continue;
            }
            let from = site.label();
            self.expand(i, bit);
            self.take(&from);
        }
    }

    /// Names what the declaration `i` does where it is reached as `bit`,
    /// and returns how that names each of its type parameters.
    fn expand(&mut self, i: usize, bit: u8) -> Vec<u8> {
        let (lib, loc, decl) = {
            let site = &self.sites[i];
            (site.lib, site.loc.clone(), site.decl)
        };
        let base = Context {
            lib,
            ..loc.context()
        };
        match decl {
            TypeDecl::Alias(a) => {
                let cx = base.with_tparams(&a.tparams);
                self.enter(&a.tparams);
                self.ty(&a.ty, bit, &cx);
                self.leave(&a.tparams, &cx, false)
            }
            TypeDecl::Class(c) => {
                let cx = base.with_class(c);
                self.enter(&c.tparams);
                let parents = c.extends.iter().chain(&c.implements);
                match bit {
                    VALUE => {
                        parents.for_each(|p| self.named(p, VALUE, &cx));
                        for (element, t) in c.assoc.iter().flat_map(|a| &a.rows) {
                            self.ty(element, VALUE, &cx);
                            self.ty(t, VALUE, &cx);
                        }
                        for m in &c.members {
                            self.member(m, &cx);
                        }
                    }
                    KEYED => parents.for_each(|p| self.named(p, KEYED, &cx)),
                    _ => {
                        parents.for_each(|p| self.named(p, PROPS, &cx));
                        for m in c.members.iter().filter(|m| is_property(m)) {
                            self.ty(&m.result, VALUE, &cx);
                        }
                    }
                }
                self.leave(&c.tparams, &cx, false)
            }
            TypeDecl::Enum(e) => {
                if bit == VALUE {
                    for parent in &e.extends {
                        self.path(parent, VALUE, &base);
                    }
                    for arm in &e.arms {
                        arm.payload.iter().for_each(|t| self.ty(t, VALUE, &base));
                        let preds = arm.meta.attrs.js.instance().unwrap_or_default();
                        for of in preds.iter().filter_map(|p| p.of.as_ref()) {
                            self.path(of, VALUE, &base);
                        }
                    }
                    for m in &e.members {
                        self.member(m, &base);
                    }
                }
                Vec::new()
            }
            TypeDecl::Struct(s) => {
                if bit == VALUE {
                    s.fields.iter().for_each(|f| self.ty(&f.ty, VALUE, &base));
                }
                Vec::new()
            }
        }
    }

    fn enter(&mut self, ps: &'a [TypeParam]) {
        self.scope.extend(ps.iter().map(|p| (p.name.as_str(), 0)));
    }

    /// Names what the bounds and defaults of `ps` do, each as its
    /// parameter is named, and returns how each is. A signature's `own`
    /// is a value besides, whatever names it: one whose bound were read
    /// by what names it alone would be read by the order of the walk.
    /// The map of a `keyof` bound is a map however its key is named.
    fn leave(&mut self, ps: &'a [TypeParam], cx: &Context<'_>, own: bool) -> Vec<u8> {
        let start = self.scope.len() - ps.len();
        let mut followed = vec![0u8; ps.len()];
        loop {
            let mut more = false;
            for (i, p) in ps.iter().enumerate() {
                let named = self.scope[start + i].1 | if own { VALUE } else { 0 };
                let new = named & !followed[i];
                if new == 0 {
                    continue;
                }
                followed[i] |= new;
                more = true;
                match &p.bound {
                    Some(Bound::Subtype(t)) => self.ty(t, new, cx),
                    Some(Bound::In(ts)) => ts.iter().for_each(|t| self.ty(t, new, cx)),
                    Some(Bound::KeyOf(_)) | None => {}
                }
                if let Some(d) = &p.default {
                    self.ty(d, new, cx);
                }
            }
            if !more {
                break;
            }
        }
        for p in ps {
            if let Some(Bound::KeyOf(map)) = &p.bound {
                self.ty(map, KEYED, cx);
            }
        }
        self.scope.drain(start..).map(|p| p.1).collect()
    }

    /// Names what the signature of `m`, written in `cx`, does: every type
    /// of it is a value's.
    fn member(&mut self, m: &'a Member, cx: &Context<'_>) {
        let cx = cx.with_tparams(&m.tparams);
        self.enter(&m.tparams);
        for p in &m.params {
            self.ty(&p.ty, VALUE, &cx);
        }
        self.ty(&m.result, VALUE, &cx);
        if let Some(e) = &m.throws {
            self.path(e, VALUE, &cx);
        }
        self.leave(&m.tparams, &cx, true);
    }

    /// Names what `t`, written in `cx`, does where it is reached as
    /// `mode`. An empty and a union are what they hold, reached as they
    /// are; the element of a sequence, a tuple's and a future's value are
    /// values, and so are a function's parameters and result.
    fn ty(&mut self, t: &Type, mode: u8, cx: &Context<'_>) {
        match t {
            Type::Named(r) => self.named(r, mode, cx),
            Type::Index(map, key, top) => {
                self.ty(map, KEYED | PROPS, cx);
                self.ty(key, VALUE, cx);
                if let Some(top) = top {
                    self.ty(top, mode, cx);
                }
            }
            Type::Nullable(t, _) => self.ty(t, mode, cx),
            Type::Union(ts) => ts.iter().for_each(|t| self.ty(t, mode, cx)),
            Type::Vec(t)
            | Type::VecBox(t)
            | Type::Array(t)
            | Type::ArrBox(t)
            | Type::View { elem: t, .. } => self.ty(t, VALUE, cx),
            Type::Tuple(ts) | Type::TupleBox(ts) => ts.iter().for_each(|t| self.ty(t, VALUE, cx)),
            Type::Future(t, e) => {
                self.ty(t, VALUE, cx);
                self.path(e, VALUE, cx);
            }
            Type::Fn(f) => {
                f.params.iter().for_each(|t| self.ty(t, VALUE, cx));
                self.ty(&f.result, VALUE, cx);
                if let Some(e) = &f.throws {
                    self.path(e, VALUE, cx);
                }
            }
            _ => {}
        }
    }

    fn path(&mut self, path: &Path, mode: u8, cx: &Context<'_>) {
        let r = TypeRef {
            path: path.clone(),
            args: Vec::new(),
        };
        self.named(&r, mode, cx);
    }

    /// Names the declaration or the type parameter `r` does in `cx`, as
    /// `mode`, and each argument as the declaration names its parameter.
    fn named(&mut self, r: &TypeRef, mode: u8, cx: &Context<'_>) {
        let loc = match self.sym.resolve(&r.path, cx) {
            Some(Target::TypeParam) => {
                let name = r.path.segments[0].as_str();
                if let Some(p) = self.scope.iter_mut().rev().find(|p| p.0 == name) {
                    p.1 |= mode;
                }
                return;
            }
            Some(Target::Decl(loc, _)) => loc.clone(),
            _ => return,
        };
        let lib = self.sym.lib_of(&r.path, cx);
        let Some(&i) = self.index.get(&(lib, loc)) else {
            return;
        };
        self.hits.push((i, mode));
        for (p, arg) in r.args.iter().enumerate() {
            let mut named = 0;
            for (b, bit) in BITS.into_iter().enumerate() {
                if mode & bit != 0 {
                    named |= self.sites[i].usage[b].get(p).copied().unwrap_or(0);
                }
            }
            // An argument of no parameter.
            if mode & VALUE != 0 && p >= self.sites[i].usage[0].len() {
                named |= VALUE;
            }
            if named != 0 {
                self.ty(arg, named, cx);
            }
        }
    }
}

/// Whether `m` is a property an index reads: an instance getter, or the
/// `@js(index)` reader of an open map.
pub fn is_property(m: &Member) -> bool {
    !m.is_static && (matches!(m.kind, MemberKind::Get(_)) || m.indexing() == Some(Indexing::Get))
}

/// Makes the interface `c` the `type interface` it is where it is reached
/// as a map alone: what it is declared with and its properties, which a
/// `keyof` and an index read, and nothing that builds, writes or tests a
/// value.
pub fn as_map(c: &mut Class) {
    c.type_level = true;
    c.members.retain(is_property);
    c.assoc.clear();
    c.meta
        .attrs
        .js
        .retain(|e| !matches!(e, JsEntry::Instance(_)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(name: &str) -> Location {
        Location {
            module: None,
            path: name.split('.').map(Into::into).collect(),
        }
    }

    fn stated(src: &str) -> Reach {
        let ir = crate::text::parse(&format!("ir 1;\n{src}")).unwrap();
        reach(&ir, &[])
    }

    #[test]
    fn the_walk_is_from_every_declaration_but_a_type_interface() {
        let r = stated(
            "interface E { get type(): str; }
             type interface M { get open(): E; }
             type interface Bad { get open(): E; }
             type interface Unnamed { get open(): E; }
             interface Holder { get bad(): Bad; }
             on<K in keyof M>(k: K);",
        );
        assert_eq!(r.bits(&at("M")), KEYED);
        assert_eq!(r.via(None, &at("M"), KEYED), Some("`on`"));
        assert_eq!(r.bits(&at("Bad")), VALUE);
        assert_eq!(r.via(None, &at("Bad"), VALUE), Some("`Holder`"));
        assert_eq!(r.bits(&at("Unnamed")), 0);
        assert_eq!(r.via(None, &at("E"), VALUE), Some("its own declaration"));
    }

    #[test]
    fn an_index_reads_the_maps_properties_and_a_keyof_does_not() {
        let r = stated(
            "type interface Read { get depth(): f64; }
             type interface Unread { get depth(): f64; }
             type interface Indexed { get detail(): Read; }
             type interface Keyed { get detail(): Unread; }
             class Bus {
               indexed<K in keyof Indexed>(type: K, value: Indexed[K] = Any);
               keyed<K in keyof Keyed>(type: K);
             }",
        );
        assert_eq!(r.bits(&at("Indexed")), KEYED | PROPS);
        assert_eq!(r.bits(&at("Keyed")), KEYED);
        assert_eq!(r.via(None, &at("Keyed"), KEYED), Some("`Bus`"));
        assert_eq!(r.via(None, &at("Read"), VALUE), Some("`Indexed`"));
        assert_eq!(r.bits(&at("Unread")), 0);
    }

    #[test]
    fn a_type_argument_is_reached_as_its_parameter_is_named() {
        let r = stated(
            "type interface Rec { @js(index) at(key: str): Any?; }
             type interface M { get open(): str; }
             type interface Inner { get open(): str; }
             type interface Held { get open(): str; }
             class Target<T: Rec> { on<K in keyof T>(k: K, f: fn(T[K] = Any)); }
             class Mid<U: Rec> extends Target<U> {}
             class Holder<T> { get held(): T; }
             class Socket extends Target<M> {}
             class Deep extends Mid<Inner> {}
             take(h: Holder<Held>);",
        );
        assert_eq!(r.bits(&at("M")), KEYED | PROPS);
        assert_eq!(r.bits(&at("Inner")), KEYED | PROPS);
        // A bound is reached as its parameter is named.
        assert_eq!(r.bits(&at("Rec")), KEYED | PROPS);
        assert_eq!(r.bits(&at("Held")), VALUE);
    }

    #[test]
    fn an_alias_is_reached_as_what_it_stands_for() {
        let r = stated(
            "type interface M { get open(): str; }
             type interface N { get open(): str; }
             type interface E { get open(): str; }
             type A = M;
             type B = N;
             type Of<T> = T?;
             on<K in keyof A>(k: K);
             take(b: B, of: Of<E>);",
        );
        assert_eq!(r.bits(&at("M")), KEYED);
        assert_eq!(r.bits(&at("N")), VALUE);
        assert_eq!(r.bits(&at("E")), VALUE);
    }

    #[test]
    fn a_map_is_reached_through_the_one_that_extends_it() {
        let r = stated(
            "type interface Base { get abort(): str; }
             type interface Sub extends Base { get change(): str; }
             type interface BaseBag { get base(): str?; }
             interface Bag extends BaseBag { get own(): str?; }
             on<K in keyof Sub>(k: K, f: fn(Sub[K] = Any));
             has<K in keyof BaseBag>(k: K);",
        );
        assert_eq!(r.bits(&at("Base")), KEYED | PROPS);
        assert_eq!(r.bits(&at("BaseBag")), KEYED | VALUE);
        assert_eq!(r.via(None, &at("BaseBag"), VALUE), Some("`Bag`"));
    }

    #[test]
    fn a_structs_fields_are_values() {
        let r = stated(
            "interface Rec { @js(index) at(key: str): Any?; }
             type interface Held { get open(): str; }
             type interface Boxed { get open(): str; }
             type interface Read { get open(): str; }
             type interface Places { get from(): Point; }
             class Box<T> { get held(): T; }
             class Keys<T: Rec> { at<K in keyof T>(k: K, v: T[K] = Any); }
             struct Point { held: Held?; boxed: Box<Boxed>; read: Read[\"open\"]; }
             struct Size { w: f64; }
             on<K in keyof Places>(k: K, v: Places[K] = Point);
             get sizes(): Keys<Size>;",
        );
        assert_eq!(r.via(None, &at("Held"), VALUE), Some("`Point`"));
        assert_eq!(r.bits(&at("Held")), VALUE);
        assert_eq!(r.bits(&at("Boxed")), VALUE);
        assert_eq!(r.bits(&at("Read")), KEYED | PROPS);
        // A struct is a value wherever it is declared, a map's property too.
        assert_eq!(r.bits(&at("Point")), VALUE);
        assert_eq!(r.bits(&at("Places")), KEYED | PROPS);
        // An argument is named as its parameter is, whatever it is.
        assert_eq!(r.bits(&at("Size")), VALUE | KEYED | PROPS);
    }

    const REC: &str = "interface Ev { get type(): str; }
        interface Rec { @js(index) at(key: str): Any?; }
        type interface M { get open(): Ev; }";

    #[test]
    fn a_cycle_of_generics_settles_whatever_their_order() {
        // `Z` keys `T`, and `X` and `Y` pass it on, round to `Z` again.
        let x = "interface X<T: Rec> { get p(): Y<T>; }";
        let y = "interface Y<T: Rec> { get q(): Z<T>; }";
        let z = "interface Z<T: Rec> {
            f<K in keyof T>(k: K);
            g<K in keyof X<T>>(k: K, v: X<T>[K] = Any);
        }";
        let orders = [
            [x, y, z],
            [x, z, y],
            [y, x, z],
            [y, z, x],
            [z, x, y],
            [z, y, x],
        ];
        for order in orders {
            for root in ["X", "Y", "Z"] {
                let src = format!("{REC}\n{}\nget root(): {root}<M>;", order.join("\n"));
                let r = stated(&src);
                assert_eq!(r.bits(&at("M")), KEYED, "{src}");
            }
        }
    }

    #[test]
    fn a_generic_that_names_itself_names_its_parameter_as_its_members_do() {
        let r = stated(&format!(
            "{REC}
             type interface M2 {{ get open(): Ev; }}
             class Emitter<T: Rec> {{ on<K in keyof T>(k: K, f: fn(T[K] = Ev)): Emitter<T>; }}
             class Hub<T: Rec> {{ on<K in keyof T>(k: K); get sub(): Sub<T>; }}
             class Sub<T: Rec> {{ get hub(): Hub<T>; }}
             get e(): Emitter<M>;
             get h(): Hub<M2>;"
        ));
        assert_eq!(r.bits(&at("M")), KEYED | PROPS);
        assert_eq!(r.bits(&at("M2")), KEYED);
    }

    #[test]
    fn a_parameter_nothing_names_says_nothing_of_its_argument() {
        let r = stated(&format!(
            "{REC}
             type interface M2 {{ get open(): Ev; }}
             type interface M3 {{ get open(): Ev; }}
             interface Empty<T> {{}}
             class Holds<T: Rec> {{ on<K in keyof T>(k: K); get held(): Empty<T>; }}
             class Ping<T> {{ get pong(): Pong<T>; }}
             class Pong<T> {{ get ping(): Ping<T>; }}
             class Tag<T: M3 = M3> {{ static of<U>(): Tag<U>; }}
             get h(): Holds<M>;
             get p(): Ping<M2>;
             get t(): Tag;"
        ));
        // Through what it is passed to as well.
        assert_eq!(r.bits(&at("M")), KEYED);
        // Round a cycle nothing names it either.
        assert_eq!(r.bits(&at("M2")), 0);
        // Its bound and its default are reached as it is.
        assert_eq!(r.bits(&at("M3")), 0);
    }

    #[test]
    fn a_signatures_own_parameter_is_a_value_however_it_is_named() {
        let r = stated(&format!(
            "{REC}
             type interface Bound {{ get open(): Ev; }}
             type interface Default {{ get open(): Ev; }}
             type interface Keyed {{ get open(): Ev; }}
             class Of<T> {{ make<U: T>(); }}
             class Keys<T> {{ at<K in keyof T>(k: K); }}
             bound<U: Bound>();
             default<U = Default>(): arr<Any>;
             keyed<U: Keyed>(keys: Keys<U>);
             get of(): Of<M>;"
        ));
        assert_eq!(r.bits(&at("Bound")), VALUE);
        assert_eq!(r.bits(&at("Default")), VALUE);
        // As what names it too.
        assert_eq!(r.bits(&at("Keyed")), KEYED | VALUE);
        // The parameter its bound is, is a value through it.
        assert_eq!(r.bits(&at("M")), VALUE);
    }

    #[test]
    fn a_signatures_bound_is_reached_the_same_whatever_the_order() {
        // `V` is named as a map alone, through the bound of `U`.
        let decls = [
            "class K<T: Rec> { k<J in keyof T>(j: J); }",
            "class A<T: Rec> { m<U: K<T>>(); }",
            "class B<S: Rec> { n<V: S>(x: A<V>); }",
        ];
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let text = order.map(|i| decls[i]).join("\n");
            let r = stated(&format!("{REC}\n{text}\nget root(): B<M>;"));
            assert_eq!(r.bits(&at("M")), KEYED | VALUE, "{order:?}");
        }
    }

    #[test]
    fn a_class_and_an_interface_with_a_js_value_are_real() {
        let ir = "ir 1;
             interface M { get open(): str; }
             interface S { static make(): S; }
             interface N { static const READ: u32 = 1; }
             interface O { @js(object) new(); get open(): str?; }
             interface V { new(); }
             class C { get open(): str; }";
        let ir = crate::text::parse(ir).unwrap();
        let real = ir.items.iter().filter_map(|d| match d {
            Decl::Class(c) if is_real(c) => Some(c.name.as_str()),
            _ => None,
        });
        // A constant is of a JS value, as a static is.
        assert_eq!(real.collect::<Vec<_>>(), ["S", "N", "V", "C"]);
    }
}
