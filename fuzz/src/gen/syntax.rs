//! The text format's whole language (IR.md §2, §21): every IR the grammar
//! writes, valid or not.
//!
//! The model holds values the text has no spelling for, and this generator
//! stays inside the ones it has:
//!
//! * a getter has no parameters, a setter at most one, and only a method
//!   has type parameters or a written result;
//! * an enum's members are `static` and not `export`, and it has a carrier
//!   or bases, not both;
//! * only an interface is a `type` one (§4);
//! * a struct has fields alone, any number of them;
//! * a tuple, a `Tuple<...>`, a concrete bound, an export list and a `match`
//!   have at least one element, and only a non-empty function parameter
//!   list has a rest;
//! * a lone lexical type name is an identifier that isn't a built-in's, as
//!   one the text would quote is written from the root (§13), and a
//!   lexical path of several segments starts with an identifier, as a
//!   string before a `.` is a module spec (§4);
//! * `null` isn't a literal type;
//! * a template element that is a lone name or a constant is that
//!   parameter or constant, not an expression, and a class match that is
//!   one lone name isn't a string, `object`, `index` or `null`.

use ts_gen_abi::ir::*;

use super::{doc, ident, name, string};
use crate::source::Source;

const DEPTH: u32 = 4;

pub fn ir(src: &mut Source) -> Ir {
    let mut g = Syntax { src };
    Ir {
        lib: g.src.chance(24).then(|| ident(g.src)),
        with: (0..g.src.count(2)).map(|_| ident(g.src)).collect(),
        items: g.items(DEPTH),
    }
}

/// A single type, for [`ts_gen_abi::text::parse_type`].
pub fn ty(src: &mut Source) -> Type {
    Syntax { src }.ty(DEPTH)
}

struct Syntax<'s, 'a> {
    src: &'s mut Source<'a>,
}

/// Type names that read as something else in type position: a built-in,
/// but for `err`, which is a path, or a literal type.
fn reads_as_builtin(s: &str) -> bool {
    is_builtin_name(s) && s != ERR || matches!(s, "true" | "false")
}

impl Syntax<'_, '_> {
    fn meta(&mut self) -> Meta {
        let doc = doc(self.src);
        let js = if self.src.chance(64) {
            (0..1 + self.src.count(2))
                .map(|_| self.js_entry())
                .collect()
        } else {
            Vec::new()
        };
        let (fallback, once) = (self.src.chance(16), self.src.chance(16));
        // `@feature()` has no spelling: a list has a name, of any string.
        let feature = match self.src.chance(24) {
            true => (0..1 + self.src.count(2))
                .map(|_| string(self.src))
                .collect(),
            false => Vec::new(),
        };
        let deprecated = self.src.chance(24).then(|| Deprecated {
            note: self.src.flip().then(|| string(self.src)),
        });
        Meta {
            doc,
            attrs: Attrs {
                js,
                fallback,
                once,
                feature,
                deprecated,
            },
            span: Span::default(),
        }
    }

    fn items(&mut self, depth: u32) -> Vec<Decl> {
        (0..self.src.count(5)).map(|_| self.decl(depth)).collect()
    }

    fn decl(&mut self, depth: u32) -> Decl {
        let meta = self.meta();
        // A struct is one alias in four, by what the draw leaves over.
        let draw = if depth == 0 { 0 } else { self.src.byte() };
        match draw % 8 {
            0..=2 => Decl::Member(self.member(meta, Scope::Free)),
            3 => Decl::Class(self.class(meta)),
            4 => Decl::Enum(self.enumeration(meta)),
            5 if draw / 8 % 4 == 3 => Decl::Struct(Struct {
                meta,
                name: name(self.src),
                fields: (0..self.src.count(3))
                    .map(|_| Field {
                        meta: self.meta(),
                        name: name(self.src),
                        ty: self.ty(DEPTH),
                    })
                    .collect(),
            }),
            5 => Decl::Alias(Alias {
                meta,
                name: name(self.src),
                tparams: self.tparams(),
                ty: self.ty(DEPTH),
            }),
            6 => Decl::Namespace(Namespace {
                meta,
                export: self.src.chance(64),
                name: name(self.src),
                items: self.items(depth - 1),
            }),
            _ => Decl::Module(Module {
                meta,
                spec: string(self.src),
                items: self.items(depth - 1),
                exports: self.src.chance(96).then(|| {
                    (0..1 + self.src.count(2))
                        .map(|_| ExportName {
                            name: name(self.src),
                            alias: self.src.flip().then(|| name(self.src)),
                        })
                        .collect()
                }),
            }),
        }
    }

    fn class(&mut self, meta: Meta) -> Class {
        // The byte a flip reads: a class of its upper half, and a
        // `type interface` of the lower half's last quarter.
        let (kind, type_level) = match self.src.byte() {
            128.. => (ClassKind::Class, false),
            b => (ClassKind::Interface, b >= 96),
        };
        Class {
            meta,
            kind,
            type_level,
            export: kind == ClassKind::Class && self.src.chance(48),
            name: name(self.src),
            tparams: self.tparams(),
            extends: (0..self.src.count(2))
                .map(|_| self.typeref(false))
                .collect(),
            // The text reads `implements` of a class alone.
            implements: match kind {
                ClassKind::Class => (0..self.src.count(2))
                    .map(|_| self.typeref(false))
                    .collect(),
                ClassKind::Interface => Vec::new(),
            },
            assoc: (0..self.src.count(1))
                .map(|_| Assoc {
                    meta: self.meta(),
                    name: name(self.src),
                    param: ident(self.src),
                    rows: (0..1 + self.src.count(2))
                        .map(|_| (self.ty(2), self.ty(2)))
                        .collect(),
                })
                .collect(),
            members: (0..self.src.count(4))
                .map(|_| {
                    let meta = self.meta();
                    self.member(meta, Scope::Free)
                })
                .collect(),
        }
    }

    fn enumeration(&mut self, meta: Meta) -> Enum {
        let (mut carrier, mut extends) = (None, Vec::new());
        match self.src.below(4) {
            0 | 1 => {}
            2 => {
                let ints: Vec<Scalar> = Scalar::ALL
                    .into_iter()
                    .filter(|s| s.is_int_carrier())
                    .collect();
                carrier = Some(*self.src.pick(&ints));
            }
            _ => extends = (0..1 + self.src.count(1)).map(|_| self.path()).collect(),
        }
        Enum {
            meta,
            name: name(self.src),
            carrier,
            extends,
            arms: (0..self.src.count(4))
                .map(|_| Arm {
                    meta: self.meta(),
                    name: name(self.src),
                    payload: (0..self.src.count(2)).map(|_| self.ty(3)).collect(),
                    value: match self.src.below(6) {
                        0..=3 => None,
                        4 => Some(ArmValue::Int(self.src.i64())),
                        _ => Some(ArmValue::Alias(name(self.src))),
                    },
                })
                .collect(),
            members: (0..self.src.count(1))
                .map(|_| {
                    let meta = self.meta();
                    self.member(meta, Scope::Enum)
                })
                .collect(),
        }
    }

    fn member(&mut self, meta: Meta, scope: Scope) -> Member {
        let kind = match self.src.below(9) {
            0..=3 => MemberKind::Method(name(self.src)),
            4 => MemberKind::Get(name(self.src)),
            5 => MemberKind::Set(name(self.src)),
            6 => MemberKind::New(None),
            7 => MemberKind::New(Some(name(self.src))),
            _ => MemberKind::Const(name(self.src), self.number()),
        };
        let (tparams, params, result) = match kind {
            MemberKind::Method(_) => {
                let tparams = if self.src.chance(48) {
                    self.tparams()
                } else {
                    Vec::new()
                };
                let result = if self.src.flip() {
                    self.ty(DEPTH)
                } else {
                    Type::Unit
                };
                (tparams, self.params(3), result)
            }
            MemberKind::Get(_) => (Vec::new(), Vec::new(), self.ty(DEPTH)),
            MemberKind::Set(_) => (Vec::new(), self.params(1), Type::Unit),
            MemberKind::New(_) => (Vec::new(), self.params(3), Type::Unit),
            MemberKind::Const(..) => (Vec::new(), Vec::new(), self.ty(DEPTH)),
        };
        let export = scope == Scope::Free && self.src.chance(32);
        let is_static = scope == Scope::Enum || self.src.chance(48);
        // A constant's text has no place for a `throws`.
        let throws = match kind {
            MemberKind::Const(..) => None,
            _ => self.throws(),
        };
        Member {
            meta,
            export,
            is_static,
            kind,
            tparams,
            params,
            result,
            throws,
        }
    }

    /// A number, as a constant's value is written: an integer, or a
    /// double that is none of at most 53 bits.
    fn number(&mut self) -> Literal {
        const DOUBLES: [f64; 6] = [0.5, -0.1, 1e21, 5e-324, f64::MAX, -9_007_199_254_740_992.0];
        match self.src.below(4) {
            0 | 1 => Literal::Int(self.src.i64()),
            2 => Literal::Float(Float(self.src.byte() as f64 - 128.5)),
            _ => Literal::Float(Float(*self.src.pick(&DOUBLES))),
        }
    }

    fn throws(&mut self) -> Option<Path> {
        match self.src.below(8) {
            0..=4 => None,
            5 => Some(Path::err()),
            _ => Some(self.path()),
        }
    }

    fn params(&mut self, max: usize) -> Vec<Param> {
        let mut params: Vec<Param> = (0..self.src.count(max))
            .map(|_| Param {
                name: name(self.src),
                ty: self.ty(DEPTH),
                once: self.src.chance(24),
                unshared: self.src.chance(24),
                rest: false,
                span: Span::default(),
            })
            .collect();
        // The last parameter alone is a rest parameter.
        if let Some(last) = params.last_mut() {
            last.rest = self.src.chance(24);
        }
        params
    }

    fn tparams(&mut self) -> Vec<TypeParam> {
        (0..self.src.count(2))
            .map(|_| TypeParam {
                name: ident(self.src),
                bound: match self.src.below(6) {
                    0..=2 => None,
                    3 => Some(Bound::Subtype(self.ty(2))),
                    4 => Some(Bound::In(
                        (0..1 + self.src.count(2)).map(|_| self.ty(2)).collect(),
                    )),
                    _ => Some(Bound::KeyOf(self.ty(2))),
                },
                default: self.src.chance(48).then(|| self.ty(2)),
            })
            .collect()
    }

    /// A path outside a type: an enum's base, a `throws`, a future's error.
    fn path(&mut self) -> Path {
        let more = self.src.count(2);
        match self.src.below(6) {
            0..=3 => {
                let head = if more == 0 {
                    name(self.src)
                } else {
                    ident(self.src)
                };
                let mut p = Path::new([head]);
                p.segments.extend((0..more).map(|_| name(self.src)));
                p
            }
            4 => Path::rooted((0..1 + more).map(|_| name(self.src))),
            _ => {
                let spec = string(self.src);
                Path::in_module(&spec, (0..1 + more).map(|_| name(self.src)))
            }
        }
    }

    /// `type_position`: where a string would read as a literal type and a
    /// built-in's name as the built-in, unlike in an `extends` list.
    fn typeref(&mut self, type_position: bool) -> TypeRef {
        let mut path = self.path();
        if type_position && path.base == Base::Lexical {
            let head = &mut path.segments[0];
            if !ts_gen_abi::text::is_ident(head) || reads_as_builtin(head) {
                *head = self.src.pick(super::IDENTS).to_string();
            }
        }
        TypeRef {
            path,
            args: (0..self.src.count(2)).map(|_| self.ty(2)).collect(),
        }
    }

    fn boxed(&mut self, depth: u32) -> Box<Type> {
        Box::new(self.ty(depth))
    }

    fn types(&mut self, min: usize, max: usize, depth: u32) -> Vec<Type> {
        (0..min + self.src.count(max - min))
            .map(|_| self.ty(depth))
            .collect()
    }

    fn leaf(&mut self) -> Type {
        match self.src.below(14) {
            0 => Type::Unit,
            1 => Type::Scalar(*self.src.pick(&Scalar::ALL)),
            2 => Type::Str,
            3 => Type::Any,
            4 => Type::ScalarBox(*self.src.pick(&Scalar::ALL)),
            5 => Type::StrBox,
            6 => Type::BigInt,
            7 => Type::BigIntBox,
            8 => Type::Buffer,
            9 => Type::UnitBox,
            10 => Type::Never,
            11 => Type::Lit(match self.src.below(3) {
                0 => Literal::Bool(self.src.flip()),
                1 => Literal::Int(self.src.i64()),
                _ => Literal::Str(string(self.src)),
            }),
            _ => Type::Named(self.typeref(true)),
        }
    }

    fn ty(&mut self, depth: u32) -> Type {
        if depth == 0 {
            return self.leaf();
        }
        let d = depth - 1;
        match self.src.below(24) {
            0..=7 => self.leaf(),
            8 => Type::Vec(self.boxed(d)),
            9 => Type::VecBox(self.boxed(d)),
            10 => Type::View {
                mutable: self.src.flip(),
                elem: self.boxed(d),
            },
            11 => Type::Array(self.boxed(d)),
            12 => Type::ArrBox(self.boxed(d)),
            13 => Type::Tuple(self.types(1, 3, d)),
            14 => Type::TupleBox(self.types(1, 3, d)),
            15 => Type::Future(self.boxed(d), {
                match self.src.below(4) {
                    0 => Path::never(),
                    1 => Path::err(),
                    _ => self.path(),
                }
            }),
            16 | 17 => {
                let params = self.types(0, 3, d);
                Type::Fn(Box::new(FnType {
                    rest: !params.is_empty() && self.src.chance(32),
                    params,
                    result: if self.src.flip() {
                        self.ty(d)
                    } else {
                        Type::Unit
                    },
                    throws: self.throws(),
                }))
            }
            18 => {
                let elem = self.boxed(d);
                Type::View {
                    mutable: self.src.flip(),
                    elem,
                }
            }
            // Each empty is written once, `?` first (§3).
            19 | 20 => match self.boxed(d) {
                t if matches!(*t, Type::Nullable(_, true)) => *t,
                t if matches!(*t, Type::Nullable(..)) => Type::Nullable(t, true),
                t => Type::Nullable(t, self.src.chance(64)),
            },
            // Only a lookup that leaves a key open states a type (§13).
            21 => {
                let (map, key) = (self.boxed(d), self.boxed(d));
                let open = Type::Index(map.clone(), key.clone(), None);
                match ts_gen_abi::keyed::open(&open) && self.src.flip() {
                    true => Type::Index(map, key, Some(self.boxed(d))),
                    false => open,
                }
            }
            _ => Type::Named(self.typeref(true)),
        }
    }

    fn literal(&mut self) -> Literal {
        match self.src.below(5) {
            0 => Literal::Null,
            1 => Literal::Bool(self.src.flip()),
            2 => Literal::Int(self.src.i64()),
            3 => Literal::Float(Float(self.src.byte() as f64 - 128.5)),
            _ => Literal::Str(string(self.src)),
        }
    }

    /// An identifier an expression can start with: a constant's spelling
    /// would read as the constant.
    fn binding(&mut self) -> String {
        let id = ident(self.src);
        match id.as_str() {
            "true" | "false" | "null" | "undefined" => "x".into(),
            _ => id,
        }
    }

    fn expr(&mut self, depth: u32) -> Expr {
        let kind = if depth == 0 { 0 } else { self.src.below(4) };
        match kind {
            0 => Expr::Lit(self.literal()),
            1 => Expr::Array(
                (0..self.src.count(2))
                    .map(|_| self.expr(depth - 1))
                    .collect(),
            ),
            _ => self.reference(depth - 1, 0),
        }
    }

    /// A path of at least `1 + min` segments, or a call.
    fn reference(&mut self, depth: u32, min: usize) -> Expr {
        let mut path = vec![self.binding()];
        path.extend((0..min + self.src.count(2)).map(|_| name(self.src)));
        let call = self.src.chance(64).then(|| {
            (0..self.src.count(2))
                .map(|_| self.expr(depth))
                .collect::<Vec<_>>()
        });
        Expr::Ref { path, call }
    }

    fn template(&mut self) -> Vec<Expr> {
        (0..self.src.count(3))
            .map(|_| match self.src.below(8) {
                0 | 1 => Expr::name(self.binding()),
                2 => Expr::Lit(self.literal()),
                3 => Expr::Undefined,
                4 => Expr::Spread(ident(self.src)),
                5 => Expr::Fill {
                    over: Some(self.binding()),
                    fields: (0..self.src.count(2))
                        .map(|_| (name(self.src), self.expr(2)))
                        .collect(),
                },
                6 => Expr::Array((0..self.src.count(2)).map(|_| self.expr(1)).collect()),
                _ => self.reference(1, 0),
            })
            .collect()
    }

    fn instance_pred(&mut self) -> InstancePred {
        // A property is `===` a literal, of a kind, or just there.
        let props: Vec<(String, Holds)> = (0..self.src.count(2))
            .map(|_| {
                let name = ident(self.src);
                let holds = match self.src.below(8) {
                    0..=3 => Holds::Lit(self.literal()),
                    4 => Holds::There,
                    5 => Holds::Kind(PropKind::Class(self.path())),
                    _ => Holds::Kind(match self.src.below(5) {
                        0 => PropKind::Str,
                        1 => PropKind::Number,
                        2 => PropKind::Bool,
                        3 => PropKind::BigInt,
                        _ => PropKind::Array,
                    }),
                };
                (name, holds)
            })
            .collect();
        // Only one that tests a property can name no class.
        let of = match !props.is_empty() && self.src.chance(64) {
            true => None,
            false => Some(self.path()),
        };
        InstancePred { of, props }
    }

    fn instance(&mut self) -> Vec<InstancePred> {
        (0..1 + self.src.count(2))
            .map(|_| self.instance_pred())
            .collect()
    }

    fn js_entry(&mut self) -> JsEntry {
        match self.src.below(16) {
            0 => JsEntry::Name(string(self.src)),
            1 => JsEntry::Literal(match self.src.below(5) {
                0 => Literal::Bool(self.src.flip()),
                1 => Literal::Int(self.src.byte() as i64 - 128),
                2 => Literal::Float(Float(self.src.byte() as f64 / 256.0 + 0.001)),
                _ => Literal::Str(string(self.src)),
            }),
            2 => JsEntry::Object(Expr::object(Vec::new())),
            3 => JsEntry::Index,
            4 => JsEntry::Delete,
            5 => JsEntry::Symbol(ident(self.src)),
            6 => JsEntry::This(ident(self.src)),
            7 => JsEntry::Args(self.template()),
            8 => JsEntry::Super(self.template()),
            9 => JsEntry::Let(ident(self.src), self.expr(2)),
            10 => JsEntry::Cancel(self.expr(2)),
            11 => JsEntry::New(self.path()),
            12 => JsEntry::Getter,
            13 => JsEntry::Setter,
            14 => JsEntry::Optional,
            _ => JsEntry::Instance(self.instance()),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    /// A class's body or a container's item.
    Free,
    Enum,
}
