//! Valid IRs, by construction from IR.md's rules.
//!
//! The generator is the validator's dual, written from the spec and not
//! from `validate.rs`: where the validator is a predicate on a type in a
//! position, this samples it. A disagreement between the two is a finding
//! in one of the spec, the validator and this file.
//!
//! It works in two passes, as the producer does. The first names every
//! declaration with its kind and type parameters, so the second can refer
//! to any of them, forwards included, while it writes members, arms and
//! alias bodies for the position each type stands in.

use ts_gen_abi::ir::*;
use ts_gen_abi::validate::WELL_KNOWN_SYMBOLS;

use crate::source::Source;

const NAMESPACE: &str = "ns";
const MODULE: &str = "node:fuzz";

pub fn ir(src: &mut Source) -> Ir {
    let mut g = Valid {
        src,
        world: World::default(),
        next: 0,
        no_alias: false,
        alias_args: false,
        alias_body: false,
        wired: false,
        enums_before: None,
    };
    g.declare();
    g.fill()
}

/// Where a declaration lives, which is how it's referred to.
#[derive(Clone, Copy, PartialEq)]
enum Home {
    Top,
    Namespace,
    Module,
}

impl Home {
    fn path(self, name: &str) -> Path {
        match self {
            Home::Top => Path::new([name]),
            Home::Namespace => Path::new([NAMESPACE, name]),
            Home::Module => Path::in_module(MODULE, [name]),
        }
    }
}

struct ClassSig {
    name: String,
    home: Home,
    kind: ClassKind,
    export: bool,
    tparams: Vec<TypeParam>,
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// Unit arms with literals, on an `i32` index.
    Literal,
    /// Numeric values on an integer carrier.
    Carrier(Scalar),
    /// Payload arms the bridge can tell apart, one per kind of test: an
    /// enum a `union` parameter can take (§7).
    Union,
    /// Payload arms of any types, flattened.
    Payload,
    /// `(Str)` arms ending in a `@fallback`: an enum `throws` can name.
    Error,
}

struct EnumSig {
    name: String,
    home: Home,
    shape: Shape,
    /// The enum this one extends, by index.
    base: Option<usize>,
}

struct AliasSig {
    name: String,
    home: Home,
    tparams: usize,
}

#[derive(Default)]
struct World {
    classes: Vec<ClassSig>,
    enums: Vec<EnumSig>,
    aliases: Vec<AliasSig>,
    /// Payload enums whose arms the bridge can tell apart, for `union`.
    unions: Vec<usize>,
}

/// What a type nested in another may be.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    /// Any value.
    Value,
    /// An array's element: not `unit`.
    Elem,
    /// A type argument: not `buffer`, which has no box.
    Arg,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Import,
    Export,
}

struct Valid<'s, 'a> {
    src: &'s mut Source<'a>,
    world: World,
    next: u32,
    /// Inside an alias's body or a reference's arguments to one, where no
    /// alias is named: a body that names one could recurse, and the
    /// arguments are in the README's gaps.
    no_alias: bool,
    /// Inside a reference's arguments to an alias, where no payload enum
    /// is named either: its payloads could name the alias (the README's gaps).
    alias_args: bool,
    /// Inside an alias's body, where `?` applies to no type parameter: an
    /// argument could be `unit`, or have its own (the README's gaps).
    alias_body: bool,
    /// Inside an array's element, or an alias's arguments or body, where
    /// no type is `unit` or a literal type (the README's gaps).
    wired: bool,
    /// Inside an enum's payload, the enums it can name: those declared
    /// before it, so that no enum holds itself.
    enums_before: Option<usize>,
}

const VEC_ELEMS: [Scalar; 11] = [
    Scalar::U8,
    Scalar::I8,
    Scalar::I16,
    Scalar::U16,
    Scalar::I32,
    Scalar::U32,
    Scalar::I64,
    Scalar::U64,
    Scalar::F16,
    Scalar::F32,
    Scalar::F64,
];

const CARRIERS: [Scalar; 8] = [
    Scalar::U8,
    Scalar::I8,
    Scalar::I16,
    Scalar::U16,
    Scalar::I32,
    Scalar::U32,
    Scalar::I64,
    Scalar::U64,
];

/// JS globals an error arm can match.
const ERROR_CLASSES: &[&str] = &["TypeError", "RangeError", "DOMException", "SyntaxError"];

fn named(path: Path, args: Vec<Type>) -> Type {
    Type::Named(TypeRef { path, args })
}

fn meta() -> Meta {
    Meta::default()
}

const DOCS: &[&str] = &[
    "A value.",
    "Two\nlines.",
    "",
    "  indented",
    "`code` and \"quotes\"",
];

fn js(entries: Vec<JsEntry>) -> Meta {
    Meta {
        attrs: Attrs {
            js: entries,
            ..Attrs::default()
        },
        ..Meta::default()
    }
}

impl Valid<'_, '_> {
    fn fresh(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{}", self.next)
    }

    fn home(&mut self) -> Home {
        match self.src.below(6) {
            0..=3 => Home::Top,
            4 => Home::Namespace,
            _ => Home::Module,
        }
    }

    /// Pass 1: every declaration's name, kind and type parameters.
    fn declare(&mut self) {
        for _ in 0..self.src.count(4) {
            let kind = match self.src.flip() {
                false => ClassKind::Class,
                true => ClassKind::Interface,
            };
            let export = kind == ClassKind::Class && self.src.chance(40);
            // An exported class is the language's own: it's declared at the
            // top level, and JS can't name its type arguments (§13, §17).
            let home = if export { Home::Top } else { self.home() };
            let tparams = if export { Vec::new() } else { self.tparams() };
            let name = self.fresh("C");
            self.world.classes.push(ClassSig {
                name,
                home,
                kind,
                export,
                tparams,
            });
        }
        for _ in 0..self.src.count(4) {
            let (shape, base) = self.enum_shape();
            let sig = EnumSig {
                name: self.fresh("E"),
                home: self.home(),
                shape,
                base,
            };
            self.world.enums.push(sig);
        }
        for _ in 0..self.src.count(2) {
            let sig = AliasSig {
                name: self.fresh("A"),
                home: self.home(),
                tparams: self.src.count(1),
            };
            self.world.aliases.push(sig);
        }
    }

    /// A new enum's shape, its own or the shape of an earlier enum it
    /// extends.
    fn enum_shape(&mut self) -> (Shape, Option<usize>) {
        let earlier = self.world.enums.len();
        if earlier > 0 && self.src.chance(64) {
            let base = self.src.below(earlier);
            let shape = self.world.enums[base].shape;
            // A carrier enum's values are an open set already.
            if !matches!(shape, Shape::Carrier(_)) {
                return (shape, Some(base));
            }
        }
        let shape = match self.src.below(5) {
            0 => Shape::Literal,
            1 => Shape::Carrier(*self.src.pick(&CARRIERS)),
            2 => Shape::Union,
            3 => Shape::Payload,
            _ => Shape::Error,
        };
        (shape, None)
    }

    /// Type parameters of a class being declared, bounded only by what's
    /// already declared.
    fn tparams(&mut self) -> Vec<TypeParam> {
        let names = ["T", "U"];
        (0..self.src.count(2))
            .map(|i| {
                let bound = match self.src.below(5) {
                    0 | 1 => None,
                    2 => Some(Bound::Subtype(Type::Any)),
                    3 if !self.world.classes.is_empty() => {
                        let c = self.src.below(self.world.classes.len());
                        // An alias's body can take the bound as its
                        // argument, so it has no literal type either.
                        let outer = std::mem::replace(&mut self.wired, true);
                        let bound = self.class_ref(c, &[]);
                        self.wired = outer;
                        Some(Bound::Subtype(bound))
                    }
                    _ => Some(Bound::In(match self.src.below(3) {
                        0 => vec![Type::StrBox, Type::Scalar(Scalar::F64)],
                        1 => vec![Type::Str, Type::Scalar(Scalar::U8), Type::Any],
                        _ => vec![Type::ScalarBox(Scalar::U32)],
                    })),
                };
                let default = match (&bound, self.src.chance(64)) {
                    (_, false) => None,
                    (Some(Bound::In(set)), _) => Some(self.src.pick(set).clone()),
                    (Some(Bound::Subtype(t)), _) => Some(t.clone()),
                    (_, _) => Some(Type::Unit),
                };
                TypeParam {
                    name: names[i].into(),
                    bound,
                    default,
                }
            })
            .collect()
    }

    /// The arguments a reference to class `c` gives: one per parameter,
    /// each inside its bound.
    fn class_ref(&mut self, c: usize, scope: &[String]) -> Type {
        let bounds: Vec<Option<Bound>> = self.world.classes[c]
            .tparams
            .iter()
            .map(|p| p.bound.clone())
            .collect();
        let args = bounds
            .into_iter()
            .map(|b| match b {
                Some(Bound::In(set)) => self.src.pick(&set).clone(),
                Some(Bound::Subtype(Type::Any)) => self.object(scope),
                Some(Bound::Subtype(t)) => t,
                _ => self.nested(Slot::Arg, scope, 1),
            })
            .collect();
        let sig = &self.world.classes[c];
        named(sig.home.path(&sig.name), args)
    }

    /// A type every position takes and no rule singles out: not `unit`,
    /// `buffer` or a nullable.
    fn object(&mut self, scope: &[String]) -> Type {
        match self.src.below(4) {
            0 => Type::Any,
            1 => Type::StrBox,
            2 => Type::Scalar(*self.src.pick(&Scalar::ALL)),
            _ => self.reference(scope).unwrap_or(Type::Str),
        }
    }

    /// A reference to a declaration or a type parameter in scope.
    fn reference(&mut self, scope: &[String]) -> Option<Type> {
        let (classes, enums, aliases) = (
            self.world.classes.len(),
            self.enums_before.unwrap_or(self.world.enums.len()),
            match self.no_alias {
                true => 0,
                false => self.world.aliases.len(),
            },
        );
        let total = classes + enums + aliases + scope.len();
        if total == 0 {
            return None;
        }
        let i = self.src.below(total);
        let mut t = self.reference_to(i, classes, enums, aliases, scope);
        // `.A` is `A` from the top level, which is where a lexical path to
        // a top-level or namespaced declaration ends up anyway.
        if let Type::Named(r) = &mut t {
            let declared = i < classes + enums + aliases;
            if declared && r.path.base == Base::Lexical && self.src.chance(24) {
                r.path.base = Base::Root;
            }
        }
        Some(t)
    }

    fn reference_to(
        &mut self,
        i: usize,
        classes: usize,
        enums: usize,
        aliases: usize,
        scope: &[String],
    ) -> Type {
        if i < classes {
            self.class_ref(i, scope)
        } else if i < classes + enums {
            let e = &self.world.enums[i - classes];
            if self.alias_args && matches!(e.shape, Shape::Payload | Shape::Union) {
                return Type::Str;
            }
            named(e.home.path(&e.name), Vec::new())
        } else if i < classes + enums + aliases {
            let n = self.world.aliases[i - classes - enums].tparams;
            let outer = (self.alias_args, self.wired);
            (self.no_alias, self.alias_args, self.wired) = (true, true, true);
            let args = (0..n).map(|_| self.nested(Slot::Arg, scope, 1)).collect();
            self.no_alias = false;
            (self.alias_args, self.wired) = outer;
            let a = &self.world.aliases[i - classes - enums];
            named(a.home.path(&a.name), args)
        } else {
            Type::named([scope[i - classes - enums - aliases].as_str()])
        }
    }

    fn leaf(&mut self, slot: Slot, scope: &[String]) -> Type {
        match self.src.below(13) {
            0 => Type::Str,
            1 | 2 => Type::Scalar(*self.src.pick(&Scalar::ALL)),
            3 => Type::Any,
            4 => Type::ScalarBox(*self.src.pick(&Scalar::ALL)),
            5 => Type::StrBox,
            6 => Type::BigInt,
            7 => Type::BigIntBox,
            8 if slot != Slot::Arg => Type::Buffer,
            9 if slot != Slot::Elem && !self.wired => Type::Unit,
            10 => Type::UnitBox,
            11 if slot == Slot::Value && !self.wired => Type::Lit(match self.src.below(3) {
                0 => Literal::Bool(self.src.flip()),
                1 => Literal::Int(self.src.byte() as i64 - 128),
                _ => Literal::Str(self.fresh("key")),
            }),
            _ => self.reference(scope).unwrap_or(Type::Str),
        }
    }

    /// A type valid nested in another, and so in every position.
    fn nested(&mut self, slot: Slot, scope: &[String], depth: u32) -> Type {
        if depth == 0 {
            return self.leaf(slot, scope);
        }
        let d = depth - 1;
        match self.src.below(16) {
            0..=6 => self.leaf(slot, scope),
            7 => Type::Vec(Box::new(Type::Scalar(*self.src.pick(&VEC_ELEMS)))),
            8 => Type::VecBox(Box::new(Type::Scalar(*self.src.pick(&VEC_ELEMS)))),
            9 | 10 => {
                let boxed = self.src.flip();
                let outer = std::mem::replace(&mut self.wired, true);
                let elem = Box::new(self.nested(Slot::Elem, scope, d));
                self.wired = outer;
                match boxed {
                    false => Type::Array(elem),
                    true => Type::ArrBox(elem),
                }
            }
            11 => {
                let elems = (0..1 + self.src.count(2))
                    .map(|_| self.nested(Slot::Value, scope, d))
                    .collect();
                match self.src.flip() {
                    false => Type::Tuple(elems),
                    true => Type::TupleBox(elems),
                }
            }
            12 => self.future(scope, d),
            13 => Type::Fn(Box::new(self.function(scope, d))),
            _ => self.nullable(slot, scope, d),
        }
    }

    /// `T?` or `T??`, of a `T` that isn't `unit` or itself nullable.
    fn nullable(&mut self, slot: Slot, scope: &[String], depth: u32) -> Type {
        let mut inner = self.nested(slot, scope, depth);
        while let Type::Nullable(t, _) = inner {
            inner = *t;
        }
        if inner == Type::Unit {
            inner = Type::Str;
        }
        let param = |t: &Type| matches!(t, Type::Named(r) if r.args.is_empty() && scope.contains(&r.path.segments[0]));
        if self.alias_body && param(&inner) {
            return inner;
        }
        match self.src.below(4) {
            // `@js(null)` isn't for a `T??` or its inner `T?` (§9), and
            // `Unit??` is in the README's gaps.
            0 if inner != Type::UnitBox => {
                Type::Nullable(Box::new(Type::Nullable(Box::new(inner), false)), false)
            }
            1 => Type::Nullable(Box::new(inner), true),
            _ => Type::Nullable(Box::new(inner), false),
        }
    }

    fn future(&mut self, scope: &[String], depth: u32) -> Type {
        let value = match self.src.below(6) {
            0 => Type::Never,
            1 => Type::Unit,
            _ => self.nested(Slot::Value, scope, depth),
        };
        let error = self.throws().unwrap_or_else(Path::err);
        Type::Future(Box::new(value), error)
    }

    fn function(&mut self, scope: &[String], depth: u32) -> FnType {
        let mut params: Vec<Type> = (0..self.src.count(3))
            .map(|_| self.nested(Slot::Value, scope, depth))
            .collect();
        let rest = self.src.chance(32);
        if rest {
            let elem = Box::new(self.nested(Slot::Elem, scope, depth));
            params.push(match self.src.flip() {
                false => Type::Array(elem),
                true => Type::ArrBox(elem),
            });
        }
        FnType {
            params,
            rest,
            result: self.result(scope, depth),
            throws: self.throws(),
        }
    }

    /// `None`, the built-in `err`, or an enum `throws` can name.
    fn throws(&mut self) -> Option<Path> {
        let errors: Vec<Path> = self
            .world
            .enums
            .iter()
            .filter(|e| e.shape == Shape::Error)
            .map(|e| e.home.path(&e.name))
            .collect();
        match self.src.below(6) {
            0..=2 => None,
            3 => Some(Path::err()),
            _ if errors.is_empty() => Some(Path::err()),
            _ => Some(self.src.pick(&errors).clone()),
        }
    }

    fn result(&mut self, scope: &[String], depth: u32) -> Type {
        match self.src.below(8) {
            0 => Type::Unit,
            1 => Type::Never,
            _ => self.nested(Slot::Value, scope, depth),
        }
    }

    /// The type of a parameter of a member in `role`. An import's own
    /// parameter can be a view, which nothing else can.
    fn param_type(&mut self, role: Role, scope: &[String]) -> Type {
        if role == Role::Import && self.src.chance(40) {
            let elem = Box::new(Type::Scalar(*self.src.pick(&VEC_ELEMS)));
            return match self.src.below(5) {
                0 => Type::View {
                    mutable: false,
                    elem: Box::new(Type::Buffer),
                },
                1 | 2 => Type::View {
                    mutable: self.src.flip(),
                    elem,
                },
                _ => {
                    let view = Type::View {
                        mutable: self.src.flip(),
                        elem,
                    };
                    Type::Nullable(Box::new(view), false)
                }
            };
        }
        match (role, self.nested(Slot::Value, scope, 3)) {
            // `@js(null)` says how absence reaches JS, where an export's
            // own parameter never goes (§7).
            (Role::Export, Type::Nullable(t, true)) => Type::Nullable(t, false),
            (_, t) => t,
        }
    }

    fn params(&mut self, role: Role, scope: &[String], max: usize) -> Vec<Param> {
        (0..self.src.count(max))
            .map(|i| {
                let mut ty = self.param_type(role, scope);
                let callback = matches!(&ty, Type::Fn(_))
                    || matches!(&ty, Type::Nullable(t, _) if matches!(**t, Type::Fn(_)));
                let view = matches!(ty, Type::View { .. });
                let mut union = false;
                if role == Role::Import && !self.world.unions.is_empty() && self.src.chance(32) {
                    let e = &self.world.enums[*self.src.pick(&self.world.unions)];
                    ty = named(e.home.path(&e.name), Vec::new());
                    if self.src.flip() {
                        ty = Type::Nullable(Box::new(ty), self.src.flip());
                    }
                    union = true;
                }
                Param {
                    name: format!("p{i}"),
                    ty,
                    once: role == Role::Import && callback && !union && self.src.chance(64),
                    unshared: view && !union && self.src.chance(64),
                    union,
                    span: Span::default(),
                }
            })
            .collect()
    }

    /// `@js(args = (...))` over `params`: each once, in any order, among
    /// constants, with a trailing sequence spread.
    fn args(&mut self, params: &[Param]) -> Vec<Telem> {
        let mut elems: Vec<Telem> = params
            .iter()
            .map(|p| Telem::Param(p.name.clone()))
            .collect();
        let spread = match params.last() {
            Some(p) if matches!(p.ty, Type::Array(_) | Type::Vec(_)) && self.src.flip() => {
                elems.pop();
                Some(Telem::Spread(p.name.clone()))
            }
            _ => None,
        };
        for i in (1..elems.len()).rev() {
            elems.swap(i, self.src.below(i + 1));
        }
        for _ in 0..self.src.count(2) {
            let at = self.src.below(elems.len() + 1);
            let constant = match self.src.below(5) {
                0 => Telem::Undefined,
                1 => Telem::Lit(Literal::Null),
                2 => Telem::Lit(Literal::Bool(self.src.flip())),
                3 => Telem::Lit(Literal::Int(self.src.byte() as i64 - 128)),
                _ => Telem::Lit(Literal::Str(self.fresh("k"))),
            };
            elems.insert(at, constant);
        }
        elems.extend(spread);
        elems
    }

    fn member(&mut self, kind: MemberKind, role: Role, scope: &[String]) -> Member {
        let (tparams, mut scope) = match (&kind, self.src.chance(32)) {
            (MemberKind::Method(_), true) => (
                vec![TypeParam {
                    name: "M".into(),
                    bound: None,
                    default: None,
                }],
                scope.to_vec(),
            ),
            _ => (Vec::new(), scope.to_vec()),
        };
        scope.extend(tparams.iter().map(|p| p.name.clone()));
        let (params, result) = match &kind {
            MemberKind::Method(_) => (self.params(role, &scope, 3), self.result(&scope, 3)),
            MemberKind::Get(_) => {
                let value = match self.result(&scope, 3) {
                    Type::Unit | Type::Never => Type::Str,
                    t => t,
                };
                (Vec::new(), value)
            }
            MemberKind::Set(_) => {
                let mut params = self.params(role, &scope, 1);
                if params.is_empty() {
                    params.push(Param {
                        name: "value".into(),
                        ty: Type::Str,
                        once: false,
                        unshared: false,
                        union: false,
                        span: Span::default(),
                    });
                }
                (params, Type::Unit)
            }
            MemberKind::New(_) => (self.params(role, &scope, 3), Type::Unit),
        };
        let mut entries = Vec::new();
        let renamed = self.src.chance(24);
        if renamed && !matches!(kind, MemberKind::New(_)) {
            entries.push(JsEntry::Name(self.fresh("js")));
        }
        if !params.is_empty() && self.src.chance(40) {
            entries.push(JsEntry::Args(match kind {
                // A setter assigns its one value.
                MemberKind::Set(_) => vec![Telem::Param(params[0].name.clone())],
                _ => self.args(&params),
            }));
        }
        let mut meta = js(entries);
        if self.src.chance(24) {
            meta.doc = Some(self.src.pick(DOCS).to_string());
        }
        Member {
            meta,
            export: false,
            is_static: false,
            kind,
            tparams,
            params,
            result,
            throws: self.throws(),
        }
    }

    fn class(&mut self, c: usize) -> Class {
        let sig = &self.world.classes[c];
        let (kind, export, home) = (sig.kind, sig.export, sig.home);
        let name = sig.name.clone();
        let tparams = sig.tparams.clone();
        let scope: Vec<String> = tparams.iter().map(|p| p.name.clone()).collect();
        let role = match export {
            true => Role::Export,
            false => Role::Import,
        };
        // Parents are imported classes declared before this one, so the
        // hierarchy has no cycle. An exported class extends at most one,
        // and no interface (§17).
        let mut extends = Vec::new();
        for _ in 0..self.src.count(if export { 1 } else { 2 }) {
            if c == 0 {
                break;
            }
            let p = self.src.below(c);
            let parent = &self.world.classes[p];
            if parent.export || export && parent.kind != ClassKind::Class {
                continue;
            }
            if let Type::Named(r) = self.class_ref(p, &scope) {
                if !extends.contains(&r) {
                    extends.push(r);
                }
            }
        }
        // A module's unexported declaration has no JS value to construct
        // or to read a static from (§5).
        let value = !(home == Home::Module && kind == ClassKind::Interface);
        let mut members = Vec::new();
        for _ in 0..self.src.count(4) {
            let n = self.fresh("m");
            let mut m = match self.src.below(8) {
                0..=3 => self.member(MemberKind::Method(n), role, &scope),
                4 => self.member(MemberKind::Get(n), role, &scope),
                5 => self.member(MemberKind::Set(n), role, &scope),
                6 if kind == ClassKind::Class => self.member(MemberKind::New(None), role, &scope),
                _ if kind == ClassKind::Class => {
                    self.member(MemberKind::New(Some(n)), role, &scope)
                }
                // A dictionary interface is made as `{}` (§6).
                _ => Member {
                    meta: js(vec![JsEntry::Object]),
                    export: false,
                    is_static: false,
                    kind: MemberKind::New(None),
                    tparams: Vec::new(),
                    params: Vec::new(),
                    result: Type::Unit,
                    throws: None,
                },
            };
            let constructor = matches!(m.kind, MemberKind::New(_));
            if !constructor && m.meta.attrs.js.rename().is_none() && self.src.chance(16) {
                let symbol = *self.src.pick(WELL_KNOWN_SYMBOLS);
                m.meta.attrs.js.push(JsEntry::Symbol(symbol.into()));
            }
            if !value && constructor && m.meta.attrs.js != [JsEntry::Object] {
                continue;
            }
            m.is_static = value && !constructor && self.src.chance(48);
            // Every other member has a name of its own, and so a key of
            // its own.
            let unnamed = |m: &Member| m.kind == MemberKind::New(None);
            if unnamed(&m) && members.iter().any(unnamed) {
                continue;
            }
            members.push(m);
        }
        Class {
            meta: meta(),
            kind,
            export,
            name,
            tparams,
            extends,
            assoc: Vec::new(),
            members,
        }
    }

    fn enumeration(&mut self, e: usize) -> Enum {
        let sig = &self.world.enums[e];
        let (shape, name) = (sig.shape, sig.name.clone());
        let base = sig.base.map(|b| {
            let b = &self.world.enums[b];
            b.home.path(&b.name)
        });
        let mut arms = Vec::new();
        let unit = |g: &mut Self| Arm {
            meta: js(vec![JsEntry::Literal(g.fresh("lit"))]),
            name: g.fresh("Arm"),
            payload: Vec::new(),
            value: None,
        };
        match shape {
            Shape::Literal => {
                for _ in 0..1 + self.src.count(3) {
                    arms.push(unit(self));
                }
                if self.src.chance(48) {
                    let target = self.src.pick(&arms).name.clone();
                    arms.push(Arm {
                        meta: meta(),
                        name: self.fresh("Arm"),
                        payload: Vec::new(),
                        value: Some(ArmValue::Alias(target)),
                    });
                }
            }
            Shape::Carrier(carrier) => {
                let (min, max) = range(carrier);
                let mut values: Vec<i64> = Vec::new();
                for _ in 0..1 + self.src.count(3) {
                    let v = match self.src.below(4) {
                        0 => min,
                        1 => max,
                        _ => (self.src.byte() as i64).clamp(min, max),
                    };
                    if values.contains(&v) {
                        continue;
                    }
                    values.push(v);
                    arms.push(Arm {
                        meta: meta(),
                        name: self.fresh("Arm"),
                        payload: Vec::new(),
                        value: Some(ArmValue::Int(v)),
                    });
                }
            }
            Shape::Payload => {
                self.enums_before = Some(e);
                for _ in 0..1 + self.src.count(3) {
                    let payload = (0..1 + self.src.count(1))
                        .map(|_| self.nested(Slot::Elem, &[], 2))
                        .collect();
                    arms.push(Arm {
                        meta: meta(),
                        name: self.fresh("Arm"),
                        payload,
                        value: None,
                    });
                }
                self.enums_before = None;
            }
            Shape::Union => {
                let scalar = *self.src.pick(&[Scalar::F64, Scalar::U32, Scalar::I8]);
                let vec = *self.src.pick(&VEC_ELEMS);
                let mut payloads = vec![
                    Type::Str,
                    Type::Scalar(scalar),
                    Type::Scalar(Scalar::Bool),
                    Type::Vec(Box::new(Type::Scalar(vec))),
                    Type::Array(Box::new(Type::Str)),
                ];
                for i in (1..payloads.len()).rev() {
                    payloads.swap(i, self.src.below(i + 1));
                }
                payloads.truncate(1 + self.src.count(payloads.len() - 1));
                for payload in payloads {
                    arms.push(Arm {
                        meta: meta(),
                        name: self.fresh("Arm"),
                        payload: vec![payload],
                        value: None,
                    });
                }
                if self.src.chance(64) {
                    arms.push(unit(self));
                }
            }
            Shape::Error => {
                for _ in 0..self.src.count(2) + usize::from(base.is_none()) {
                    let class = Path::new([*self.src.pick(ERROR_CLASSES)]);
                    let props = match self.src.chance(96) {
                        true => vec![("name".to_string(), Literal::Str(self.fresh("Err")))],
                        false => Vec::new(),
                    };
                    arms.push(Arm {
                        meta: js(vec![JsEntry::Class(vec![ClassPred { class, props }])]),
                        name: self.fresh("Arm"),
                        payload: vec![Type::StrBox],
                        value: None,
                    });
                }
            }
        }
        // An enum with no base brings its own `@fallback`: an error enum
        // needs one, and the others may have one.
        let fallback = match shape {
            _ if base.is_some() => false,
            Shape::Error => true,
            Shape::Carrier(_) => false,
            _ => self.src.chance(64),
        };
        if fallback {
            let payload = match shape {
                Shape::Error => vec![Type::StrBox],
                Shape::Union | Shape::Payload => vec![Type::Any],
                _ => Vec::new(),
            };
            arms.push(Arm {
                meta: Meta {
                    attrs: Attrs {
                        fallback: true,
                        ..Attrs::default()
                    },
                    ..Meta::default()
                },
                name: self.fresh("Arm"),
                payload,
                value: None,
            });
        }
        Enum {
            meta: meta(),
            name,
            carrier: match (shape, &base) {
                (Shape::Carrier(c), None) => Some(c),
                _ => None,
            },
            extends: base.into_iter().collect(),
            arms,
            members: (0..self.src.count(1))
                .map(|_| {
                    let n = self.fresh("m");
                    let mut m = self.member(MemberKind::Method(n), Role::Import, &[]);
                    m.is_static = true;
                    m
                })
                .collect(),
        }
    }

    /// Pass 2: the declarations' bodies and the members around them.
    fn fill(&mut self) -> Ir {
        let mut out = Containers::default();
        for e in 0..self.world.enums.len() {
            let d = self.enumeration(e);
            // Its arms are one per kind of test, which a base's arms could
            // repeat.
            let sig = &self.world.enums[e];
            if sig.shape == Shape::Union && sig.base.is_none() {
                self.world.unions.push(e);
            }
            out.put(self.world.enums[e].home, Decl::Enum(d));
        }
        for a in 0..self.world.aliases.len() {
            let sig = &self.world.aliases[a];
            let (name, home, n) = (sig.name.clone(), sig.home, sig.tparams);
            let tparams: Vec<TypeParam> = ["T"][..n]
                .iter()
                .map(|n| TypeParam {
                    name: n.to_string(),
                    bound: None,
                    default: None,
                })
                .collect();
            let scope: Vec<String> = tparams.iter().map(|p| p.name.clone()).collect();
            (self.no_alias, self.wired, self.alias_body) = (true, true, true);
            let ty = self.alias_body(&scope);
            (self.no_alias, self.wired, self.alias_body) = (false, false, false);
            out.put(
                home,
                Decl::Alias(Alias {
                    meta: meta(),
                    name,
                    tparams,
                    ty,
                }),
            );
        }
        for c in 0..self.world.classes.len() {
            let d = self.class(c);
            out.put(self.world.classes[c].home, Decl::Class(d));
        }
        // Free functions and global values, imported.
        for _ in 0..self.src.count(4) {
            let home = self.home();
            let n = self.fresh("f");
            let kind = match self.src.below(6) {
                0 => MemberKind::Get(n),
                1 => MemberKind::Set(n),
                _ => MemberKind::Method(n),
            };
            let m = self.member(kind, Role::Import, &[]);
            out.put(home, Decl::Member(m));
        }
        // The language's exports: functions, and a namespace of them.
        for _ in 0..self.src.count(3) {
            let n = self.fresh("x");
            let mut m = self.member(MemberKind::Method(n), Role::Export, &[]);
            m.export = true;
            out.top.push(Decl::Member(m));
        }
        let mut exported = Vec::new();
        for _ in 0..self.src.count(2) {
            let n = self.fresh("x");
            let kind = match self.src.below(4) {
                0 => MemberKind::Get(n),
                _ => MemberKind::Method(n),
            };
            exported.push(Decl::Member(self.member(kind, Role::Export, &[])));
        }
        let mut items = out.top;
        if !out.namespace.is_empty() {
            items.push(Decl::Namespace(Namespace {
                meta: meta(),
                export: false,
                name: NAMESPACE.into(),
                items: out.namespace,
            }));
        }
        if !out.module.is_empty() {
            items.push(Decl::Module(Module {
                meta: meta(),
                spec: MODULE.into(),
                items: out.module,
                exports: (!out.exports.is_empty()).then(|| {
                    let names = out.exports.into_iter();
                    names.map(|name| ExportName { name, alias: None }).collect()
                }),
            }));
        }
        if !exported.is_empty() {
            items.push(Decl::Namespace(Namespace {
                meta: meta(),
                export: true,
                name: "default".into(),
                items: exported,
            }));
        }
        Ir {
            lib: None,
            with: Vec::new(),
            items,
        }
    }

    /// An alias's body goes wherever its reference does, so it's a type
    /// every position takes, and it names no alias, so none is recursive.
    fn alias_body(&mut self, scope: &[String]) -> Type {
        let classes = self.world.classes.len();
        match self.src.below(6) {
            0 => Type::Str,
            1 => Type::Scalar(*self.src.pick(&Scalar::ALL)),
            2 => Type::Array(Box::new(Type::Str)),
            3 if classes > 0 => {
                let c = self.src.below(classes);
                self.class_ref(c, scope)
            }
            4 if !scope.is_empty() => Type::ArrBox(Box::new(Type::named([scope[0].as_str()]))),
            _ => Type::Tuple(vec![Type::Scalar(Scalar::U32), Type::Str]),
        }
    }
}

#[derive(Default)]
struct Containers {
    top: Vec<Decl>,
    namespace: Vec<Decl>,
    module: Vec<Decl>,
    /// The module's export list: what in it needs a JS value (§5).
    exports: Vec<String>,
}

impl Containers {
    fn put(&mut self, home: Home, d: Decl) {
        match home {
            Home::Top => self.top.push(d),
            Home::Namespace => self.namespace.push(d),
            Home::Module => {
                let export = match &d {
                    Decl::Class(c) if c.kind == ClassKind::Class => Some(c.name.clone()),
                    // A renamed function is exported by its JS name.
                    Decl::Member(m) => m
                        .meta
                        .attrs
                        .js
                        .rename()
                        .or(m.kind.name())
                        .map(str::to_string),
                    _ => None,
                };
                self.exports
                    .extend(export.filter(|n| !self.exports.contains(n)));
                self.module.push(d);
            }
        }
    }
}

/// The values a carrier holds.
fn range(carrier: Scalar) -> (i64, i64) {
    match carrier {
        Scalar::I8 => (i8::MIN as i64, i8::MAX as i64),
        Scalar::U8 => (0, u8::MAX as i64),
        Scalar::I16 => (i16::MIN as i64, i16::MAX as i64),
        Scalar::U16 => (0, u16::MAX as i64),
        Scalar::I32 => (i32::MIN as i64, i32::MAX as i64),
        Scalar::U32 => (0, u32::MAX as i64),
        Scalar::I64 => (i64::MIN, i64::MAX),
        _ => (0, i64::MAX),
    }
}
