//! The methods Zena's checker doesn't take, or types as another class's,
//! read off the classes as the bindings declare them.
//!
//! One is Zena's rule. A subclass's method under an inherited name is
//! either an override, of the inherited signature with its parameters, or
//! a new overload, which Zena takes only where no argument list fits both
//! it and an inherited signature: overlapping overloads are declared in
//! the base class. A new overload that overlaps one it inherits is left
//! out.
//!
//! Two are bugs of the checker, followed here only so that the bindings
//! compile, and each goes once Zena fixes it. The checker registers the
//! classes in source order, a superclass before its subclass, and checks
//! only a class's first method of a name: the later ones join the
//! overloads unchecked. A new overload joins the inherited method's own
//! list, which the classes that share the method read too, so:
//!
//! * a new overload is refused where it overlaps one a class registered
//!   earlier added to the same inherited method, though neither inherits
//!   the other's. The overlap is by the classes registered so far: one
//!   that isn't yet has no superclass.
//! * a later method that overrides an inherited signature stands after it
//!   among the overloads. A call runs the override and is typed by the
//!   inherited signature, so one with another result is left out.
//!
//! A reason that starts [`BUG`] is one of the two.

use std::collections::{HashMap, HashSet};

/// A Zena type, as far as overlap reads it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ty {
    /// A class, a primitive or `null`, with its type arguments.
    Named(String, Vec<Ty>),
    /// A type parameter: a class's by name, a method's by position.
    Param(String),
    Union(Vec<Ty>),
    Fn(Vec<Ty>, Box<Ty>),
    Tuple(Vec<Ty>),
    /// A type this doesn't read, which overlaps any other.
    Unknown,
}

impl Ty {
    /// Reads a type as the bindings write it. `named` gives a type
    /// parameter for its name, and a class's identity for its local name.
    pub(crate) fn parse(s: &str, named: &dyn Fn(&str) -> Option<Ty>) -> Ty {
        let mut p = Parser { s, at: 0, named };
        match p.union() {
            Some(t) if p.rest().is_empty() => t,
            _ => Ty::Unknown,
        }
    }

    fn subst(&self, of: &HashMap<&str, &Ty>) -> Ty {
        let all = |ts: &[Ty]| ts.iter().map(|t| t.subst(of)).collect();
        match self {
            Ty::Param(p) => of
                .get(p.as_str())
                .map_or_else(|| self.clone(), |t| (*t).clone()),
            Ty::Named(n, args) => Ty::Named(n.clone(), all(args)),
            Ty::Union(arms) => Ty::Union(all(arms)),
            Ty::Fn(params, result) => Ty::Fn(all(params), Box::new(result.subst(of))),
            Ty::Tuple(elems) => Ty::Tuple(all(elems)),
            Ty::Unknown => Ty::Unknown,
        }
    }
}

struct Parser<'a> {
    s: &'a str,
    at: usize,
    named: &'a dyn Fn(&str) -> Option<Ty>,
}

impl Parser<'_> {
    fn rest(&mut self) -> &str {
        self.at += self.s[self.at..].len() - self.s[self.at..].trim_start().len();
        &self.s[self.at..]
    }

    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.at += token.len();
        }
        found
    }

    fn word(&mut self) -> Option<&str> {
        let rest = self.rest();
        let len = rest
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$' | '.')))
            .unwrap_or(rest.len());
        (len > 0).then(|| {
            self.at += len;
            &self.s[self.at - len..self.at]
        })
    }

    fn union(&mut self) -> Option<Ty> {
        let mut arms = vec![self.primary()?];
        while self.eat("|") {
            arms.push(self.primary()?);
        }
        Some(match arms.len() {
            1 => arms.remove(0),
            _ => Ty::Union(arms),
        })
    }

    /// The types between brackets, each after its parameter's name if it
    /// has one, and whether a comma separates them.
    fn list(&mut self, close: &str) -> Option<(Vec<Ty>, bool)> {
        let mut items = Vec::new();
        let mut comma = false;
        while !self.eat(close) {
            let start = self.at;
            if !(self.word().is_some() && self.eat(":")) {
                self.at = start;
            }
            items.push(self.union()?);
            if self.eat(",") {
                comma = true;
            } else if !self.rest().starts_with(close) {
                return None;
            }
        }
        Some((items, comma))
    }

    fn primary(&mut self) -> Option<Ty> {
        if self.eat("(") {
            let (mut items, comma) = self.list(")")?;
            if self.eat("=>") {
                return Some(Ty::Fn(items, Box::new(self.union()?)));
            }
            return Some(match items.len() {
                1 if !comma => items.remove(0),
                _ => Ty::Tuple(items),
            });
        }
        if self.eat("[") {
            return Some(Ty::Tuple(self.list("]")?.0));
        }
        let name = self.word()?.to_string();
        if matches!(name.as_str(), "inline" | "var") {
            return self.primary();
        }
        let args = if self.eat("<") {
            self.list(">")?.0
        } else {
            Vec::new()
        };
        Some(match (self.named)(&name) {
            Some(Ty::Named(id, _)) => Ty::Named(id, args),
            Some(t) => t,
            None => Ty::Named(name, args),
        })
    }
}

/// A class as its bindings declare it.
#[derive(Clone, Debug)]
pub(crate) struct Class {
    /// What its methods are listed under, and [`Ty::Named`] names it by.
    pub id: String,
    pub tparams: Vec<String>,
    pub parent: Option<Ty>,
    /// In the order the class declares them.
    pub methods: Vec<Method>,
}

#[derive(Clone, Debug)]
pub(crate) struct Method {
    /// The member's key, as a skip lists it.
    pub key: String,
    pub is_static: bool,
    pub name: String,
    pub params: Vec<Ty>,
    pub result: Ty,
}

#[derive(Clone)]
struct Sig {
    owner: String,
    params: Vec<Ty>,
    result: Ty,
}

type Table = HashMap<(bool, String), usize>;

struct Checker<'a> {
    classes: HashMap<&'a str, &'a Class>,
    /// The classes registered so far, which alone have a superclass.
    registered: HashSet<&'a str>,
    /// Each method's overloads. A class shares one with its superclass
    /// until it overrides a signature of it.
    overloads: Vec<Vec<Sig>>,
    tables: HashMap<&'a str, Table>,
    /// The methods of a generic class at its type arguments.
    instances: HashMap<String, Table>,
    refused: HashMap<(String, String), String>,
}

/// How the reason starts for a method left out for a bug of Zena's, which
/// Zena would take once it's fixed.
pub(crate) const BUG: &str = "a Zena bug: ";

/// The methods of `classes` to leave out, by class and key, each with the
/// reason. `before` are the classes of the modules these import, which
/// Zena has checked by then.
pub(crate) fn refused(before: &[Class], classes: &[Class]) -> HashMap<(String, String), String> {
    let mut checker = Checker {
        classes: before
            .iter()
            .chain(classes)
            .map(|c| (c.id.as_str(), c))
            .collect(),
        registered: HashSet::new(),
        overloads: Vec::new(),
        tables: HashMap::new(),
        instances: HashMap::new(),
        refused: HashMap::new(),
    };
    for c in before {
        checker.register(c);
    }
    checker.refused.clear();
    for c in classes {
        checker.register(c);
    }
    checker.refused
}

impl<'a> Checker<'a> {
    fn register(&mut self, c: &'a Class) {
        if !self.registered.insert(&c.id) {
            return;
        }
        let parent = match &c.parent {
            Some(Ty::Named(p, _)) => self.classes.get(p.as_str()).copied(),
            _ => None,
        };
        if let Some(p) = parent {
            self.register(p);
        }
        let mut table = self.inherited(c);
        let mut own = HashSet::new();
        for m in &c.methods {
            let key = (m.is_static, m.name.clone());
            let sig = Sig {
                owner: c.id.clone(),
                params: m.params.clone(),
                result: m.result.clone(),
            };
            let Some(&at) = table.get(&key) else {
                table.insert(key.clone(), self.overloads.len());
                self.overloads.push(vec![sig]);
                own.insert(key);
                continue;
            };
            let same = |s: &&Sig| s.owner != c.id && s.params == m.params;
            if own.contains(&key) {
                match self.overloads[at].iter().find(same) {
                    Some(s) if s.result != m.result => {
                        let why = format!(
                            "{BUG}an override after the class's first `{}` is typed as `{}`'s",
                            m.name, s.owner
                        );
                        self.refuse(c, m, why);
                    }
                    _ => self.overloads[at].push(sig),
                }
            } else if self.overloads[at].iter().any(|s| s.params == m.params) {
                let mut overloads = vec![sig];
                overloads.extend(
                    self.overloads[at]
                        .iter()
                        .filter(|s| s.params != m.params)
                        .cloned(),
                );
                table.insert(key.clone(), self.overloads.len());
                self.overloads.push(overloads);
                own.insert(key);
            } else if let Some(s) = self.overloads[at].iter().find(|s| self.overlap(s, m)) {
                let why = if self.extends(&c.id, &s.owner) {
                    format!(
                        "an overload that overlaps the `{}` it inherits from `{}`, which Zena takes none of in a subclass",
                        m.name, s.owner
                    )
                } else {
                    format!(
                        "{BUG}an overload is held to `{}`'s `{}`, which the class doesn't inherit",
                        s.owner, m.name
                    )
                };
                self.refuse(c, m, why);
            } else {
                self.overloads[at].push(sig);
                own.insert(key);
            }
        }
        self.tables.insert(&c.id, table);
    }

    fn refuse(&mut self, c: &Class, m: &Method, why: String) {
        self.refused.insert((c.id.clone(), m.key.clone()), why);
    }

    /// The methods a class starts from: its superclass's, at the type
    /// arguments it extends it with.
    fn inherited(&mut self, c: &Class) -> Table {
        let Some(parent @ Ty::Named(p, args)) = &c.parent else {
            return Table::new();
        };
        let (Some(pc), Some(table)) = (self.classes.get(p.as_str()), self.tables.get(p.as_str()))
        else {
            return Table::new();
        };
        if args.is_empty() || pc.tparams.is_empty() {
            return table.clone();
        }
        let instance = format!("{parent:?}");
        if let Some(t) = self.instances.get(&instance) {
            return t.clone();
        }
        let of: HashMap<&str, &Ty> = pc.tparams.iter().map(String::as_str).zip(args).collect();
        let mut out = Table::new();
        for (key, &at) in table {
            let overloads = self.overloads[at]
                .iter()
                .map(|s| Sig {
                    owner: s.owner.clone(),
                    params: s.params.iter().map(|t| t.subst(&of)).collect(),
                    result: s.result.subst(&of),
                })
                .collect();
            out.insert(key.clone(), self.overloads.len());
            self.overloads.push(overloads);
        }
        self.instances.insert(instance, out.clone());
        out
    }

    /// A registered class's superclass, at the class's type arguments.
    fn superclass(&self, class: &str, args: &[Ty]) -> Option<Ty> {
        let c = self
            .classes
            .get(class)
            .filter(|_| self.registered.contains(class))?;
        let of: HashMap<&str, &Ty> = c.tparams.iter().map(String::as_str).zip(args).collect();
        Some(c.parent.as_ref()?.subst(&of))
    }

    fn extends(&self, class: &str, ancestor: &str) -> bool {
        let mut at = self.superclass(class, &[]);
        while let Some(Ty::Named(c, args)) = at {
            if c == ancestor {
                return true;
            }
            at = self.superclass(&c, &args);
        }
        false
    }

    /// Whether some argument list fits both signatures.
    fn overlap(&self, s: &Sig, m: &Method) -> bool {
        s.params.len() == m.params.len()
            && s.params
                .iter()
                .zip(&m.params)
                .all(|(a, b)| self.may_overlap(a, b))
    }

    /// Whether a value may be of both types: one is assignable to the
    /// other, or an arm of a union is. A parameter typed by a type
    /// parameter takes any value.
    fn may_overlap(&self, a: &Ty, b: &Ty) -> bool {
        if self.assignable(a, b) || self.assignable(b, a) {
            return true;
        }
        match (a, b) {
            (Ty::Param(_), _) | (_, Ty::Param(_)) => true,
            (Ty::Union(arms), other) | (other, Ty::Union(arms)) => {
                arms.iter().any(|arm| self.may_overlap(arm, other))
            }
            _ => false,
        }
    }

    /// Zena's assignability: a type parameter is assignable to itself
    /// alone. A type this doesn't read is taken to be.
    fn assignable(&self, a: &Ty, b: &Ty) -> bool {
        if a == b {
            return true;
        }
        match (a, b) {
            (Ty::Unknown, _) | (_, Ty::Unknown) => true,
            (Ty::Union(arms), _) => arms.iter().all(|arm| self.assignable(arm, b)),
            (_, Ty::Union(arms)) => arms.iter().any(|arm| self.assignable(a, arm)),
            // One written without its arguments is at its defaults, which this doesn't read.
            (Ty::Named(x, xs), Ty::Named(y, ys)) if x == y => {
                xs.len() != ys.len() || xs.iter().zip(ys).all(|(x, y)| self.same(x, y))
            }
            (Ty::Named(x, xs), Ty::Named(..)) => self
                .superclass(x, xs)
                .is_some_and(|parent| self.assignable(&parent, b)),
            // A function takes a call that passes it more arguments.
            (Ty::Fn(ps, r), Ty::Fn(qs, s)) => {
                ps.len() <= qs.len()
                    && ps.iter().zip(qs).all(|(p, q)| self.assignable(q, p))
                    && self.assignable(r, s)
            }
            (Ty::Tuple(xs), Ty::Tuple(ys)) => {
                xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| self.assignable(x, y))
            }
            _ => false,
        }
    }

    /// Whether two type arguments are one type, as far as this reads them.
    fn same(&self, a: &Ty, b: &Ty) -> bool {
        self.assignable(a, b) && self.assignable(b, a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ty(s: &str) -> Ty {
        Ty::parse(s, &|name| (name == "T").then(|| Ty::Param("T".into())))
    }

    fn class(id: &str, parent: Option<&str>, methods: &[(&str, &str, &str)]) -> Class {
        let (id, tparams) = match id.split_once('<') {
            Some((id, _)) => (id, vec!["T".to_string()]),
            None => (id, Vec::new()),
        };
        let methods = methods.iter().map(|(name, params, result)| {
            let Ty::Fn(params, _) = ty(&format!("({params}) => void")) else {
                panic!("{params}")
            };
            Method {
                key: format!("{id}#{name}({})", params.len()),
                is_static: name.starts_with("static "),
                name: name.trim_start_matches("static ").into(),
                params,
                result: ty(result),
            }
        });
        Class {
            id: id.into(),
            tparams,
            parent: parent.map(ty),
            methods: methods.collect(),
        }
    }

    fn keys(before: &[Class], classes: &[Class]) -> Vec<String> {
        let mut keys: Vec<String> = refused(before, classes).into_keys().map(|k| k.1).collect();
        keys.sort();
        keys
    }

    #[test]
    fn reads_the_types_the_bindings_write() {
        let named = |n: &str, args: Vec<Ty>| Ty::Named(n.into(), args);
        let null = || named("null", vec![]);
        assert_eq!(
            ty("(a0: Event, a1: Set<T>) => externref | null"),
            Ty::Fn(
                vec![
                    named("Event", vec![]),
                    named("Set", vec![Ty::Param("T".into())])
                ],
                Box::new(Ty::Union(vec![named("externref", vec![]), null()]))
            )
        );
        assert_eq!(
            ty("((a0: String) => void) | null"),
            Ty::Union(vec![
                Ty::Fn(
                    vec![named("String", vec![])],
                    Box::new(named("void", vec![]))
                ),
                null()
            ])
        );
        assert_eq!(
            ty("inline (true, T) | inline (false, _)"),
            Ty::Union(vec![
                Ty::Tuple(vec![named("true", vec![]), Ty::Param("T".into())]),
                Ty::Tuple(vec![named("false", vec![]), named("_", vec![])])
            ])
        );
        assert_eq!(
            ty("array<var externref | null>"),
            named(
                "array",
                vec![Ty::Union(vec![named("externref", vec![]), null()])]
            )
        );
        assert_eq!(ty("Map<String, {x}>"), Ty::Unknown);
    }

    /// An override takes the inherited signature's place. An overload that
    /// some argument fits as it does an inherited signature is refused,
    /// through a generic superclass's type arguments too. A type parameter
    /// takes any argument, and a callback over one takes no other callback.
    #[test]
    fn overload_overlapping_an_inherited_signature() {
        let classes = [
            class("Element", None, &[]),
            class(
                "HTMLCollectionBase",
                None,
                &[
                    ("at", "i: u32", "Element | null"),
                    ("setAt", "i: u32, value: Element", "void"),
                    ("forEach", "f: (a0: Element) => void", "void"),
                ],
            ),
            class(
                "HTMLCollectionOf<T>",
                Some("HTMLCollectionBase"),
                &[
                    ("at", "i: u32", "Option<T>"),
                    ("setAt", "i: u32, value: T", "void"),
                    ("forEach", "f: (a0: T) => void", "void"),
                ],
            ),
            class(
                "Set<T>",
                None,
                &[
                    ("forEach", "f: (a0: T, a1: Set<T>) => void", "void"),
                    ("add", "value: T", "void"),
                ],
            ),
            class(
                "CustomStateSet",
                Some("Set<String>"),
                &[
                    (
                        "forEach",
                        "f: (a0: String, a1: CustomStateSet) => void",
                        "void",
                    ),
                    ("add", "value: String", "void"),
                    ("add", "value: i32", "void"),
                ],
            ),
        ];
        assert_eq!(
            keys(&[], &classes),
            ["CustomStateSet#forEach(1)", "HTMLCollectionOf#setAt(2)"]
        );
        assert_eq!(
            keys(&classes[..4], &classes[4..]),
            ["CustomStateSet#forEach(1)"]
        );
    }

    /// A class's overload is held against the classes that share its
    /// superclass: one registered later is refused an overload that
    /// overlaps it, where the classes that make it overlap are registered.
    #[test]
    fn overload_overlapping_another_class_s() {
        let listener = |event: &str| format!("kind: String, listener: (a0: {event}) => void");
        let target = |id: &str, event: &str| {
            class(
                id,
                Some("EventTarget"),
                &[("add", &listener(event), "void")],
            )
        };
        let classes = [
            target("AbortSignal", "Event"),
            // `AnimationPlaybackEvent` isn't registered by then.
            target("Animation", "AnimationPlaybackEvent"),
            class("AnimationPlaybackEvent", Some("Event"), &[]),
            class("CookieChangeEvent", Some("Event"), &[]),
            target("CookieStore", "CookieChangeEvent"),
            class("Event", None, &[]),
            class(
                "EventTarget",
                None,
                &[("add", "kind: String, callback: Listener | null", "void")],
            ),
            // The same signature overrides the other class's.
            target("MediaDevices", "Event"),
        ];
        let refused = refused(&[], &classes);
        assert_eq!(refused.len(), 1, "{refused:?}");
        let why = &refused[&("CookieStore".to_string(), "CookieStore#add(2)".to_string())];
        assert_eq!(
            why,
            "a Zena bug: an overload is held to `AbortSignal`'s `add`, which the class doesn't inherit"
        );
    }

    /// Only a class's first method of a name overrides. A later one stands
    /// after the signature it would override, whose result its calls are
    /// typed with, so it is left out where its own is another.
    #[test]
    fn override_after_the_first() {
        let classes = [
            class(
                "DOMPointReadOnly",
                None,
                &[
                    ("static fromPoint", "", "DOMPointReadOnly"),
                    (
                        "static fromPoint",
                        "other: DOMPointInit",
                        "DOMPointReadOnly",
                    ),
                    ("static fromMatrix", "", "String"),
                    ("static fromMatrix", "other: DOMMatrixInit", "String"),
                    ("matrixTransform", "", "DOMPoint"),
                    ("matrixTransform", "matrix: DOMMatrixInit", "DOMPoint"),
                ],
            ),
            class(
                "DOMPoint",
                Some("DOMPointReadOnly"),
                &[
                    ("static fromPoint", "", "DOMPoint"),
                    ("static fromPoint", "other: DOMPointInit", "DOMPoint"),
                    ("static fromMatrix", "", "String"),
                    ("static fromMatrix", "other: DOMMatrixInit", "String"),
                    ("matrixTransform", "", "DOMPoint"),
                    ("matrixTransform", "matrix: DOMMatrixInit", "DOMMatrix"),
                ],
            ),
        ];
        assert_eq!(
            keys(&[], &classes),
            [
                "DOMPoint#matrixTransform(1)",
                "DOMPoint#static fromPoint(1)"
            ]
        );
    }
}
