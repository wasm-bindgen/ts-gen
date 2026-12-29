//! The IR model (IR.md §3–§19).
//!
//! The model is syntactic: paths are stored as written and resolved on
//! demand by [`crate::resolve`]. Normalizations the text format defines as
//! equivalent are applied on parse, so equal IRs compare equal: an absent
//! result is [`Type::Unit`], `future<T>` and a bare `throws` name `err`, and
//! several `@js(...)` attributes on one node are one entry list.

use std::fmt;

/// A 1-based source position. Positions never take part in equality, so an
/// IR compares equal to the one read back from its printed text.
#[derive(Clone, Copy, Debug, Default)]
pub struct Span {
    pub line: u32,
    pub col: u32,
}

impl PartialEq for Span {
    fn eq(&self, _: &Span) -> bool {
        true
    }
}

impl Eq for Span {}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.col)
    }
}

/// Names reserved for built-in types (§2). A user declaration with one of
/// these names is written escaped, with `@js(name = "...")` carrying the JS
/// name.
pub const BUILTIN_TYPE_NAMES: &[&str] = &[
    "unit", "never", "bool", "i8", "u8", "i16", "u16", "i32", "u32", "i53", "u53", "i64", "u64",
    "f16", "f32", "f64", "bigint", "str", "buffer", "arr", "future", "fn", "Any", "err", "Bool",
    "I8", "U8", "I16", "U16", "I32", "U32", "I53", "U53", "I64", "U64", "F16", "F32", "F64",
    "BigInt", "Str", "Unit", "Vec", "Arr", "Tuple",
];

/// A name a lexical path can't start with, which reads as a built-in type
/// (IR.md §4).
pub fn is_builtin_name(s: &str) -> bool {
    BUILTIN_TYPE_NAMES.contains(&s) || s == "mut"
}

/// The built-in error enum (§15).
pub const ERR: &str = "err";

/// A future's `E` when it never rejects (§16).
pub const NEVER: &str = "never";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ir {
    /// `lib name;`: this IR is a lib other IRs resolve against (§5).
    pub lib: Option<String>,
    /// `with name;`: the libs this IR resolves against, in order.
    pub with: Vec<String>,
    pub items: Vec<Decl>,
}

/// What every declaration, member and arm carries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub doc: Option<String>,
    pub attrs: Attrs,
    pub span: Span,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attrs {
    /// Every `@js(...)` entry, in source order.
    pub js: Vec<JsEntry>,
    pub fallback: bool,
    pub once: bool,
    /// Every `@feature("...")` name, in source order: the groups of API
    /// the declaration is part of, beside those of what encloses it.
    pub feature: Vec<String>,
    /// `@deprecated`, with its note.
    pub deprecated: Option<Deprecated>,
}

/// `@deprecated`, or `@deprecated("note")`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Deprecated {
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decl {
    Namespace(Namespace),
    Class(Class),
    Enum(Enum),
    Module(Module),
    Member(Member),
    Alias(Alias),
    Struct(Struct),
}

impl Decl {
    pub fn meta(&self) -> &Meta {
        match self {
            Decl::Namespace(d) => &d.meta,
            Decl::Class(d) => &d.meta,
            Decl::Enum(d) => &d.meta,
            Decl::Module(d) => &d.meta,
            Decl::Member(d) => &d.meta,
            Decl::Alias(d) => &d.meta,
            Decl::Struct(d) => &d.meta,
        }
    }

    /// The declared name; `None` for a module block and a constructor.
    pub fn name(&self) -> Option<&str> {
        match self {
            Decl::Namespace(d) => Some(&d.name),
            Decl::Class(d) => Some(&d.name),
            Decl::Enum(d) => Some(&d.name),
            Decl::Module(_) => None,
            Decl::Member(d) => d.kind.name(),
            Decl::Alias(d) => Some(&d.name),
            Decl::Struct(d) => Some(&d.name),
        }
    }
}

/// `type Name<T> = ty;` (§3): another name for `ty`. Keys and protocol
/// names spell its expansion, but for a reference back into the alias
/// from inside it (§6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alias {
    pub meta: Meta,
    pub name: String,
    pub tparams: Vec<TypeParam>,
    pub ty: Type,
}

/// `struct Name { field: T; }` (§4): a plain object that crosses by
/// value, laid out as the tuple of its fields' types.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Struct {
    pub meta: Meta,
    pub name: String,
    pub fields: Vec<Field>,
}

/// A struct's field: a property of the object, by its JS name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub meta: Meta,
    pub name: String,
    pub ty: Type,
}

impl Struct {
    /// The tuple the struct is on the wire.
    pub fn tuple(&self) -> Type {
        Type::Tuple(self.fields.iter().map(|f| f.ty.clone()).collect())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Namespace {
    pub meta: Meta,
    pub export: bool,
    pub name: String,
    pub items: Vec<Decl>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClassKind {
    /// Nominal: gets `("tw:instanceof", path)`.
    Class,
    /// Structural: never checked.
    Interface,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Class {
    pub meta: Meta,
    pub kind: ClassKind,
    /// `type interface`: an interface no value is one of (§4). It is the
    /// map of a `keyof` and of an index, and is named nowhere a value
    /// crosses.
    pub type_level: bool,
    /// `export class` (§17). Interfaces are never exported.
    pub export: bool,
    pub name: String,
    pub tparams: Vec<TypeParam>,
    /// A class's one parent, a class: its prototype chain. An interface's
    /// parents, in order.
    pub extends: Vec<TypeRef>,
    /// The interfaces a class conforms to, in order: it declares their
    /// members (§4). Empty on an interface.
    pub implements: Vec<TypeRef>,
    pub assoc: Vec<Assoc>,
    pub members: Vec<Member>,
}

/// `type Name = match P { A => T, B => U };` (§13): a type that varies
/// with the argument of `P`, a concretely bounded type parameter of the
/// class, with one row per element of its `in` bound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assoc {
    pub meta: Meta,
    pub name: String,
    pub param: String,
    /// `(element, type)`, in the bound's order.
    pub rows: Vec<(Type, Type)>,
}

impl Type {
    /// Visit `self` and every type inside it, outermost first.
    pub fn walk(&self, f: &mut impl FnMut(&Type)) {
        f(self);
        match self {
            Type::Vec(t)
            | Type::VecBox(t)
            | Type::Array(t)
            | Type::ArrBox(t)
            | Type::Future(t, _)
            | Type::Nullable(t, _)
            | Type::View { elem: t, .. } => t.walk(f),
            Type::Tuple(ts) | Type::TupleBox(ts) | Type::Union(ts) => {
                ts.iter().for_each(|t| t.walk(f))
            }
            Type::Fn(fun) => {
                fun.params.iter().for_each(|t| t.walk(f));
                fun.result.walk(f);
            }
            Type::Named(r) => r.args.iter().for_each(|t| t.walk(f)),
            Type::Index(m, k, top) => {
                m.walk(f);
                k.walk(f);
                top.iter().for_each(|t| t.walk(f));
            }
            _ => {}
        }
    }
}

impl Type {
    /// `t` under an empty, `!` or else `?` (§9). A `?` takes `null` too,
    /// so it replaces the empties under it; a `!` over a `?` is `T?!`.
    pub fn optional(mut t: Type, null: bool) -> Type {
        if null {
            return match t {
                Type::Nullable(_, true) => t,
                t => Type::Nullable(Box::new(t), true),
            };
        }
        while let Type::Nullable(inner, _) = t {
            t = *inner;
        }
        Type::Nullable(Box::new(t), false)
    }

    /// `self` with each named type that `f` maps replaced, innermost
    /// last: a replacement isn't mapped again.
    pub fn map_named(&self, f: &impl Fn(&TypeRef) -> Option<Type>) -> Type {
        self.map(&|t| match t {
            Type::Named(r) => f(r),
            _ => None,
        })
    }

    /// `self` with each type that `f` maps replaced, outermost first: a
    /// replacement isn't mapped again.
    pub fn map(&self, f: &impl Fn(&Type) -> Option<Type>) -> Type {
        if let Some(t) = f(self) {
            return t;
        }
        let m = |t: &Type| t.map(f);
        let mb = |t: &Type| Box::new(m(t));
        match self {
            Type::Vec(t) => Type::Vec(mb(t)),
            Type::VecBox(t) => Type::VecBox(mb(t)),
            Type::Array(t) => Type::Array(mb(t)),
            Type::ArrBox(t) => Type::ArrBox(mb(t)),
            Type::Tuple(ts) => Type::Tuple(ts.iter().map(m).collect()),
            Type::TupleBox(ts) => Type::TupleBox(ts.iter().map(m).collect()),
            Type::Future(t, e) => Type::Future(mb(t), e.clone()),
            Type::Nullable(t, null) => Type::optional(m(t), *null),
            Type::View { mutable, elem } => Type::View {
                mutable: *mutable,
                elem: mb(elem),
            },
            Type::Fn(fun) => Type::Fn(Box::new(FnType {
                params: fun.params.iter().map(m).collect(),
                rest: fun.rest,
                result: m(&fun.result),
                throws: fun.throws.clone(),
            })),
            Type::Named(r) => Type::Named(TypeRef {
                path: r.path.clone(),
                args: r.args.iter().map(m).collect(),
            }),
            Type::Index(t, k, top) => Type::Index(mb(t), mb(k), top.as_ref().map(|t| mb(t))),
            Type::Union(ts) => Type::Union(ts.iter().map(m).collect()),
            t => t.clone(),
        }
    }
}

impl Assoc {
    /// The type for the argument `arg`, written as the bound's element.
    pub fn row(&self, arg: &Type) -> Option<&Type> {
        self.rows.iter().find(|(k, _)| k == arg).map(|(_, t)| t)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeParam {
    pub name: String,
    pub bound: Option<Bound>,
    /// `T = D`: the type an erasing reading gives the parameter, and a
    /// mono one gives an argument the language leaves out (IR.md §13).
    pub default: Option<Type>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bound {
    /// `T: C`.
    Subtype(Type),
    /// `T in (A, B)`.
    In(Vec<Type>),
    /// `K in keyof M`: the literal types of `M`'s property names (§13).
    KeyOf(Type),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enum {
    pub meta: Meta,
    pub name: String,
    /// `enum E: <int>`. Exclusive with `extends` in the text; a child
    /// inherits its bases' carrier.
    pub carrier: Option<Scalar>,
    pub extends: Vec<Path>,
    pub arms: Vec<Arm>,
    /// `static` members, folded in from a same-named namespace (§4).
    pub members: Vec<Member>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arm {
    pub meta: Meta,
    pub name: String,
    /// Empty for a unit arm.
    pub payload: Vec<Type>,
    pub value: Option<ArmValue>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArmValue {
    /// `Name = 1;`
    Int(i64),
    /// `Name = .Other;`
    Alias(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module {
    pub meta: Meta,
    pub spec: String,
    pub items: Vec<Decl>,
    /// `export { A, A as default };`. `None` when the block has no list.
    pub exports: Option<Vec<ExportName>>,
}

impl Module {
    /// The names the export list gives the top-level declaration `d` of
    /// the block, in the list's order (§5): none where it is a local.
    pub fn exported_as<'a>(&'a self, d: &'a Decl) -> impl Iterator<Item = &'a str> + 'a {
        let entries = self.exports.iter().flatten();
        entries.filter(|e| e.names(d)).map(ExportName::public)
    }
}

/// An entry of an export list: `name`, or `name as alias`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportName {
    pub name: String,
    pub alias: Option<String>,
}

impl ExportName {
    /// The name the module exports under.
    pub fn public(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.name)
    }

    /// Whether the entry names `d`, a top-level declaration of its block
    /// (§5): a type or a namespace by its IR name, a member by its JS
    /// name.
    pub fn names(&self, d: &Decl) -> bool {
        let name = match d {
            Decl::Module(_) => None,
            Decl::Member(m) => m.meta.attrs.js.rename().or(m.kind.name()),
            d => d.name(),
        };
        name == Some(self.name.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub meta: Meta,
    /// `export f()`: a top-level export (§17).
    pub export: bool,
    pub is_static: bool,
    pub kind: MemberKind,
    /// Method type parameters; empty for the other forms.
    pub tparams: Vec<TypeParam>,
    pub params: Vec<Param>,
    /// [`Type::Unit`] when absent. A constructor's result is the enclosing
    /// type, and is stored as `Unit`. A constant's is its type.
    pub result: Type,
    pub throws: Option<Path>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberKind {
    Method(String),
    Get(String),
    Set(String),
    /// `new(...)`, or `new name(...)`.
    New(Option<String>),
    /// `const name: T = value;` (§6): a value known when bindings are
    /// generated, and no call. Its type is the member's result, and it
    /// has no parameters, no `throws` and no key.
    Const(String, Literal),
}

impl MemberKind {
    pub fn name(&self) -> Option<&str> {
        match self {
            MemberKind::Method(n)
            | MemberKind::Get(n)
            | MemberKind::Set(n)
            | MemberKind::Const(n, _) => Some(n),
            MemberKind::New(n) => n.as_deref(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    pub ty: Type,
    /// Inline `@once`.
    pub once: bool,
    /// Inline `@js(unshared)`: the callee rejects a view of shared memory.
    pub unshared: bool,
    /// `...name: T`, the last parameter alone: JS takes the sequence's
    /// elements as the remaining arguments.
    pub rest: bool,
    pub span: Span,
}

impl Member {
    /// The JS arguments of the call: `@js(args = (...))`, or each parameter
    /// in order, a rest parameter spread.
    pub fn args(&self) -> std::borrow::Cow<'_, [Expr]> {
        match self.meta.attrs.js.args() {
            Some(t) => t.into(),
            None => (self.params.iter())
                .map(|p| match p.rest {
                    true => Expr::Spread(p.name.clone()),
                    false => Expr::name(&p.name),
                })
                .collect(),
        }
    }
}

/// A dotted path. Segments are unquoted; a segment that isn't an
/// identifier is printed as a string.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Path {
    pub base: Base,
    pub segments: Vec<String>,
}

/// Where a path resolves from (IR.md §4).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Base {
    /// `A.B`: the enclosing containers, innermost first.
    #[default]
    Lexical,
    /// `.A.B`: the IR's top level, past any nearer declaration.
    Root,
    /// `"spec".A.B`: that `module` block's top level.
    Module(String),
    /// The top level, or that `module` block's, of a lib the IR resolves
    /// against, by the lib's place among them: the lib's declaration,
    /// where another IR declares the same path (IR.md §5). No text spells
    /// it. A path made to read from any context has it
    /// ([`crate::resolve::Symbols::absolute`]), and prints as the rooted
    /// or module path it stands for.
    Lib(usize, Option<String>),
}

impl Path {
    pub fn new<S: Into<String>>(segments: impl IntoIterator<Item = S>) -> Path {
        Path {
            base: Base::Lexical,
            segments: segments.into_iter().map(Into::into).collect(),
        }
    }

    pub fn rooted<S: Into<String>>(segments: impl IntoIterator<Item = S>) -> Path {
        Path {
            base: Base::Root,
            ..Path::new(segments)
        }
    }

    pub fn in_module<S: Into<String>>(spec: &str, segments: impl IntoIterator<Item = S>) -> Path {
        Path {
            base: Base::Module(spec.to_string()),
            ..Path::new(segments)
        }
    }

    pub fn err() -> Path {
        Path::new([ERR])
    }

    pub fn is_err(&self) -> bool {
        self.base == Base::Lexical && self.segments.len() == 1 && self.segments[0] == ERR
    }

    pub fn never() -> Path {
        Path::new([NEVER])
    }

    pub fn is_never(&self) -> bool {
        self.base == Base::Lexical && self.segments.len() == 1 && self.segments[0] == NEVER
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TypeRef {
    pub path: Path,
    pub args: Vec<Type>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scalar {
    Bool,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I53,
    U53,
    I64,
    U64,
    F16,
    F32,
    F64,
}

impl Scalar {
    pub const ALL: [Scalar; 14] = [
        Scalar::Bool,
        Scalar::I8,
        Scalar::U8,
        Scalar::I16,
        Scalar::U16,
        Scalar::I32,
        Scalar::U32,
        Scalar::I53,
        Scalar::U53,
        Scalar::I64,
        Scalar::U64,
        Scalar::F16,
        Scalar::F32,
        Scalar::F64,
    ];

    /// The unboxed spelling, `u32`.
    pub fn name(self) -> &'static str {
        match self {
            Scalar::Bool => "bool",
            Scalar::I8 => "i8",
            Scalar::U8 => "u8",
            Scalar::I16 => "i16",
            Scalar::U16 => "u16",
            Scalar::I32 => "i32",
            Scalar::U32 => "u32",
            Scalar::I53 => "i53",
            Scalar::U53 => "u53",
            Scalar::I64 => "i64",
            Scalar::U64 => "u64",
            Scalar::F16 => "f16",
            Scalar::F32 => "f32",
            Scalar::F64 => "f64",
        }
    }

    /// The box spelling, `U32`.
    pub fn box_name(self) -> &'static str {
        match self {
            Scalar::Bool => "Bool",
            Scalar::I8 => "I8",
            Scalar::U8 => "U8",
            Scalar::I16 => "I16",
            Scalar::U16 => "U16",
            Scalar::I32 => "I32",
            Scalar::U32 => "U32",
            Scalar::I53 => "I53",
            Scalar::U53 => "U53",
            Scalar::I64 => "I64",
            Scalar::U64 => "U64",
            Scalar::F16 => "F16",
            Scalar::F32 => "F32",
            Scalar::F64 => "F64",
        }
    }

    pub fn from_name(s: &str) -> Option<Scalar> {
        Scalar::ALL.into_iter().find(|t| t.name() == s)
    }

    pub fn from_box_name(s: &str) -> Option<Scalar> {
        Scalar::ALL.into_iter().find(|t| t.box_name() == s)
    }

    /// The JS class of `T[]` (IR.md §11), for a typed-array element.
    pub fn typed_array(self) -> Option<&'static str> {
        Some(match self {
            Scalar::I8 => "Int8Array",
            Scalar::U8 => "Uint8Array",
            Scalar::I16 => "Int16Array",
            Scalar::U16 => "Uint16Array",
            Scalar::I32 => "Int32Array",
            Scalar::U32 => "Uint32Array",
            Scalar::I64 => "BigInt64Array",
            Scalar::U64 => "BigUint64Array",
            Scalar::F16 => "Float16Array",
            Scalar::F32 => "Float32Array",
            Scalar::F64 => "Float64Array",
            Scalar::Bool | Scalar::I53 | Scalar::U53 => return None,
        })
    }

    /// Valid as an `enum E: <int>` carrier.
    pub fn is_int_carrier(self) -> bool {
        matches!(
            self,
            Scalar::I8
                | Scalar::U8
                | Scalar::I16
                | Scalar::U16
                | Scalar::I32
                | Scalar::U32
                | Scalar::I64
                | Scalar::U64
        )
    }

    /// Whether `lit` is exactly a value of the scalar, as a constant's is
    /// (§6): an integer type holds a [`Literal::Int`] in its range, and a
    /// float any number it reads back unchanged. `bool` holds none.
    pub fn holds(self, lit: &Literal) -> bool {
        let int = |min: i64, max: i64| matches!(lit, Literal::Int(n) if (min..=max).contains(n));
        // The number as a double, where it is one.
        let double = match lit {
            Literal::Int(n) => Some(*n as f64).filter(|f| *f as i128 == i128::from(*n)),
            Literal::Float(f) => Some(f.0),
            _ => None,
        };
        const SAFE: i64 = (1 << 53) - 1;
        match self {
            Scalar::Bool => false,
            Scalar::I8 => int(i8::MIN.into(), i8::MAX.into()),
            Scalar::U8 => int(0, u8::MAX.into()),
            Scalar::I16 => int(i16::MIN.into(), i16::MAX.into()),
            Scalar::U16 => int(0, u16::MAX.into()),
            Scalar::I32 => int(i32::MIN.into(), i32::MAX.into()),
            Scalar::U32 => int(0, u32::MAX.into()),
            Scalar::I53 => int(-SAFE, SAFE),
            Scalar::U53 => int(0, SAFE),
            Scalar::I64 => int(i64::MIN, i64::MAX),
            Scalar::U64 => int(0, i64::MAX),
            Scalar::F16 => double.is_some_and(is_f16),
            Scalar::F32 => double.is_some_and(|f| f64::from(f as f32) == f),
            Scalar::F64 => double.is_some(),
        }
    }
}

/// Whether `f` is a binary16 value: within its range, and a multiple of
/// the spacing of its values there, 2^-24 under its least normal 2^-14.
fn is_f16(f: f64) -> bool {
    let exp = ((f.to_bits() >> 52) & 0x7ff) as i32 - 1023;
    let spacing = 2f64.powi(exp.max(-14) - 10);
    f.abs() <= 65504.0 && (f / spacing).fract() == 0.0
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    Unit,
    /// `never`: a result that never returns normally. Results only.
    Never,
    Scalar(Scalar),
    Str,
    Any,
    /// `Bool`, `I8` … `F64`.
    ScalarBox(Scalar),
    StrBox,
    /// `bigint`: an arbitrary-precision integer.
    BigInt,
    /// `BigInt`, the box of `bigint`: the host bigint.
    BigIntBox,
    /// `buffer`: an `ArrayBuffer` or any view of one, as its bytes.
    Buffer,
    /// `Unit`, the box of `unit`.
    UnitBox,
    /// `T[]`, the typed array.
    Vec(Box<Type>),
    VecBox(Box<Type>),
    /// `arr<T>`, the JS `Array`.
    Array(Box<Type>),
    ArrBox(Box<Type>),
    /// `(A, B)`; never empty.
    Tuple(Vec<Type>),
    TupleBox(Vec<Type>),
    /// `future<T, E>`; `E` is [`Path::err`] for `future<T>`, and
    /// [`Path::never`] for one that never rejects.
    Future(Box<Type>, Path),
    Fn(Box<FnType>),
    /// `*T[]` / `*mut T[]`: the language's storage lent to the callee for
    /// the call, to read or to write; import parameters only (§11).
    View {
        mutable: bool,
        elem: Box<Type>,
    },
    /// `T?`, absent on `null` or `undefined`, or `T!`, absent on `null`
    /// alone (the flag). `T?!` keeps them apart: a `T?` under `!` (§9).
    Nullable(Box<Type>, bool),
    /// A class, interface, enum or type parameter, resolved by
    /// [`crate::resolve`].
    Named(TypeRef),
    /// `"text"`, `1`, `true`: the type of that one value, which never
    /// crosses (§13).
    Lit(Literal),
    /// `M[K]`: the type of `M`'s property `K` (§13). Over a key left
    /// open, `M[K] = T` states what it reads as where the key is erased.
    Index(Box<Type>, Box<Type>, Option<Box<Type>>),
    /// `A | B`: a union, its arms as written (§8). It reads as the enum
    /// [`crate::union::decl`] makes of them.
    Union(Vec<Type>),
}

impl Type {
    pub fn named<S: Into<String>>(segments: impl IntoIterator<Item = S>) -> Type {
        Type::Named(TypeRef {
            path: Path::new(segments),
            args: Vec::new(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FnType {
    pub params: Vec<Type>,
    /// The last parameter is a rest parameter (`fn(str, ...arr<f64>)`): JS
    /// passes its elements as the remaining arguments.
    pub rest: bool,
    /// [`Type::Unit`] when there's no `->`.
    pub result: Type,
    pub throws: Option<Path>,
}

/// The element access a member is, which its `@js` entries and its
/// parameters state: never its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Indexing {
    /// `o[k]`.
    Get,
    /// `o[k] = v`.
    Set,
    /// `delete o[k]`.
    Delete,
}

impl Member {
    /// The element access `self` is, if it is one.
    pub fn indexing(&self) -> Option<Indexing> {
        self.meta.attrs.js.iter().find_map(|e| match e {
            JsEntry::Index if self.params.len() == 1 => Some(Indexing::Get),
            JsEntry::Index => Some(Indexing::Set),
            JsEntry::Delete => Some(Indexing::Delete),
            _ => None,
        })
    }

    /// Whether `self` invokes its receiver directly as a JS function (`@js(call)`).
    pub fn is_call(&self) -> bool {
        self.meta.attrs.js.contains(&JsEntry::Call)
    }
}

/// One entry of `@js(...)` (§7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsEntry {
    /// `@js("GET")`, `@js(true)`, `@js(0)`: an enum arm's JS literal.
    Literal(Literal),
    /// `instance = TypeError | DOMException[name = "NotFoundError"]`: the
    /// test that a JS value is the class, interface or enum arm it is
    /// written on (§4).
    Instance(Vec<InstancePred>),
    /// `name = "..."`: a rename, and only a rename.
    Name(String),
    /// `object = { ... }`: a constructor builds the plain object its fill
    /// makes; `object` alone is `object = {}` (§7).
    Object(Expr),
    /// `index`: a method that is JS element access (§6), reading `o[k]`
    /// with one parameter and writing `o[k] = v` with two.
    Index,
    /// `delete`: a method of one parameter and no result that is
    /// `delete o[k]`.
    Delete,
    /// `call`: a method on a class or interface that invokes its receiver
    /// directly as a JS function, `o(...)` (§6).
    Call,
    /// `getter`: a method of no parameter that reads the JS property of
    /// its name, for a TypeScript accessor that is no field (§6).
    Getter,
    /// `setter`: a method of one parameter that writes the JS property of
    /// its name.
    Setter,
    /// `optional`: an instance method an object needn't have (§4), as a
    /// property read as `T?` needn't be there.
    Optional,
    /// `symbol = iterator`: a well-known symbol.
    Symbol(String),
    /// `this = p`.
    This(String),
    Args(Vec<Expr>),
    Super(Vec<Expr>),
    Let(String, Expr),
    Cancel(Expr),
    /// `new = a.b`: a constructor runs `new a.b(...)`, the JS value at that
    /// path of JS names, instead of `new` on its class (§6). On an error
    /// arm, the class its JS error is made of (§15).
    New(Path),
}

/// A declaration's `@js` entries by kind.
pub trait JsEntries {
    fn rename(&self) -> Option<&str>;
    fn new_value(&self) -> Option<&Path>;
    fn symbol(&self) -> Option<&str>;
    fn object(&self) -> Option<&Expr>;
    fn args(&self) -> Option<&[Expr]>;
    fn super_args(&self) -> Option<&[Expr]>;
    fn cancel(&self) -> Option<&Expr>;
    fn literal(&self) -> Option<&Literal>;
    fn instance(&self) -> Option<&[InstancePred]>;
}

impl JsEntries for [JsEntry] {
    fn new_value(&self) -> Option<&Path> {
        self.iter().find_map(|j| match j {
            JsEntry::New(p) => Some(p),
            _ => None,
        })
    }
    fn rename(&self) -> Option<&str> {
        self.iter().find_map(|j| match j {
            JsEntry::Name(n) => Some(n.as_str()),
            _ => None,
        })
    }
    fn symbol(&self) -> Option<&str> {
        self.iter().find_map(|j| match j {
            JsEntry::Symbol(s) => Some(s.as_str()),
            _ => None,
        })
    }
    fn object(&self) -> Option<&Expr> {
        self.iter().find_map(|j| match j {
            JsEntry::Object(f) => Some(f),
            _ => None,
        })
    }
    fn args(&self) -> Option<&[Expr]> {
        self.iter().find_map(|j| match j {
            JsEntry::Args(t) => Some(t.as_slice()),
            _ => None,
        })
    }
    fn super_args(&self) -> Option<&[Expr]> {
        self.iter().find_map(|j| match j {
            JsEntry::Super(t) => Some(t.as_slice()),
            _ => None,
        })
    }
    fn cancel(&self) -> Option<&Expr> {
        self.iter().find_map(|j| match j {
            JsEntry::Cancel(e) => Some(e),
            _ => None,
        })
    }
    fn literal(&self) -> Option<&Literal> {
        self.iter().find_map(|j| match j {
            JsEntry::Literal(l) => Some(l),
            _ => None,
        })
    }
    fn instance(&self) -> Option<&[InstancePred]> {
        self.iter().find_map(|j| match j {
            JsEntry::Instance(p) => Some(p.as_slice()),
            _ => None,
        })
    }
}

/// In an error arm's `args`, the arm's `(Str)` payload: its message (§15).
pub const PAYLOAD: &str = "$payload";

/// One alternative of an `instance` test: a value that is an instance of
/// `of`, when it names one, and passes each property's test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstancePred {
    /// A class, an interface with an `instance` of its own, or else a JS
    /// global. `None` tests the properties of any object.
    pub of: Option<Path>,
    /// Each property the value has, and what it holds.
    pub props: Vec<(String, Holds)>,
}

/// What an `instance` test asks of a property (§4), a class named as `C`:
/// by its path as the test is written, and by what the path names as it
/// is read ([`crate::instance::Alt`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holds<C = Path> {
    /// `prop`: it is `in` the value, whatever it holds.
    There,
    /// `prop = literal`: it is `===` the literal.
    Lit(Literal),
    /// `prop: kind`: what it holds passes the arm test of the kind (§8).
    Kind(PropKind<C>),
}

/// The kinds of value a property is tested for, each by the test an arm
/// of it runs (§8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropKind<C = Path> {
    /// `str`: `typeof` is `"string"`.
    Str,
    /// `f64`: `typeof` is `"number"`, whichever scalar it is.
    Number,
    /// `bool`: `typeof` is `"boolean"`.
    Bool,
    /// `bigint`: `typeof` is `"bigint"`.
    BigInt,
    /// `arr`: `Array.isArray`, of any element and length.
    Array,
    /// A class: `instanceof` its JS value.
    Class(C),
}

impl<C> PropKind<C> {
    /// The word a kind that names no class is written as (§4).
    pub fn word(&self) -> Option<&'static str> {
        Some(match self {
            PropKind::Str => "str",
            PropKind::Number => "f64",
            PropKind::Bool => "bool",
            PropKind::BigInt => "bigint",
            PropKind::Array => "arr",
            PropKind::Class(_) => return None,
        })
    }

    /// The kind a word names.
    pub fn of_word(word: &str) -> Option<PropKind<C>> {
        Some(match word {
            "str" => PropKind::Str,
            "f64" => PropKind::Number,
            "bool" => PropKind::Bool,
            "bigint" => PropKind::BigInt,
            "arr" => PropKind::Array,
            _ => return None,
        })
    }

    /// The kind of value a literal is.
    pub fn of_literal(l: &Literal) -> Option<PropKind<C>> {
        match l {
            Literal::Str(_) => Some(PropKind::Str),
            Literal::Int(_) | Literal::Float(_) => Some(PropKind::Number),
            Literal::Bool(_) => Some(PropKind::Bool),
            Literal::Null => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Literal {
    Str(String),
    /// A number that is a safe integer. The text format reads any `i64`,
    /// and validation holds an arm's literal to the safe range.
    Int(i64),
    /// Any other finite number: `0.5`, `1e21`.
    Float(Float),
    Bool(bool),
    Null,
}

/// A number literal that is no safe integer, finite, and compared by its
/// bits. The text format spells it with a `.` or an exponent.
#[derive(Clone, Copy, Debug)]
pub struct Float(pub f64);

impl Float {
    /// The literal of `n`, a finite number that is no safe integer.
    pub fn new(n: f64) -> Option<Float> {
        (n.is_finite() && !is_safe_integer(n)).then_some(Float(n))
    }
}

/// Whether `n` is an integer of at most 53 bits, which a number literal
/// spells as an [`Literal::Int`].
pub fn is_safe_integer(n: f64) -> bool {
    n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0
}

impl PartialEq for Float {
    fn eq(&self, other: &Float) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for Float {}

impl std::hash::Hash for Float {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.0.to_bits().hash(h)
    }
}

impl fmt::Display for Float {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // `{:?}` keeps a `.` or an exponent: `0.5`, `1e21`.
        write!(f, "{:?}", self.0)
    }
}

/// An `@js` expression (§7): an element of `args = (...)` or
/// `super = (...)`, a fill's field, a `let` or a `cancel`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expr {
    Lit(Literal),
    /// `undefined`: padding as an argument, and no field in a fill.
    Undefined,
    /// A parameter or a `let`, or a path through one or through IR members
    /// with an optional call at the end (`AbortController.new()`,
    /// `c.signal`, `$result.cancel`).
    Ref {
        path: Vec<String>,
        call: Option<Vec<Expr>>,
    },
    /// `[a, b]`: a JS array of the elements that are neither `undefined` nor `null`.
    Array(Vec<Expr>),
    /// `{ field = <expr>, ... }`: a new object with the fields set, in
    /// order. `p? { ... }` sets them on a copy of `p`.
    Fill {
        over: Option<String>,
        fields: Vec<(String, Expr)>,
    },
    /// `...rest`: the last element of a template, and nowhere else.
    Spread(String),
}

impl Expr {
    pub fn name(name: impl Into<String>) -> Expr {
        Expr::Ref {
            path: vec![name.into()],
            call: None,
        }
    }

    /// The bare name this is: a parameter or a `let`.
    pub fn as_name(&self) -> Option<&str> {
        match self {
            Expr::Ref { path, call: None } if path.len() == 1 => Some(&path[0]),
            _ => None,
        }
    }

    /// `{ field = <expr>, ... }`.
    pub fn object(fields: Vec<(String, Expr)>) -> Expr {
        Expr::Fill { over: None, fields }
    }
}
