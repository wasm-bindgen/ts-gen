//! States what each lookup by a key left open reads as where the key is
//! erased (IR.md §13): `M[K] = T`.
//!
//! The properties a lookup reads are one type, the class they all extend,
//! or the enum of them, which is named for the map and declared beside it.

use std::collections::HashMap;

use ts_gen_abi::ir as abi;
use ts_gen_abi::keyed;
use ts_gen_abi::naming::Used;
use ts_gen_abi::resolve::{libs_for, Context, Symbols, Target, TypeDecl};
use ts_gen_abi::text::print_type;

use super::names;

/// A container: its module and its namespaces.
pub(super) type Scope = (Option<String>, Vec<String>);

pub(super) fn scope(cx: &Context<'_>) -> Scope {
    let namespace = cx.namespace.iter().map(|s| s.to_string()).collect();
    (cx.module.map(String::from), namespace)
}

/// States the type of every lookup of `ir` that leaves a key open.
/// `aliases` are the enums a union alias declared, each with its
/// container, and `taken` every name a path could mean, which an enum
/// made here has the words of none of. What made no enum is returned, for
/// a warning.
pub(super) fn state(
    ir: &mut abi::Ir,
    libs: &[abi::Ir],
    aliases: &[(Scope, String)],
    taken: Used,
) -> Vec<String> {
    let snapshot = ir.clone();
    let with = libs_for(&snapshot, libs).unwrap_or_default();
    let symbols = Symbols::with_libs(&snapshot, &with);
    let mut tops = Tops {
        symbols: &symbols,
        aliases,
        taken,
        made: HashMap::new(),
        enums: Vec::new(),
        warnings: Vec::new(),
    };
    tops.items(&snapshot.items, &mut ir.items, &Context::default());
    for (at, e) in tops.enums {
        if let Some(items) = container(&mut ir.items, &at.0, &at.1) {
            items.push(abi::Decl::Enum(e));
        }
    }
    tops.warnings
}

fn container<'i>(
    items: &'i mut Vec<abi::Decl>,
    module: &Option<String>,
    namespace: &[String],
) -> Option<&'i mut Vec<abi::Decl>> {
    if let Some(spec) = module {
        let block = items.iter_mut().find_map(|d| match d {
            abi::Decl::Module(m) if m.spec == *spec => Some(&mut m.items),
            _ => None,
        })?;
        return container(block, &None, namespace);
    }
    let Some((first, rest)) = namespace.split_first() else {
        return Some(items);
    };
    let inner = items.iter_mut().find_map(|d| match d {
        abi::Decl::Namespace(n) if n.name == *first => Some(&mut n.items),
        _ => None,
    })?;
    container(inner, &None, rest)
}

fn named(path: abi::Path) -> abi::Type {
    abi::Type::Named(abi::TypeRef {
        path,
        args: Vec::new(),
    })
}

/// The nearest class or interface every one of `values`, each readable
/// from any context, is or extends, where one is narrower than `Object`.
/// A generic one is no type without its arguments, which the values may
/// not share, so it is passed over.
fn shared_ancestor(sym: &Symbols<'_>, values: &[abi::Type]) -> Option<abi::Path> {
    let root = Context::default();
    let mut chains = Vec::new();
    for v in values {
        let abi::Type::Named(r) = v else { return None };
        let class = matches!(
            sym.resolve(&r.path, &root),
            Some(Target::Decl(_, TypeDecl::Class(_)))
        );
        if !class {
            return None;
        }
        let mut chain = vec![sym.absolute_path(&r.path, &root)];
        chain.extend(keyed::ancestors(sym, &r.path, &root));
        chains.push(chain);
    }
    let (first, rest) = chains.split_first()?;
    let plain = |p: &abi::Path| match sym.resolve(p, &root) {
        Some(Target::Decl(_, TypeDecl::Class(c))) => c.tparams.is_empty(),
        _ => true,
    };
    let shared =
        |p: &&abi::Path| rest.iter().all(|c| c.contains(p)) && p.segments != ["Object"] && plain(p);
    first.iter().find(shared).cloned()
}

struct Tops<'a> {
    symbols: &'a Symbols<'a>,
    aliases: &'a [(Scope, String)],
    taken: Used,
    /// The enum of each lookup's values, by the lookup: its container and
    /// its name.
    made: HashMap<String, (Scope, String)>,
    enums: Vec<(Scope, abi::Enum)>,
    warnings: Vec<String>,
}

impl<'a> Tops<'a> {
    fn items(&mut self, from: &'a [abi::Decl], to: &mut [abi::Decl], cx: &Context<'a>) {
        use abi::Decl as D;
        for (d, out) in from.iter().zip(to) {
            match (d, out) {
                (D::Namespace(n), D::Namespace(out)) => {
                    let mut inner = cx.clone();
                    inner.namespace.push(&n.name);
                    self.items(&n.items, &mut out.items, &inner);
                }
                (D::Module(m), D::Module(out)) => {
                    let inner = Context {
                        module: Some(&m.spec),
                        ..Context::default()
                    };
                    self.items(&m.items, &mut out.items, &inner);
                }
                (D::Class(c), D::Class(out)) => {
                    let inner = cx.with_class(c);
                    self.tparams(&mut out.tparams, &inner);
                    let args = out.extends.iter_mut().chain(&mut out.implements);
                    let args = args.flat_map(|r| &mut r.args);
                    args.for_each(|t| self.ty(t, &inner));
                    for (element, t) in out.assoc.iter_mut().flat_map(|a| &mut a.rows) {
                        self.ty(element, &inner);
                        self.ty(t, &inner);
                    }
                    for (m, out) in c.members.iter().zip(&mut out.members) {
                        self.member(m, out, &inner);
                    }
                }
                (D::Enum(e), D::Enum(out)) => {
                    let payloads = out.arms.iter_mut().flat_map(|a| &mut a.payload);
                    payloads.for_each(|t| self.ty(t, cx));
                    for (m, out) in e.members.iter().zip(&mut out.members) {
                        self.member(m, out, cx);
                    }
                }
                (D::Member(m), D::Member(out)) => self.member(m, out, cx),
                (D::Alias(a), D::Alias(out)) => {
                    let inner = cx.with_tparams(&a.tparams);
                    self.tparams(&mut out.tparams, &inner);
                    self.ty(&mut out.ty, &inner);
                }
                _ => {}
            }
        }
    }

    fn member(&mut self, m: &'a abi::Member, out: &mut abi::Member, cx: &Context<'a>) {
        let inner = cx.with_tparams(&m.tparams);
        self.tparams(&mut out.tparams, &inner);
        for p in &mut out.params {
            self.ty(&mut p.ty, &inner);
        }
        self.ty(&mut out.result, &inner);
    }

    fn tparams(&mut self, ps: &mut [abi::TypeParam], cx: &Context<'a>) {
        for p in ps {
            match &mut p.bound {
                Some(abi::Bound::Subtype(t) | abi::Bound::KeyOf(t)) => self.ty(t, cx),
                Some(abi::Bound::In(ts)) => ts.iter_mut().for_each(|t| self.ty(t, cx)),
                None => {}
            }
            if let Some(t) = &mut p.default {
                self.ty(t, cx);
            }
        }
    }

    fn ty(&mut self, t: &mut abi::Type, cx: &Context<'a>) {
        use abi::Type as T;
        match t {
            T::Index(..) => {
                self.chain(t, cx);
                if keyed::open(t) {
                    let top = self.top(t, cx);
                    if let T::Index(_, _, stated) = t {
                        *stated = Some(Box::new(top));
                    }
                }
            }
            T::Vec(e)
            | T::VecBox(e)
            | T::Array(e)
            | T::ArrBox(e)
            | T::Nullable(e, _)
            | T::Future(e, _)
            | T::View { elem: e, .. } => self.ty(e, cx),
            T::Tuple(ts) | T::TupleBox(ts) | T::Union(ts) => {
                ts.iter_mut().for_each(|t| self.ty(t, cx))
            }
            T::Fn(f) => {
                f.params.iter_mut().for_each(|t| self.ty(t, cx));
                self.ty(&mut f.result, cx);
            }
            T::Named(r) => r.args.iter_mut().for_each(|t| self.ty(t, cx)),
            _ => {}
        }
    }

    /// The map and the keys of a lookup's indexes. Only the last of a
    /// chain states a type.
    fn chain(&mut self, t: &mut abi::Type, cx: &Context<'a>) {
        let abi::Type::Index(m, k, _) = t else { return };
        match &mut **m {
            m @ abi::Type::Index(..) => self.chain(m, cx),
            m => self.ty(m, cx),
        }
        self.ty(k, cx);
    }

    /// What the lookup `t` reads as with its keys erased: the one type
    /// its properties are, the class they all extend, or the enum of
    /// them, under the empties any of them has. An open map's value and
    /// a map without a property are any value.
    fn top(&mut self, t: &abi::Type, cx: &Context<'a>) -> abi::Type {
        use abi::Type as T;
        let sym = self.symbols;
        let Some(read) = keyed::values(sym, t, cx) else {
            return T::Any;
        };
        let none = HashMap::new();
        let mut values: Vec<T> = Vec::new();
        // One property's `null` and another's `undefined` are `T?!`, as
        // one property's two are: a `T?` is no `T!` (§13).
        let (mut undefined, mut null) = (false, false);
        for v in read {
            let (bare, u, n) = sym.empties(&keyed::erased(sym, &v, cx), cx);
            undefined |= u;
            null |= n;
            // A lib's property may be a union still: its arms are values.
            let arms = match bare {
                T::Union(arms) => sym.union(&arms, cx).0,
                T::Never => Vec::new(),
                T::Unit => {
                    undefined = true;
                    Vec::new()
                }
                bare => vec![bare],
            };
            for a in arms {
                let a = sym.absolute(&a, cx, &none);
                if !values.contains(&a) {
                    values.push(a);
                }
            }
        }
        let top = match &values[..] {
            [] => return T::Any,
            _ if values.contains(&T::Any) => return T::Any,
            [one] => self.written(one, cx),
            _ => match shared_ancestor(sym, &values) {
                Some(class) => self.written(&named(class), cx),
                None => self.kind(t, &values, cx),
            },
        };
        match top {
            T::Any => T::Any,
            mut top => {
                if undefined {
                    top = T::optional(top, false);
                }
                if null {
                    top = T::optional(top, true);
                }
                top
            }
        }
    }

    /// `t`, readable from any context, as `cx` writes it: each path by
    /// its last names, where they name the same declaration there.
    fn written(&self, t: &abi::Type, cx: &Context<'_>) -> abi::Type {
        let sym = self.symbols;
        t.map_named(&|r| {
            if r.path.base == abi::Base::Lexical {
                return None;
            }
            let all = &r.path.segments;
            let short = (1..=all.len()).find_map(|n| {
                let short = abi::Path::new(all[all.len() - n..].iter().cloned());
                let same = sym.absolute_path(&short, cx) == r.path
                    && matches!(sym.resolve(&short, cx), Some(Target::Decl(..)));
                same.then_some(short)
            });
            Some(abi::Type::Named(abi::TypeRef {
                path: short.unwrap_or_else(|| r.path.clone()),
                args: r.args.iter().map(|a| self.written(a, cx)).collect(),
            }))
        })
    }

    /// The enum of `values`, the properties the lookup `t` reads: one
    /// for the map and the properties `t` names, declared beside the map,
    /// or where `t` is written for a lib's map.
    fn kind(&mut self, t: &abi::Type, values: &[abi::Type], cx: &Context<'a>) -> abi::Type {
        use abi::Type as T;
        let sym = self.symbols;
        // An enum names no type parameter.
        let mut arms: Vec<T> = Vec::new();
        for v in values {
            let closed = v.map_named(&|r| {
                matches!(sym.resolve(&r.path, cx), Some(Target::TypeParam)).then_some(T::Any)
            });
            if !arms.contains(&closed) {
                arms.push(closed);
            }
        }
        if arms.contains(&T::Any) {
            return T::Any;
        }
        if let [one] = &arms[..] {
            return self.written(one, cx);
        }
        let (map, props) = self.parts(t, cx);
        let home = match &map {
            T::Named(r) if sym.lib_of(&r.path, cx).is_none() => sym.resolve_decl(&r.path, cx),
            _ => None,
        };
        let mut key = print_type(&sym.absolute(t, cx, &HashMap::new()).map(&|t| match t {
            T::Index(m, k, _) if !matches!(**k, T::Lit(_)) => Some(T::Index(
                m.clone(),
                Box::new(T::Lit(abi::Literal::Null)),
                None,
            )),
            _ => None,
        }));
        // A lib's map has an enum in each container that looks it up.
        if home.is_none() {
            key = format!("{key} in {:?}", scope(cx));
        }
        if !self.made.contains_key(&key) {
            let at: Scope = match &home {
                Some((loc, _)) => (loc.module.clone(), loc.path[..loc.path.len() - 1].to_vec()),
                None => scope(cx),
            };
            let inside = Context {
                module: at.0.as_deref(),
                namespace: at.1.iter().map(String::as_str).collect(),
                ..Context::default()
            };
            let word = match &map {
                T::Named(r) => r.path.segments.last().map(|s| names::pascal(s)),
                _ => None,
            };
            let base = format!("{}{}Kind", word.unwrap_or_default(), props.concat());
            // An enum of the name with these arms is the one already.
            let declared = self.holds(&at, &base, &arms, &inside).then(|| base.clone());
            let name = match self.alias(&at, &arms, &inside).or(declared) {
                Some(name) => name,
                None => {
                    let written: Vec<T> = arms.iter().map(|a| self.written(a, &inside)).collect();
                    let mut e = match ts_gen_abi::union::decl(&written) {
                        Ok(e) => e,
                        Err(why) => {
                            self.warnings.push(format!(
                                "`{}` reads as `Any` where its key isn't given: {why}",
                                print_type(t)
                            ));
                            return T::Any;
                        }
                    };
                    e.name = self.taken.declare(&base);
                    let name = e.name.clone();
                    self.enums.push((at.clone(), e));
                    name
                }
            };
            self.made.insert(key.clone(), (at, name));
        }
        let (at, name) = &self.made[&key];
        if *at == scope(cx) {
            return T::named([name.clone()]);
        }
        let mut segments = at.1.clone();
        segments.push(name.clone());
        named(abi::Path {
            base: match &at.0 {
                Some(spec) => abi::Base::Module(spec.clone()),
                None => abi::Base::Root,
            },
            segments,
        })
    }

    /// The map the lookup `t` is over, a type parameter as the class
    /// that bounds it, and the properties its literal keys name, each in
    /// PascalCase.
    fn parts(&self, t: &abi::Type, cx: &Context<'a>) -> (abi::Type, Vec<String>) {
        let mut props = Vec::new();
        let mut map = t;
        while let abi::Type::Index(m, k, _) = map {
            match &**k {
                abi::Type::Lit(abi::Literal::Str(s)) => props.insert(0, names::pascal(s)),
                abi::Type::Lit(abi::Literal::Int(n)) => props.insert(0, n.to_string()),
                _ => {}
            }
            map = m;
        }
        let mut map = map.clone();
        for _ in 0..8 {
            match keyed::bound(self.symbols, &map, cx) {
                Some(abi::Bound::Subtype(t)) => map = t.clone(),
                _ => break,
            }
        }
        (map, props)
    }

    /// Whether the container `at` declares an enum `name` that has
    /// `arms`, each once and nothing else.
    fn holds(&self, at: &Scope, name: &str, arms: &[abi::Type], inside: &Context<'_>) -> bool {
        let sym = self.symbols;
        let path = abi::Path::new([name.to_string()]);
        let Some((loc, TypeDecl::Enum(e))) = sym.resolve_decl(&path, inside) else {
            return false;
        };
        let none = HashMap::new();
        let payloads: Option<Vec<abi::Type>> = e
            .arms
            .iter()
            .map(|a| match &a.payload[..] {
                [t] if !a.meta.attrs.fallback => Some(sym.absolute(t, inside, &none)),
                _ => None,
            })
            .collect();
        let here = loc.module == at.0 && loc.path[..loc.path.len() - 1] == at.1[..];
        let plain = e.carrier.is_none() && e.extends.is_empty();
        payloads.is_some_and(|ps| {
            here && plain && ps.len() == arms.len() && arms.iter().all(|a| ps.contains(a))
        })
    }

    /// The one enum a union alias declared in the container `at` that
    /// has `arms`.
    fn alias(&self, at: &Scope, arms: &[abi::Type], inside: &Context<'_>) -> Option<String> {
        let same = |(a, name): &&(Scope, String)| a == at && self.holds(at, name, arms, inside);
        let mut found = self.aliases.iter().filter(same);
        match (found.next(), found.next()) {
            (Some((_, name)), None) => Some(name.clone()),
            _ => None,
        }
    }
}
