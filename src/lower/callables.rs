//! Declarations and their members, with overload expansion (IR.md §6, §7).
//!
//! A TypeScript signature becomes one IR overload per combination of its
//! parameters' arms: each union member is an arm, `null` rides on a value
//! arm as `T!`, and trailing omittable parameters give arity
//! overloads. Constants move
//! into `@js(args = (...))`. Overloads whose keys still collide are renamed
//! after their constants.

use std::collections::HashMap;

use ts_gen_abi::ir as abi;
use ts_gen_abi::ir::JsEntries;
use ts_gen_abi::naming;
use ts_gen_abi::resolve::Location;
use ts_gen_abi::text::print_type;

use super::types::{
    boxed, int_carrier, int_literals, pair_typed_arrays, pairs_beside_array, split_empties,
    with_empties, Leaf, Leaves, Named, Read, Site, Tcx,
};
use super::{names, Lowerer, Place};
use crate::context::TypeId;
use crate::ir::{
    ClassDecl, DiscriminatedUnionDecl, FunctionDecl, Heritage, InterfaceClassification,
    InterfaceDecl, Member, NumericEnumDecl, Param, SharedMemory, SliceModeHint, StringEnumDecl,
    Throws, TypeKind, TypeParam, TypeRef, VariableDecl,
};
use crate::parse::scope::ScopeId;

/// One arm of a parameter.
#[derive(Clone, Debug, PartialEq)]
enum Arm {
    Value(abi::Type),
    Const(abi::Literal),
    Undefined,
}

/// One TypeScript signature to expand.
pub(crate) struct Sig<'s> {
    pub params: &'s [Param],
    pub scope: ScopeId,
}

/// The type arguments giving a dictionary parameter's literal fields, and
/// the fields a call fills.
type LiteralFields = (Vec<usize>, Vec<(String, abi::Expr)>);

/// One expanded overload's parameters and JS argument list.
struct Variant {
    params: Vec<abi::Param>,
    args: Vec<abi::Telem>,
    /// Whether `args` differs from the parameters in order.
    shaped: bool,
    slots: Vec<Slot>,
    /// The objects the bridge makes for the call.
    lets: Vec<abi::JsEntry>,
}

/// A source position of an overload's JS argument list, for naming it
/// when its key collides.
#[derive(Clone, Debug)]
pub(crate) enum Slot {
    Param {
        name: String,
        ty: abi::Type,
        rest: bool,
        /// The string literal the TS parameter type passes as a type
        /// argument (`KVNamespaceGetOptions<"json">`), which the IR type
        /// erases but which tells overloads apart.
        tag: Option<String>,
    },
    Const {
        name: String,
        value: abi::Literal,
    },
}

/// A member, with the argument list it was expanded from.
#[derive(Clone, Debug)]
pub(crate) struct Overload {
    pub member: abi::Member,
    slots: Vec<Slot>,
}

impl Overload {
    /// A member whose arguments are its parameters.
    pub(crate) fn plain(member: abi::Member) -> Overload {
        let slots = member
            .params
            .iter()
            .map(|p| Slot::Param {
                name: p.name.clone(),
                ty: p.ty.clone(),
                rest: false,
                tag: None,
            })
            .collect();
        Overload { member, slots }
    }
}

/// What a member is, for building it from variants.
#[derive(Clone)]
pub(crate) enum Form {
    Method(String),
    Ctor,
    Set(String),
}

impl Lowerer<'_> {
    fn this_type(
        &self,
        id: TypeId,
        tparams: &[abi::TypeParam],
        place: &Place,
    ) -> Option<abi::Type> {
        let info = self.info.get(&id)?;
        Some(abi::Type::Named(abi::TypeRef {
            path: self.path_to(&info.place, &info.name, place),
            args: tparams
                .iter()
                .map(|p| abi::Type::named([p.name.as_str()]))
                .collect(),
        }))
    }

    fn decl_meta(&self, id: TypeId, doc: Option<String>, js: &str) -> abi::Meta {
        let name = &self.info[&id].name;
        abi::Meta {
            doc,
            attrs: abi::Attrs {
                js: names::rename(name, js).into_iter().collect(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub(crate) fn class(&mut self, id: TypeId, c: &ClassDecl, doc: Option<String>) -> abi::Class {
        let place = self.info[&id].place.clone();
        let ir = self.info[&id].name.clone();
        let tparams = self.tparams(
            &c.type_params,
            c.body_scope,
            &place,
            Some(&c.js_name),
            Some(&ir),
        );
        let mut cx = Tcx::owned(c.body_scope, &place, &c.js_name, &ir);
        cx.subst = self.defaults(&c.type_params, &cx);
        cx.this = self.this_type(id, &tparams, &place);
        let extends = c
            .extends
            .iter()
            .filter_map(|h| self.parent(&h.type_ref, &cx.at(h.scope)))
            .collect();
        let members = c
            .members
            .iter()
            .filter(|m| !(c.is_abstract && matches!(m, Member::Constructor(_))))
            .collect::<Vec<_>>();
        let mut out = Vec::new();
        for m in members {
            self.member(m, &cx, &mut out);
        }
        for m in self.symbol_members(id, &c.js_name) {
            self.member(&m, &cx, &mut out);
        }
        symbol_keys(&mut out);
        resolve_conflicts(&mut out, &mut self.diagnostics);
        let out = out.into_iter().map(|o| o.member).collect();
        abi::Class {
            assoc: Vec::new(),
            meta: self.decl_meta(id, doc, &c.js_name),
            kind: abi::ClassKind::Class,
            export: false,
            name: self.info[&id].name.clone(),
            tparams,
            extends,
            members: out,
        }
    }

    /// A provided class: `export class`, its members exports (§17).
    pub(crate) fn export_class(&mut self, c: &ClassDecl, doc: Option<String>) -> abi::Class {
        let place = Place::default();
        if !c.type_params.is_empty() {
            self.warn(format!(
                "provides class {}: generic classes are not supported; its type parameters read as `Any`",
                c.name
            ));
        }
        let mut cx = Tcx::owned(c.body_scope, &place, &c.js_name, &c.name);
        cx.this = Some(abi::Type::named([c.name.as_str()]));
        cx.export = true;
        cx.subst = std::rc::Rc::new(
            c.type_params
                .iter()
                .map(|p| (p.name.clone(), abi::Type::Any))
                .collect(),
        );
        let extends = c
            .extends
            .iter()
            .filter_map(|h| self.parent(&h.type_ref, &cx.at(h.scope)))
            .collect();
        let mut out = Vec::new();
        for m in &c.members {
            self.member(m, &cx, &mut out);
        }
        resolve_conflicts(&mut out, &mut self.diagnostics);
        let members: Vec<abi::Member> = out.into_iter().map(|o| o.member).collect();
        // An instance of a class with an imported base is constructed
        // through JS (`tw:new`), by a declared constructor. A base-less one
        // is constructed natively.
        if c.extends.is_some()
            && !members
                .iter()
                .any(|m| matches!(m.kind, abi::MemberKind::New(_)))
        {
            self.warn(format!(
                "provides class {}: no constructor, so the language can't construct one",
                c.name
            ));
        }
        abi::Class {
            assoc: Vec::new(),
            meta: abi::Meta {
                doc,
                ..Default::default()
            },
            kind: abi::ClassKind::Class,
            export: true,
            name: c.name.clone(),
            tparams: Vec::new(),
            extends,
            members,
        }
    }

    /// The symbol-keyed methods of the blocks that declare `id`, in
    /// declaration order.
    fn symbol_members(&self, id: TypeId, js_name: &str) -> Vec<Member> {
        let mut found: Vec<(ScopeId, &Member)> = self
            .gctx
            .scopes
            .symbol_members(js_name)
            .filter(|(s, _)| self.gctx.resolve_path(*s, js_name) == Some(id))
            .collect();
        found.sort_by_key(|(s, _)| s.0);
        found.into_iter().map(|(_, m)| m.clone()).collect()
    }

    pub(crate) fn interface(
        &mut self,
        id: TypeId,
        i: &InterfaceDecl,
        doc: Option<String>,
    ) -> abi::Class {
        let place = self.info[&id].place.clone();
        let ir = self.info[&id].name.clone();
        let tparams = self.tparams(
            &i.type_params,
            i.body_scope,
            &place,
            Some(&i.js_name),
            Some(&ir),
        );
        let mut cx = Tcx::owned(i.body_scope, &place, &i.js_name, &ir);
        cx.subst = self.defaults(&i.type_params, &cx);
        cx.this = self.this_type(id, &tparams, &place);
        let parents: Vec<(&Heritage, abi::TypeRef)> = i
            .extends
            .iter()
            .filter_map(|h| Some((h, self.parent(&h.type_ref, &cx.at(h.scope))?)))
            .collect();
        let instance = self.interface_instance(i, &parents);
        let extends = parents.into_iter().map(|(_, r)| r).collect();
        let mut out = Vec::new();
        if self.is_dictionary(id, 0) {
            out.push(Overload::plain(object_ctor()));
        }
        for m in &i.members {
            self.member(m, &cx, &mut out);
        }
        for m in self.symbol_members(id, &i.js_name) {
            self.member(&m, &cx, &mut out);
        }
        symbol_keys(&mut out);
        resolve_conflicts(&mut out, &mut self.diagnostics);
        let out = out.into_iter().map(|o| o.member).collect();
        let mut meta = self.decl_meta(id, doc, &i.js_name);
        meta.attrs.js.extend(instance);
        abi::Class {
            assoc: Vec::new(),
            meta,
            kind: abi::ClassKind::Interface,
            export: false,
            name: self.info[&id].name.clone(),
            tparams,
            extends,
            members: out,
        }
    }

    /// The source's declaration a heritage clause names.
    fn heritage_id(&self, h: &Heritage) -> Option<TypeId> {
        let TypeRef::Reference { segments, .. } = &h.type_ref else {
            return None;
        };
        let cx = Tcx::new(h.scope, &Place::default(), "");
        let id = match segments.as_slice() {
            // A class's `extends` holds a qualified name as one segment.
            [one] if one.contains('.') => {
                let segments: Vec<String> = one.split('.').map(String::from).collect();
                self.resolve_id(&segments, &cx)
            }
            _ => self.resolve_id(segments, &cx),
        };
        id.filter(|id| !self.gctx.builtin_type_ids.contains(id))
    }

    /// Whether an interface has an `instance` (IR.md §4): it declares a
    /// property of a literal type, or an interface it extends does.
    pub(crate) fn is_tested(&self, id: TypeId, depth: usize) -> bool {
        let TypeKind::Interface(i) = &self.gctx.get_type(id).kind else {
            return false;
        };
        !literal_props(i).is_empty()
            || depth < 16
                && i.extends.iter().any(|h| {
                    self.heritage_id(h)
                        .is_some_and(|p| self.is_tested(p, depth + 1))
                })
    }

    /// The parent an interface's values are tested as: the first that is
    /// a class, or an interface with an `instance`. Its place in
    /// `extends`, with its declaration where the source has one.
    fn tested_parent(&self, i: &InterfaceDecl) -> Option<(usize, Option<TypeId>)> {
        i.extends
            .iter()
            .enumerate()
            .find_map(|(n, h)| match self.heritage_id(h) {
                Some(id) => match &self.gctx.get_type(id).kind {
                    TypeKind::Class(_) => Some((n, Some(id))),
                    TypeKind::Interface(_) if self.is_tested(id, 0) => Some((n, Some(id))),
                    _ => None,
                },
                None => self.names_class(h).then_some((n, None)),
            })
    }

    /// Whether a heritage clause the source doesn't declare names a class
    /// with a JS value.
    fn names_class(&self, h: &Heritage) -> bool {
        let TypeRef::Reference { segments, .. } = &h.type_ref else {
            return false;
        };
        self.is_class_name(&segments.join("."))
    }

    /// Whether a name the source doesn't declare is a class with a JS
    /// value: a standard error, or a class of a `with` lib.
    fn is_class_name(&self, name: &str) -> bool {
        match self.lib_types.get(name) {
            Some((_, _, kind)) => *kind == Some(abi::ClassKind::Class),
            None => STANDARD_ERRORS.contains(&name),
        }
    }

    /// What an error arm of the type `c` constructs (IR.md §15): `new`,
    /// the class `c` is or the one an interface with an `instance` is
    /// tested as, and `args` where that class declares a constructor
    /// taking the message and, by name, a property the test reads:
    /// `new DOMException(message, "AbortError")`. A type with no class
    /// states neither, and is an `Error`.
    fn error_new(&mut self, c: &abi::Path, cx: &Tcx) -> Vec<abi::JsEntry> {
        let id = self
            .resolve_id(&c.segments, cx)
            .filter(|id| !self.gctx.builtin_type_ids.contains(id));
        let Some(id) = id else {
            return match self.is_class_name(&c.segments.join(".")) {
                true => vec![abi::JsEntry::New(c.clone())],
                false => Vec::new(),
            };
        };
        let Some(made) = self.constructed(id, c, cx, 0) else {
            return Vec::new();
        };
        let gctx = self.gctx;
        let args = made.decl.and_then(|id| match &gctx.get_type(id).kind {
            TypeKind::Class(d) => constructor_args(d, &made.props),
            _ => None,
        });
        std::iter::once(abi::JsEntry::New(made.class))
            .chain(args)
            .collect()
    }

    /// The class the type `id`, written `path` at `cx`, is constructed as.
    fn constructed(
        &mut self,
        id: TypeId,
        path: &abi::Path,
        cx: &Tcx,
        depth: usize,
    ) -> Option<Constructed> {
        let gctx = self.gctx;
        match &gctx.get_type(id).kind {
            TypeKind::Class(_) => Some(Constructed {
                class: path.clone(),
                decl: Some(id),
                props: Vec::new(),
            }),
            TypeKind::Interface(i) if depth < 16 => {
                let (n, parent) = self.tested_parent(i)?;
                let h = &i.extends[n];
                let class = self.parent(&h.type_ref, &cx.at(h.scope))?.path;
                let mut made = match parent {
                    Some(parent) => self.constructed(parent, &class, cx, depth + 1)?,
                    None => Constructed {
                        class,
                        decl: None,
                        props: Vec::new(),
                    },
                };
                for (name, literals) in literal_props(i) {
                    made.props.push((name, literals.into_iter().next()?));
                }
                Some(made)
            }
            _ => None,
        }
    }

    /// The `instance` of an interface that declares properties of literal
    /// types: the first parent a value can be tested as, a class or an
    /// interface with an `instance` of its own, and those properties. A
    /// property typed by several literals makes an alternative of each.
    ///
    /// ```ts
    /// interface AbortError extends DOMException {
    ///   readonly name: "AbortError";
    /// }
    /// ```
    ///
    /// is `@js(instance = DOMException[name = "AbortError"])`.
    fn interface_instance(
        &self,
        i: &InterfaceDecl,
        parents: &[(&Heritage, abi::TypeRef)],
    ) -> Option<abi::JsEntry> {
        let head = self.tested_parent(i);
        let props = literal_props(i);
        // With no property of its own it has the test of an interface.
        let inherited = head.is_some_and(|(_, id)| {
            id.is_some_and(|id| matches!(self.gctx.get_type(id).kind, TypeKind::Interface(_)))
        });
        if props.is_empty() && !inherited {
            return None;
        }
        let of = head.and_then(|(n, _)| {
            parents
                .iter()
                .find(|(h, _)| std::ptr::eq(*h, &i.extends[n]))
                .map(|(_, r)| r.path.clone())
        });
        let mut alts: Vec<Vec<(String, abi::Literal)>> = vec![Vec::new()];
        for (name, literals) in &props {
            alts = alts
                .iter()
                .flat_map(|a| {
                    literals.iter().map(move |l| {
                        let mut a = a.clone();
                        a.push((name.clone(), l.clone()));
                        a
                    })
                })
                .collect();
        }
        Some(abi::JsEntry::Instance(
            alts.into_iter()
                .map(|props| abi::InstancePred {
                    of: of.clone(),
                    props,
                })
                .collect(),
        ))
    }

    /// Whether an interface is a dictionary: properties alone, or an empty
    /// body over dictionary parents.
    fn is_dictionary(&self, id: TypeId, depth: usize) -> bool {
        let TypeKind::Interface(i) = &self.gctx.get_type(id).kind else {
            return false;
        };
        match i.classification {
            InterfaceClassification::Dictionary => true,
            _ if !i.members.is_empty() || i.extends.is_empty() || depth > 16 => false,
            _ => i.extends.iter().all(|h| {
                let TypeRef::Reference { segments, .. } = &h.type_ref else {
                    return false;
                };
                let cx = Tcx::new(h.scope, &Place::default(), "");
                self.resolve_id(segments, &cx)
                    .is_some_and(|p| self.is_dictionary(p, depth + 1))
            }),
        }
    }

    /// A discriminated union reads as one dictionary over every branch's
    /// properties.
    pub(crate) fn discriminated_union(
        &mut self,
        id: TypeId,
        d: &DiscriminatedUnionDecl,
        doc: Option<String>,
    ) -> abi::Class {
        let place = self.info[&id].place.clone();
        let ir = self.info[&id].name.clone();
        let tparams = self.tparams(
            &d.type_params,
            d.body_scope,
            &place,
            Some(&d.js_name),
            Some(&ir),
        );
        let mut cx = Tcx::owned(d.body_scope, &place, &d.js_name, &ir);
        cx.this = self.this_type(id, &tparams, &place);
        let mut out = vec![Overload::plain(object_ctor())];
        for m in &d.members {
            self.member(m, &cx, &mut out);
        }
        resolve_conflicts(&mut out, &mut self.diagnostics);
        let out = out.into_iter().map(|o| o.member).collect();
        abi::Class {
            assoc: Vec::new(),
            meta: self.decl_meta(id, doc, &d.js_name),
            kind: abi::ClassKind::Interface,
            export: false,
            name: self.info[&id].name.clone(),
            tparams,
            extends: Vec::new(),
            members: out,
        }
    }

    pub(crate) fn string_enum(
        &mut self,
        id: TypeId,
        e: &StringEnumDecl,
        doc: Option<String>,
    ) -> abi::Enum {
        let mut arms: Vec<abi::Arm> = Vec::new();
        let mut first: HashMap<&str, String> = HashMap::new();
        for v in &e.variants {
            let name = names::unique(&v.rust_name, |n| arms.iter().any(|a| a.name == n));
            let (js, value) = match first.get(v.js_value.as_str()) {
                Some(other) => (Vec::new(), Some(abi::ArmValue::Alias(other.clone()))),
                None => {
                    first.insert(&v.js_value, name.clone());
                    (vec![abi::JsEntry::Literal(v.js_value.clone())], None)
                }
            };
            arms.push(abi::Arm {
                meta: abi::Meta {
                    attrs: abi::Attrs {
                        js,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                name,
                payload: Vec::new(),
                value,
            });
        }
        abi::Enum {
            meta: self.decl_meta(id, doc, &e.name),
            name: self.info[&id].name.clone(),
            carrier: None,
            extends: Vec::new(),
            arms,
            members: Vec::new(),
        }
    }

    pub(crate) fn numeric_enum(
        &mut self,
        id: TypeId,
        e: &NumericEnumDecl,
        doc: Option<String>,
    ) -> abi::Enum {
        let values: Vec<i64> = e.variants.iter().map(|v| v.value).collect();
        let carrier = int_carrier(&values);
        // A repeated value is an alias of the first arm with it.
        let mut first: HashMap<i64, &str> = HashMap::new();
        let arms = e
            .variants
            .iter()
            .map(|v| abi::Arm {
                meta: abi::Meta {
                    doc: names::doc(&v.doc),
                    ..Default::default()
                },
                name: v.js_name.clone(),
                payload: Vec::new(),
                value: Some(match first.get(&v.value) {
                    Some(name) => abi::ArmValue::Alias(name.to_string()),
                    None => {
                        first.insert(v.value, &v.js_name);
                        abi::ArmValue::Int(v.value)
                    }
                }),
            })
            .collect();
        abi::Enum {
            meta: self.decl_meta(id, doc, &e.name),
            name: self.info[&id].name.clone(),
            carrier: Some(carrier),
            extends: Vec::new(),
            arms,
            members: Vec::new(),
        }
    }

    /// Type parameters, less those the parse erased to a primitive. A
    /// subtype constraint on a class or interface is the bound.
    ///
    /// A parameter bounded by string literals stays generic, bounded `in`
    /// the enums it's instantiated at, its bound's enum first (#199).
    /// Config bounds (`Owner.Param`) replace the bound.
    fn tparams(
        &mut self,
        ps: &[TypeParam],
        scope: ScopeId,
        place: &Place,
        key: Option<&str>,
        decl: Option<&str>,
    ) -> Vec<abi::TypeParam> {
        let cx = Tcx::new(scope, place, "");
        let kept: Vec<&TypeParam> = ps.iter().filter(|p| !self.dropped(p, scope)).collect();
        let mut out = Vec::new();
        for (k, p) in kept.into_iter().enumerate() {
            let bound = p.constraint.as_ref().and_then(|c| {
                let cx = cx.anchored(&p.name);
                match self.type_arg(c, true, &cx) {
                    t if self.literal_set(&t, place).is_some() => {
                        if let Some(ir) = decl {
                            self.lit_args
                                .insert((place.clone(), ir.to_string(), k), vec![t.clone()]);
                        }
                        Some(abi::Bound::In(vec![t]))
                    }
                    t if self.is_unit_enum(&t, place) => Some(abi::Bound::In(vec![t])),
                    // A payload enum's values aren't types to pick from.
                    t @ abi::Type::Named(_) if !self.is_enum(&t, place) => {
                        Some(abi::Bound::Subtype(t))
                    }
                    // `T extends unknown` is unbounded as written.
                    abi::Type::Any if is_top(c) => None,
                    _ => {
                        let at = key.map_or_else(String::new, |k| format!("{k}."));
                        self.warn(format!(
                            "`{at}{} extends {}`: only a class, interface or enum bounds a type parameter, so it is unbounded",
                            p.name,
                            c.format_ts()
                        ));
                        None
                    }
                }
            });
            let configured = key.and_then(|js| {
                let key = format!("{js}.{}", p.name);
                let found = self.opts.bounds.iter().find(|(k, _)| *k == key);
                found.map(|(k, ts)| {
                    self.bounds_used.insert(k.clone());
                    ts.clone()
                })
            });
            let default = p
                .default
                .as_ref()
                .map(|d| boxed(self.type_arg(d, false, &cx.anchored(&p.name))));
            out.push(abi::TypeParam {
                name: p.name.clone(),
                bound: match configured {
                    Some(ts) => Some(abi::Bound::In(ts)),
                    None => bound,
                },
                default,
            });
        }
        out
    }

    fn parent(&mut self, t: &TypeRef, cx: &Tcx) -> Option<abi::TypeRef> {
        // A class's `extends` holds a qualified name as one dotted segment.
        let path = match t {
            TypeRef::Reference {
                segments,
                generic_args,
            } if segments.len() == 1 && segments[0].contains('.') => Some(TypeRef::Reference {
                segments: segments[0].split('.').map(String::from).collect(),
                generic_args: generic_args.clone(),
            }),
            _ => None,
        };
        match self.ty(path.as_ref().unwrap_or(t), cx) {
            abi::Type::Named(r) => Some(r),
            _ => None,
        }
    }

    fn member(&mut self, m: &Member, cx: &Tcx, out: &mut Vec<Overload>) {
        match m {
            Member::Getter(g) => out.extend(
                self.getter(
                    &g.js_name,
                    &g.type_ref,
                    g.optional,
                    &g.throws,
                    names::doc(&g.doc),
                    false,
                    &cx.at(g.scope),
                )
                .map(Overload::plain),
            ),
            Member::StaticGetter(g) => out.extend(
                self.getter(
                    &g.js_name,
                    &g.type_ref,
                    g.optional,
                    &g.throws,
                    names::doc(&g.doc),
                    true,
                    &cx.at(g.scope),
                )
                .map(Overload::plain),
            ),
            Member::Setter(s) => out.extend(self.setter(
                &s.js_name,
                &s.type_ref,
                names::doc(&s.doc),
                false,
                &cx.at(s.scope),
            )),
            Member::StaticSetter(s) => out.extend(self.setter(
                &s.js_name,
                &s.type_ref,
                names::doc(&s.doc),
                true,
                &cx.at(s.scope),
            )),
            Member::Method(m) => {
                let cx = cx.at(m.body_scope).anchored(&m.js_name);
                out.extend(self.callable(
                    Form::Method(m.js_name.clone()),
                    false,
                    &m.type_params,
                    Sig {
                        params: &m.params,
                        scope: m.body_scope,
                    },
                    Some(&m.return_type),
                    &m.throws,
                    &m.rejects,
                    names::doc(&m.doc),
                    &cx,
                ))
            }
            Member::StaticMethod(m) => {
                let cx = cx.at(m.body_scope).anchored(&m.js_name);
                out.extend(self.callable(
                    Form::Method(m.js_name.clone()),
                    true,
                    &m.type_params,
                    Sig {
                        params: &m.params,
                        scope: m.body_scope,
                    },
                    Some(&m.return_type),
                    &m.throws,
                    &m.rejects,
                    names::doc(&m.doc),
                    &cx,
                ))
            }
            Member::Constructor(c) => {
                let mut cx = cx.at(c.scope).anchored("new");
                // `new <T>(…): Slot<T>` constructs the class at its own
                // parameters, in order: they're the class's.
                let own = match (&c.result, &cx.this) {
                    (
                        Some(TypeRef::Reference {
                            segments,
                            generic_args,
                        }),
                        Some(abi::Type::Named(this)),
                    ) if cx
                        .owner
                        .as_ref()
                        .is_some_and(|o| segments == std::slice::from_ref(o))
                        && generic_args.len() == c.type_params.len()
                        && this.args.len() == c.type_params.len()
                        && generic_args
                            .iter()
                            .zip(&c.type_params)
                            .all(|(a, p)| *a == TypeRef::ident(&p.name)) =>
                    {
                        let mut subst = (*cx.subst).clone();
                        for (p, t) in c.type_params.iter().zip(&this.args) {
                            subst.insert(p.name.clone(), t.clone());
                        }
                        cx.subst = std::rc::Rc::new(subst);
                        &[][..]
                    }
                    _ => &c.type_params[..],
                };
                out.extend(self.callable(
                    Form::Ctor,
                    false,
                    own,
                    Sig {
                        params: &c.params,
                        scope: c.scope,
                    },
                    None,
                    &c.throws,
                    &Throws::None,
                    names::doc(&c.doc),
                    &cx,
                ))
            }
            Member::IndexSignature(i) => {
                let cx = cx.at(i.scope).anchored("at");
                let key = match self.ty(&i.key_type, &cx) {
                    abi::Type::Str => abi::Type::Str,
                    abi::Type::Scalar(abi::Scalar::F64) => abi::Type::Scalar(abi::Scalar::U32),
                    _ => {
                        let owner = cx.owner.as_deref().unwrap_or("<anonymous>");
                        let message = format!(
                            "`{owner}[{}]`: an index signature keyed by neither string nor number is not lowered",
                            i.key_type.format_ts()
                        );
                        self.unlowered(&cx, None, message);
                        return;
                    }
                };
                let (read, _) = self.result(&i.value_type, &cx, true);
                let write = (!i.readonly).then(|| self.inner(&i.value_type, &cx));
                out.extend(
                    index_members(key, read, write)
                        .into_iter()
                        .map(Overload::plain),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn getter(
        &mut self,
        js: &str,
        ty: &TypeRef,
        optional: bool,
        throws: &Throws,
        doc: Option<String>,
        is_static: bool,
        cx: &Tcx,
    ) -> Option<abi::Member> {
        let cx = cx.anchored(js);
        let (result, js_null) = self.result(ty, &cx, optional);
        let result = if js_null { with_null(result) } else { result };
        // `onmessage: never` is a property TS forbids.
        if result == abi::Type::Unit {
            let owner = cx.owner.as_ref().map_or(String::new(), |o| format!("{o}."));
            let message = format!(
                "`{owner}{js}: {}` holds no value, so it is not lowered",
                ty.format_ts()
            );
            self.unlowered(&cx, Some(js), message);
            return None;
        }
        let name = names::escape_member(js);
        let js_entries: Vec<abi::JsEntry> = names::rename(&name, js).into_iter().collect();
        Some(abi::Member {
            meta: abi::Meta {
                doc,
                attrs: abi::Attrs {
                    js: js_entries,
                    ..Default::default()
                },
                ..Default::default()
            },
            export: false,
            is_static,
            kind: abi::MemberKind::Get(name),
            tparams: Vec::new(),
            params: Vec::new(),
            result,
            throws: match throws {
                Throws::Type(t) => Some(self.throws_enum(t, &cx)),
                _ => None,
            },
        })
    }

    /// A setter per value arm. `undefined` is expressed by not setting,
    /// and `null` is written. An export receives either absence from JS,
    /// so its value arms are plain `T?`.
    fn setter(
        &mut self,
        js: &str,
        ty: &TypeRef,
        doc: Option<String>,
        is_static: bool,
        cx: &Tcx,
    ) -> Vec<Overload> {
        let cx = cx.anchored(js);
        let (mut arms, union) = self.arms(ty, &cx);
        if cx.export {
            arms = fold_absent(arms, true);
        } else {
            set_empties(&mut arms, self.opts.strict_nullable);
        }
        let mut out = Vec::new();
        for arm in arms {
            let mut v = Variant {
                params: Vec::new(),
                args: Vec::new(),
                shaped: false,
                slots: Vec::new(),
                lets: Vec::new(),
            };
            match arm {
                Arm::Value(t) => {
                    v.push_param("value", t, None);
                    v.params[0].union = union;
                }
                Arm::Const(lit) => v.push_const("value", lit),
                Arm::Undefined => continue,
            }
            out.push(build(
                &Form::Set(js.into()),
                is_static,
                v,
                Vec::new(),
                abi::Type::Unit,
                false,
                None,
                if out.is_empty() { doc.clone() } else { None },
            ));
        }
        // A setter of a constant is named for it, conflict or not: a bare
        // `set p()` would read as the property's own setter.
        if out.iter().any(|o| o.member.params.is_empty()) {
            let all: Vec<usize> = (0..out.len()).collect();
            rename_group(&mut out, &all);
        }
        out
    }

    pub(crate) fn function(
        &mut self,
        f: &FunctionDecl,
        place: &Place,
        doc: Option<String>,
    ) -> Vec<Overload> {
        let mut out = Vec::new();
        let cx = Tcx::new(f.body_scope, place, &f.js_name);
        out.extend(self.callable(
            Form::Method(f.js_name.clone()),
            false,
            &f.type_params,
            Sig {
                params: &f.params,
                scope: f.body_scope,
            },
            Some(&f.return_type),
            &f.throws,
            &f.rejects,
            doc,
            &cx,
        ));
        for o in &f.overloads {
            let cx = Tcx::new(o.body_scope, place, &f.js_name);
            out.extend(self.callable(
                Form::Method(f.js_name.clone()),
                false,
                &o.type_params,
                Sig {
                    params: &o.params,
                    scope: o.body_scope,
                },
                Some(&o.return_type),
                &o.throws,
                &o.rejects,
                names::doc(&o.doc),
                &cx,
            ));
        }
        resolve_conflicts(&mut out, &mut self.diagnostics);
        out
    }

    /// A global value is a live getter, and a setter unless it's `const`.
    pub(crate) fn variable(
        &mut self,
        v: &VariableDecl,
        scope: ScopeId,
        place: &Place,
        doc: Option<String>,
        is_static: bool,
    ) -> Vec<Overload> {
        let cx = Tcx::new(scope, place, &v.js_name);
        if !v.constructs.is_empty() {
            match self.constructs(v, place, &doc) {
                Some(ctors) => {
                    for (target, o) in ctors {
                        self.folded.entry(target).or_default().push(o);
                    }
                    return Vec::new();
                }
                None => {
                    let message = format!(
                        "`{}`: construct signatures returning other than a class or interface are not lowered",
                        v.js_name
                    );
                    self.unlowered(&cx, Some(&v.js_name), message);
                }
            }
        }
        let mut out: Vec<Overload> = self
            .getter(
                &v.js_name,
                &v.type_ref,
                false,
                &Throws::None,
                doc,
                is_static,
                &cx,
            )
            .map(Overload::plain)
            .into_iter()
            .collect();
        if !v.is_const {
            out.extend(self.setter(&v.js_name, &v.type_ref, None, is_static, &cx));
        }
        out
    }

    /// A constructor-shaped value's construct signatures, as `@js(new = ...)`
    /// constructors of the classes and interfaces they return, by where
    /// those are declared (IR.md §6); `None` when one returns another type.
    fn constructs(
        &mut self,
        v: &VariableDecl,
        place: &Place,
        doc: &Option<String>,
    ) -> Option<Vec<((Place, String), Overload)>> {
        let mut out = Vec::new();
        for f in &v.constructs {
            let TypeRef::Reference {
                segments,
                generic_args,
            } = &f.return_type
            else {
                return None;
            };
            let id = self.resolve_id(segments, &Tcx::new(f.body_scope, place, &v.js_name))?;
            let decl = self.gctx.get_type(id);
            let (js, tps, tscope) = match &decl.kind {
                TypeKind::Class(c) => (c.js_name.clone(), c.type_params.clone(), c.body_scope),
                TypeKind::Interface(i) => (i.js_name.clone(), i.type_params.clone(), i.body_scope),
                _ => return None,
            };
            let info = self.info.get(&id)?;
            let (at, name) = (info.place.clone(), info.name.clone());
            let args: Vec<abi::Type> = tps
                .iter()
                .filter(|p| !self.dropped(p, tscope))
                .map(|p| abi::Type::named([p.name.as_str()]))
                .collect();
            let mut cx = Tcx::owned(f.body_scope, &at, &js, &name).anchored("new");
            // `new <T>(value: T): Stub<T>` constructs the type at its own
            // parameters, in order, as a class constructor does.
            let own = if generic_args.len() == f.type_params.len()
                && args.len() == f.type_params.len()
                && generic_args
                    .iter()
                    .zip(&f.type_params)
                    .all(|(a, p)| *a == TypeRef::ident(&p.name))
            {
                let mut subst = (*cx.subst).clone();
                for (p, t) in f.type_params.iter().zip(&args) {
                    subst.insert(p.name.clone(), t.clone());
                }
                cx.subst = std::rc::Rc::new(subst);
                &[][..]
            } else {
                &f.type_params[..]
            };
            cx.this = Some(abi::Type::Named(abi::TypeRef {
                path: self.path_to(&at, &name, &at),
                args,
            }));
            let base = match (&place.module, &at.module) {
                (a, b) if a == b => abi::Base::Lexical,
                (None, _) => abi::Base::Root,
                (Some(spec), _) => abi::Base::Module(spec.clone()),
            };
            let segments: Vec<String> = place
                .ns
                .iter()
                .cloned()
                .chain([v.js_name.clone()])
                .collect();
            if let Some(spec) = &place.module {
                self.new_values.insert((spec.clone(), segments[0].clone()));
            }
            let value = abi::JsEntry::New(abi::Path { base, segments });
            let said = self.unlowered.len();
            let ctors = self.callable(
                Form::Ctor,
                false,
                own,
                Sig {
                    params: &f.params,
                    scope: f.body_scope,
                },
                None,
                &f.throws,
                &Throws::None,
                doc.clone(),
                &cx,
            );
            // The variable declares a construct signature, not its type.
            let declared = Location {
                module: place.module.clone(),
                path: place.ns.clone(),
            };
            for u in &mut self.unlowered[said..] {
                u.owner = declared.clone();
                u.name = Some(v.js_name.clone());
            }
            out.extend(ctors.into_iter().map(|mut o| {
                o.member.meta.attrs.js.push(value.clone());
                ((at.clone(), name.clone()), o)
            }));
        }
        Some(out)
    }

    /// The payload enum a union of values (not only literals) reads as,
    /// when one can hold every member, and whether an import writes the
    /// union inline: a `union` parameter then, whatever its arms, where an
    /// alias's waits on `expand_unions`. A named union is an enum, an
    /// export's when told apart, since it comes from JS, and an import's
    /// unless its parameter is written out ([`pairs_beside_array`]). An
    /// import's anonymous one is when told apart and its typed arrays
    /// don't pair with copies, but not in a lib, whose enum names every
    /// input against it would lose. An evaluated one (`Exclude<...>`) is an
    /// enum where an anonymous one is, under the name it reads as.
    fn union_enum(
        &mut self,
        l: &Leaves,
        named: Option<&Named>,
        cx: &Tcx,
    ) -> Option<(abi::Type, bool)> {
        // An arm over a key isn't an enum's: enums have no type parameters.
        let keyed = |t: &abi::Type| {
            let mut keyed = false;
            t.walk(&mut |t| keyed |= matches!(t, abi::Type::Index(..) | abi::Type::Lit(_)));
            keyed
        };
        if l.values.iter().any(keyed) {
            return None;
        }
        let kinds = l.values.len()
            + usize::from(!l.strs.is_empty())
            + usize::from(!l.nums.is_empty())
            + usize::from(!l.bools.is_empty());
        if l.values.is_empty() || kinds < 2 {
            return None;
        }
        if cx.view && l.values.contains(&abi::Type::Buffer) {
            return None;
        }
        let union = !cx.export;
        let fits = match named.filter(|n| n.id.is_some()) {
            Some(_) if cx.export => self.discriminable(l, cx),
            Some(_) => !(cx.written_out() && pairs_beside_array(&l.values)),
            None => {
                union
                    && self.opts.lib.is_none()
                    && pair_typed_arrays(l.values.clone()) == l.values
                    && self.discriminable(l, cx)
            }
        };
        if !fits {
            return None;
        }
        let whole = Leaves {
            null: false,
            undefined: false,
            ..l.clone()
        };
        let (t, _) = self.join(whole, cx, Read::Inner, named.cloned());
        let inline = union && named.is_none_or(|n| n.id.is_none());
        self.is_enum(&t, &cx.place).then_some((t, inline))
    }

    /// The arms of a written value: each value type, `null` as a constant,
    /// literals as constants or one enum, and whether its value arm is a
    /// `union` parameter as written.
    fn arms(&mut self, ty: &TypeRef, cx: &Tcx) -> (Vec<Arm>, bool) {
        if let Some(t) = self.assoc_type(ty, cx) {
            let (null, undefined) = super::assoc::absent(ty);
            return (whole(t, null, undefined, self.opts.strict_nullable), false);
        }
        let mut raw = Vec::new();
        self.arm_leaves(ty, cx, &mut raw);
        let raw: Vec<Leaf> = raw.into_iter().map(|(l, _)| l).collect();
        let mut l = Leaves::of(raw);
        // The name a read gives it, whatever kind of enum it is.
        let named = self.union_name(ty, cx);
        // `any` holds `null` and `undefined` itself (IR.md §9).
        if l.top {
            return (vec![Arm::Value(abi::Type::Any)], false);
        }
        // Only a reference to a union alias is written out.
        let alias = match ty {
            TypeRef::Reference {
                segments,
                generic_args,
            } => self.union_alias_name(segments, generic_args, cx).is_some(),
            _ => false,
        };
        if alias && cx.written_out() && pairs_beside_array(&l.values) {
            self.name_written_out(ty, cx);
        }
        if let Some((t, union)) = self.union_enum(&l, named.as_ref(), cx) {
            return (
                whole(t, l.null, l.undefined, self.opts.strict_nullable),
                union,
            );
        }
        // An evaluated union left with one alias (`Exclude<Like, number>`)
        // reads that alias's enum as its one leaf.
        let union = named.as_ref().is_some_and(|n| n.id.is_none())
            && !cx.export
            && l.strs.is_empty()
            && l.nums.is_empty()
            && l.bools.is_empty()
            && matches!(l.values.as_slice(), [v] if self.is_enum(v, &cx.place));
        // An alias beside `null` names a payload enum only: its literals
        // stay the use's, as the Rust generator reads them.
        let named = named.filter(|n| n.id.is_none() || matches!(ty, TypeRef::Reference { .. }));
        // Literals beside a boolean are a part of the enum a utility names.
        let whole = named
            .clone()
            .filter(|n| n.id.is_some() || l.bools.is_empty());
        let mut arms = Vec::new();
        if l.open {
            let strs = std::mem::take(&mut l.strs);
            let named = whole
                .clone()
                .filter(|_| l.values.is_empty() && l.nums.is_empty());
            let strs: Vec<Leaf> = strs.into_iter().map(Leaf::Str).collect();
            arms.push(Arm::Value(self.payload_enum(&strs, true, cx, named)));
        }
        if let Some(t) = named.as_ref().and_then(|n| self.named_literal(n, &l, cx)) {
            arms.push(Arm::Value(t));
            l.values.clear();
            l.strs.clear();
        }
        // A property or variable over string enums, and any string
        // literals, is written as the one enum it reads as. Literals that
        // one of its own enums holds merge nothing, and stay beside them:
        // the enum they read as may be another of the same literals.
        let merged = match cx.site {
            Site::Value if !l.open => self.merged_literal(&l, cx),
            _ => None,
        };
        let literals = |t: &abi::Type| {
            let mut set = self.literal_set(t, &cx.place)?;
            set.sort();
            Some(set)
        };
        let held = |t: &abi::Type| l.values.iter().any(|v| literals(v) == literals(t));
        let merged = merged.filter(|t| l.strs.is_empty() || !held(t));
        if let Some(t) = merged {
            arms.push(Arm::Value(t));
            l.values.clear();
            l.strs.clear();
        }
        match l.strs.len() {
            0 => {}
            1 => arms.push(Arm::Const(abi::Literal::Str(l.strs[0].clone()))),
            _ => {
                let strs = std::mem::take(&mut l.strs);
                let named = whole
                    .clone()
                    .filter(|_| l.values.is_empty() && l.nums.is_empty());
                arms.push(Arm::Value(self.literal_enum(&strs, cx, named)));
            }
        }
        match l.nums.as_slice() {
            [] => {}
            [n] if n.fract() == 0.0 && n.abs() < 9.007_199_254_740_992e15 => {
                arms.push(Arm::Const(abi::Literal::Int(*n as i64)))
            }
            nums => match int_literals(nums) {
                Some(ints) if l.values.is_empty() && arms.is_empty() => {
                    arms.push(Arm::Value(self.int_enum(&ints, cx, whole)))
                }
                _ => {
                    if !l.values.contains(&abi::Type::Scalar(abi::Scalar::F64)) {
                        l.values.push(abi::Type::Scalar(abi::Scalar::F64));
                    }
                }
            },
        }
        for b in &l.bools {
            arms.push(Arm::Const(abi::Literal::Bool(*b)));
        }
        let values: Vec<Arm> = pair_typed_arrays(l.values)
            .into_iter()
            .map(Arm::Value)
            .collect();
        // Values first, so the plain arm keeps the plain name.
        let mut out = values;
        out.extend(arms);
        (
            absent_arms(out, l.null, l.undefined, self.opts.strict_nullable),
            union,
        )
    }

    /// Expand one signature into its IR overloads.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn callable(
        &mut self,
        form: Form,
        is_static: bool,
        tparams: &[TypeParam],
        sig: Sig<'_>,
        ret: Option<&TypeRef>,
        throws: &Throws,
        rejects: &Throws,
        doc: Option<String>,
        cx: &Tcx,
    ) -> Vec<Overload> {
        let keyed = match form {
            Form::Method(_) => self.keyed_sig(&sig, ret, cx),
            _ => None,
        };
        let fails = (throws, rejects);
        let Some((params, kret, keys)) = keyed else {
            let none = Vec::new();
            return self.callable_as(form, is_static, tparams, sig, ret, fails, doc, cx, none);
        };
        // The evaluated reading declares the enums an erasing reading of
        // the keyed one names.
        let evaluated = Sig {
            params: sig.params,
            scope: sig.scope,
        };
        let said = self.diagnostics.len();
        let left_out = self.unlowered.len();
        let ignored = self.ignored_tags.len();
        self.callable_as(
            form.clone(),
            is_static,
            tparams,
            evaluated,
            ret,
            fails,
            doc.clone(),
            cx,
            Vec::new(),
        );
        self.diagnostics.truncate(said);
        self.unlowered.truncate(left_out);
        self.ignored_tags.truncate(ignored);
        self.keyed = keys.iter().map(|k| k.name.clone()).collect();
        let written = Sig {
            params: &params,
            scope: sig.scope,
        };
        let kret = kret.as_ref();
        let out = self.callable_as(
            form, is_static, tparams, written, kret, fails, doc, cx, keys,
        );
        self.keyed.clear();
        out
    }

    /// The signature as written where it is keyed (§13): its parameters
    /// and result before evaluation, and `K in keyof M` for each type
    /// parameter that types a parameter. `None` when it isn't keyed, or
    /// the IR can't state it.
    #[allow(clippy::type_complexity)]
    fn keyed_sig(
        &mut self,
        sig: &Sig<'_>,
        ret: Option<&TypeRef>,
        cx: &Tcx,
    ) -> Option<(Vec<Param>, Option<TypeRef>, Vec<abi::TypeParam>)> {
        if !self.opts.keyed || self.opts.lib.is_some() {
            return None;
        }
        let scopes = &self.gctx.scopes;
        let mut names: Vec<String> = Vec::new();
        let mut params = sig.params.to_vec();
        for (i, p) in params.iter_mut().enumerate() {
            if let Some(k) = scopes.key_param(sig.scope, i) {
                if !names.contains(k) {
                    names.push(k.clone());
                }
                p.type_ref = TypeRef::ident(k.clone());
            } else if let Some(t) = scopes.keyed(sig.scope, i) {
                p.type_ref = t.clone();
            }
        }
        if names.is_empty() {
            return None;
        }
        let ret = match scopes.keyed(sig.scope, usize::MAX) {
            Some(t) => Some(t.clone()),
            None => ret.cloned(),
        };
        let cx = cx.at(sig.scope);
        let mut keys = Vec::new();
        for k in &names {
            let (_, TypeRef::KeyOf(m)) = scopes.erased_bound(sig.scope, k)? else {
                return None;
            };
            if !self.is_map(m, &cx) {
                return None;
            }
            let m @ abi::Type::Named(_) = self.ty(m, &cx) else {
                return None;
            };
            keys.push(abi::TypeParam {
                name: k.clone(),
                bound: Some(abi::Bound::KeyOf(m)),
                default: None,
            });
        }
        self.keyed = names;
        let plain = params
            .iter()
            .map(|p| &p.type_ref)
            .chain(&ret)
            .all(|t| self.keyed_plain(t));
        self.keyed.clear();
        plain.then_some((params, ret, keys))
    }

    /// [`Self::callable`], with `keys` among its type parameters, and
    /// what it throws and its promise rejects with as `fails`.
    #[allow(clippy::too_many_arguments)]
    fn callable_as(
        &mut self,
        form: Form,
        is_static: bool,
        tparams: &[TypeParam],
        sig: Sig<'_>,
        ret: Option<&TypeRef>,
        (throws, rejects): (&Throws, &Throws),
        doc: Option<String>,
        cx: &Tcx,
        keys: Vec<abi::TypeParam>,
    ) -> Vec<Overload> {
        let place = cx.place.clone();
        // The IR has no constructor type parameters: they read as their
        // default, else a class or interface they're bounded by, else `Any`.
        let ctor_cx;
        let (own_tparams, cx) = if matches!(form, Form::Ctor) && !tparams.is_empty() {
            let any = abi::Type::Any;
            let mut subst = (*cx.subst).clone();
            for p in tparams {
                subst.insert(p.name.clone(), any.clone());
            }
            for p in tparams {
                let pcx = Tcx {
                    subst: std::rc::Rc::new(subst.clone()),
                    ..cx.clone()
                };
                let bound = p.constraint.as_ref().map(|c| self.ty(c, &pcx));
                let t = match (&p.default, bound) {
                    (Some(d), _) => self.inner(d, &pcx),
                    (None, Some(b @ abi::Type::Named(_))) if !self.is_enum(&b, &cx.place) => b,
                    _ => any.clone(),
                };
                self.warn(format!(
                    "{}: the constructor's own type parameter `{}` reads as `{}`",
                    cx.location(),
                    p.name,
                    print_type(&t)
                ));
                subst.insert(p.name.clone(), t);
            }
            ctor_cx = Tcx {
                subst: std::rc::Rc::new(subst),
                ..cx.clone()
            };
            (Vec::new(), &ctor_cx)
        } else {
            let key = match (&cx.owner, &form) {
                (Some(o), Form::Method(n)) => format!("{o}.{n}"),
                (None, Form::Method(n)) => n.clone(),
                _ => String::new(),
            };
            // A type parameter that types the rest parameter is the rest's
            // tuple, which the IR reads as its array bound.
            let rest = rest_tparam(tparams, sig.params);
            // The callable's own type parameter hides an outer one of its
            // name.
            let hidden = tparams.iter().any(|p| cx.subst.contains_key(&p.name));
            let cx = if rest.is_some() || hidden {
                let mut subst = (*cx.subst).clone();
                for p in tparams {
                    subst.remove(&p.name);
                }
                if let Some(p) = rest {
                    let bound = p.constraint.as_ref().expect("an array bound");
                    let t = match self.ty(bound, cx) {
                        t @ abi::Type::Array(_) => t,
                        _ => abi::Type::Array(Box::new(abi::Type::Any)),
                    };
                    subst.insert(p.name.clone(), t);
                }
                ctor_cx = Tcx {
                    subst: std::rc::Rc::new(subst),
                    ..cx.clone()
                };
                &ctor_cx
            } else {
                cx
            };
            let kept: Vec<TypeParam> = tparams
                .iter()
                .filter(|p| rest.is_none_or(|r| r.name != p.name))
                .cloned()
                .collect();
            let mut own = self.tparams(&kept, sig.scope, &place, Some(&key), None);
            own.extend(keys);
            (own, cx)
        };
        let (mut result, js_null) = match ret {
            Some(TypeRef::Never) => (abi::Type::Never, false),
            Some(r) => self.result(r, &cx.returned(), false),
            None => (abi::Type::Unit, false),
        };
        let specific = match throws {
            Throws::Type(t) => Some(self.throws_enum(t, cx)),
            _ => None,
        };
        let rejection = match (rejects, &result) {
            (Throws::None, _) => None,
            (Throws::Type(t), abi::Type::Future(..)) => Some(self.throws_enum(t, cx)),
            (Throws::Never, abi::Type::Future(..)) => Some(abi::Path::never()),
            _ => {
                self.warn_ignored_tag(format!(
                    "{}: `@tw-rejects` is ignored, as it doesn't return a `Promise`",
                    cx.location()
                ));
                None
            }
        };
        // A `never` return always throws, whatever `@throws` says. A
        // promise's `@throws` names its rejections, unless `@tw-rejects`
        // does: then it's what the call itself throws.
        let throws = match (throws, &mut result) {
            _ if matches!(ret, Some(TypeRef::Never)) => {
                Some(specific.unwrap_or_else(abi::Path::err))
            }
            (_, abi::Type::Future(_, e)) => match rejection {
                Some(r) => {
                    *e = r;
                    specific
                }
                None => {
                    match (specific, throws) {
                        (Some(s), _) => *e = s,
                        (None, Throws::Never) => *e = abi::Path::never(),
                        _ => {}
                    }
                    None
                }
            },
            (Throws::Never, _) => None,
            _ => Some(specific.unwrap_or_else(abi::Path::err)),
        };
        let js_name = match &form {
            Form::Method(n) | Form::Set(n) => n.as_str(),
            Form::Ctor => "constructor",
        };
        let once = self.once_params(cx.owner.as_deref(), js_name);
        let cancel = match result {
            abi::Type::Future(..) => self.cancel_param(&sig, cx),
            _ => None,
        };
        let variants = self.expand(&sig, js_name, cx);
        variants
            .into_iter()
            .map(|mut v| {
                for p in &mut v.params {
                    p.once = once.contains(&p.name) && self.is_callback(&p.ty, &cx.place);
                }
                let mut lets = std::mem::take(&mut v.lets);
                if let Some(cancel) = &cancel {
                    lets.extend(cancellable(&mut v, cancel));
                }
                let mut o = build(
                    &form,
                    is_static,
                    v,
                    own_tparams.clone(),
                    result.clone(),
                    js_null,
                    throws.clone(),
                    doc.clone(),
                );
                o.member.meta.attrs.js.extend(lets);
                o
            })
            .collect()
    }

    /// The parameters config marks `@once` on `owner.member` (JS names).
    fn once_params(&self, owner: Option<&str>, member: &str) -> Vec<String> {
        let path = match owner {
            Some(o) => format!("{o}.{member}."),
            None => format!("{member}."),
        };
        self.opts
            .once
            .iter()
            .filter_map(|spec| spec.strip_prefix(&path))
            .filter(|p| !p.contains('.'))
            .map(str::to_string)
            .collect()
    }

    /// The named throws enum of `@throws {T}`, so a typed member never
    /// reads as bare `throws` (IR.md §15). Its classes are the arms, a
    /// subclass before its parents, shared by every use of the same set.
    /// It extends `err` unless it names `TypeError` or `RangeError`, which
    /// `err` folds into one arm: then it's an arm per class and its own
    /// `@fallback Error(Str)`.
    fn throws_enum(&mut self, t: &TypeRef, cx: &Tcx) -> abi::Path {
        let builtin = |t: &TypeRef| match t {
            TypeRef::Reference { segments, .. } => match segments.last().map(String::as_str) {
                Some(n @ ("Error" | "TypeError" | "RangeError")) => Some(n.to_string()),
                _ => None,
            },
            _ => None,
        };
        let members = match t {
            TypeRef::Union(u) => u.members().to_vec(),
            t => vec![t.clone()],
        };
        // A builtin isn't read, which would stub it: `@js` names the global.
        let mut classes: Vec<abi::Path> = Vec::new();
        let mut raw = Vec::new();
        for m in &members {
            match builtin(m) {
                Some(n) => classes.push(abi::Path::new([n.as_str()])),
                None => self.leaves(m, cx, &mut raw),
            }
        }
        for (leaf, _) in raw {
            if let Leaf::Ty(abi::Type::Named(r)) = leaf {
                if !classes.contains(&r.path) {
                    classes.push(r.path);
                }
            }
        }
        classes.dedup();
        let is = |c: &abi::Path, n: &str| c.segments.len() == 1 && c.segments[0] == n;
        let own = classes
            .iter()
            .any(|c| is(c, "TypeError") || is(c, "RangeError"));
        let mut arms: Vec<abi::Path> = classes
            .iter()
            .filter(|c| !is(c, "Error"))
            .cloned()
            .collect();
        self.subclasses_first(&mut arms, cx);
        let mut printed: Vec<String> = arms.iter().map(|c| c.segments.join(".")).collect();
        printed.sort();
        let key = format!("throws:{:?}:{printed:?}:{own}", cx.place);
        if let Some(abi::Type::Named(r)) = self.synth_ref(&key, &cx.place) {
            return r.path;
        }
        let stems: Vec<String> = arms
            .iter()
            .map(|c| {
                let last = c.segments.last().unwrap();
                names::pascal(last.strip_suffix("Error").unwrap_or(last))
            })
            .collect();
        // `@throws {Error}` alone is `ErrorErr`, still apart from untyped.
        let name = match stems.is_empty() {
            false => format!("{}Err", stems.join("Or")),
            true => "ErrorErr".to_string(),
        };
        let mut out: Vec<abi::Arm> = Vec::new();
        for c in arms {
            let base = names::pascal(c.segments.last().unwrap());
            let arm = names::unique(&base, |n| {
                (!own && matches!(n, "TypeError"))
                    || n == "Error"
                    || out.iter().any(|a| a.name == n)
            });
            let new = self.error_new(&c, cx);
            let instance = abi::JsEntry::Instance(vec![abi::InstancePred {
                of: Some(c),
                props: Vec::new(),
            }]);
            out.push(abi::Arm {
                meta: abi::Meta {
                    attrs: abi::Attrs {
                        js: std::iter::once(instance).chain(new).collect(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                name: arm,
                payload: vec![abi::Type::StrBox],
                value: None,
            });
        }
        let extends = match own {
            true => {
                out.push(abi::Arm {
                    meta: abi::Meta {
                        attrs: abi::Attrs {
                            fallback: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    name: "Error".into(),
                    payload: vec![abi::Type::StrBox],
                    value: None,
                });
                Vec::new()
            }
            false => vec![abi::Path::err()],
        };
        let named = Named {
            name,
            place: cx.place.clone(),
            id: None,
            utility: false,
        };
        match self.synth_enum_with(key, out, extends, cx, named) {
            abi::Type::Named(r) => r.path,
            _ => abi::Path::err(),
        }
    }

    /// Order error classes so each comes before any class it extends: a
    /// subclass's arm must be tested first.
    fn subclasses_first(&self, classes: &mut Vec<abi::Path>, cx: &Tcx) {
        let mut out: Vec<abi::Path> = Vec::new();
        for c in std::mem::take(classes) {
            let at = out
                .iter()
                .position(|o| self.extends_class(&c, o, cx))
                .unwrap_or(out.len());
            out.insert(at, c);
        }
        *classes = out;
    }

    /// Whether `sub` extends `sup`, through the TS declarations: a class
    /// its parent, an interface each of its.
    fn extends_class(&self, sub: &abi::Path, sup: &abi::Path, cx: &Tcx) -> bool {
        self.resolve_id(&sub.segments, cx)
            .is_some_and(|id| self.extends_named(id, sup, 0))
    }

    fn extends_named(&self, id: TypeId, sup: &abi::Path, depth: usize) -> bool {
        let parents: Vec<&Heritage> = match &self.gctx.get_type(id).kind {
            TypeKind::Class(c) => c.extends.iter().collect(),
            TypeKind::Interface(i) => i.extends.iter().collect(),
            _ => return false,
        };
        depth < 32
            && parents.into_iter().any(|h| {
                let TypeRef::Reference { segments, .. } = &h.type_ref else {
                    return false;
                };
                segments.last() == sup.segments.last()
                    || self
                        .heritage_id(h)
                        .is_some_and(|p| self.extends_named(p, sup, depth + 1))
            })
    }

    /// The parameter whose dictionary takes an `AbortSignal` as `signal`,
    /// with the paths of `AbortController` and `AbortSignal`, when both
    /// are declared: a dropped future then aborts the call (IR.md §16).
    fn cancel_param(&mut self, sig: &Sig<'_>, cx: &Tcx) -> Option<Cancel> {
        if !self.opts.cancel || !self.declares_controller(cx) {
            return None;
        }
        if !self.declares_join(cx) {
            if self.signal_param(sig, cx).is_some() {
                self.warn(
                    "`AbortSignal.any` isn't declared, so no member is cancellable: a cancel signal joins the caller's through it",
                );
            }
            return None;
        }
        let path = |l: &mut Self, name: &str| {
            let r = TypeRef::Reference {
                segments: vec![name.into()],
                generic_args: Vec::new(),
            };
            match l.ty(&r, cx) {
                abi::Type::Named(r) => Some(r.path),
                _ => None,
            }
        };
        let controller = path(self, "AbortController")?;
        let signal = path(self, "AbortSignal")?;
        let (index, param, ty, id) = self.signal_param(sig, cx)?;
        let dictionary = match (self.is_dictionary(id, 0), self.ty(&ty, cx)) {
            (true, abi::Type::Named(r)) => Some(r.path),
            _ => None,
        };
        Some(Cancel {
            param,
            index,
            dictionary,
            controller,
            signal,
        })
    }

    /// The first parameter typed as an interface with an `AbortSignal`
    /// `signal`: its position, name, type and declaration.
    fn signal_param(
        &mut self,
        sig: &Sig<'_>,
        cx: &Tcx,
    ) -> Option<(usize, String, TypeRef, TypeId)> {
        let names = self.param_names(sig.params, cx);
        for (index, (p, name)) in sig.params.iter().zip(names).enumerate() {
            let ty = p
                .type_ref
                .split_empties()
                .map_or_else(|| p.type_ref.clone(), |(t, _)| t);
            let TypeRef::Reference { segments, .. } = &ty else {
                continue;
            };
            let Some(id) = self.resolve_id(segments, &cx.at(sig.scope)) else {
                continue;
            };
            let TypeKind::Interface(i) = &self.gctx.get_type(id).kind else {
                continue;
            };
            let has_signal = i.members.iter().any(|m| {
                matches!(m, Member::Getter(g) if g.js_name == "signal"
                    && g.type_ref.format_ts().contains("AbortSignal"))
            });
            if has_signal {
                return Some((index, name, ty, id));
            }
        }
        None
    }

    /// Whether the input declares the `AbortController` cancellation
    /// calls: its constructor, `signal` and `abort`.
    fn declares_controller(&self, cx: &Tcx) -> bool {
        let Some(id) = self.resolve_id(&["AbortController".to_string()], cx) else {
            return false;
        };
        let TypeKind::Class(c) = &self.gctx.get_type(id).kind else {
            return false;
        };
        let has = |f: &dyn Fn(&Member) -> bool| c.members.iter().any(f);
        has(&|m| matches!(m, Member::Constructor(k) if k.params.is_empty()))
            && has(&|m| matches!(m, Member::Getter(g) if g.js_name == "signal"))
            && has(&|m| matches!(m, Member::Method(f) if f.js_name == "abort"))
    }

    /// Whether the input declares the `AbortSignal.any` that joins the
    /// controller's signal with the caller's.
    fn declares_join(&self, cx: &Tcx) -> bool {
        let Some(id) = self.resolve_id(&["AbortSignal".to_string()], cx) else {
            return false;
        };
        let TypeKind::Class(s) = &self.gctx.get_type(id).kind else {
            return false;
        };
        s.members
            .iter()
            .any(|m| matches!(m, Member::StaticMethod(f) if f.js_name == "any"))
    }

    /// Parameter names as TypeScript spells them, which generators make
    /// their own. Only a repeat, which the IR can't hold, is renamed.
    fn param_names(&mut self, params: &[Param], cx: &Tcx) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for p in params {
            let name = p.js_name.clone().unwrap_or_else(|| p.name.clone());
            let unique = names::unique(&name, |n| out.contains(&n.to_string()));
            if unique != name {
                self.warn(format!(
                    "{}: parameter `{name}` repeats an earlier one's name, so it's `{unique}`",
                    cx.location()
                ));
            }
            out.push(unique);
        }
        out
    }

    /// The variants of `js_name`'s signature `sig`: none when a parameter
    /// is `never`.
    fn expand(&mut self, sig: &Sig<'_>, js_name: &str, cx: &Tcx) -> Vec<Variant> {
        let params = sig.params;
        let (fixed, rest) = match params.split_last() {
            Some((last, init)) if last.variadic => (init, Some(last)),
            _ => (params, None),
        };
        let pnames = self.param_names(params, cx);
        let tags: Vec<Option<String>> = params.iter().map(|p| type_arg_tag(&p.type_ref)).collect();
        let fills: Vec<LiteralFields> = params
            .iter()
            .map(|p| match cx.export {
                true => Default::default(),
                false => self.literal_fields(&p.type_ref, &cx.at(sig.scope)),
            })
            .collect();
        let made: Vec<Option<abi::Path>> = params
            .iter()
            .zip(&fills)
            .map(|(p, f)| self.constant_dictionary(&p.type_ref, &f.1, &cx.at(sig.scope)))
            .collect();
        let unshared: Vec<bool> = params.iter().map(|p| rejects_shared(&p.type_ref)).collect();
        let mut never = None;
        let mut unions = Vec::new();
        let arms: Vec<(Vec<Arm>, bool)> = fixed
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let pcx = Tcx {
                    view: !cx.export && matches!(p.slice_mode, Some(SliceModeHint::View { .. })),
                    ..cx.param(&p.name)
                };
                // A literal the call fills isn't the caller's to give.
                let filled = (!fills[i].0.is_empty()).then(|| open_args(&p.type_ref, &fills[i].0));
                let ty = filled.as_ref().unwrap_or(&p.type_ref);
                let mut raw = Vec::new();
                self.arm_leaves(ty, &pcx, &mut raw);
                if raw.is_empty() {
                    never.get_or_insert(i);
                }
                let (mut arms, union) = self.arms(ty, &pcx);
                unions.push(union);
                // An export receives JS `null` as its own absence.
                if cx.export {
                    arms = fold_absent(arms, false);
                } else if let Some(SliceModeHint::View { mutable }) = p.slice_mode {
                    arms = with_views(arms, mutable);
                }
                let admits_undefined = arms.iter().any(|a| matches!(a, Arm::Undefined));
                (arms, admits_undefined)
            })
            .collect();
        // No argument is a `never`, so nothing can call the overload.
        if let Some(i) = never {
            let message = format!(
                "{}: parameter `{}` is `never`, so the overload is uncallable and isn't lowered",
                cx.location(),
                pnames[i]
            );
            self.unlowered(cx, Some(js_name), message);
            return Vec::new();
        }
        // A parameter is omittable when optional, or when it admits
        // `undefined` and every parameter after it is omittable.
        let mut omittable = vec![false; fixed.len()];
        let mut trailing = true;
        for i in (0..fixed.len()).rev() {
            omittable[i] = fixed[i].optional || (trailing && arms[i].1);
            trailing &= omittable[i];
        }
        let first_cut = (0..=fixed.len())
            .find(|&k| omittable[k..].iter().all(|&o| o))
            .unwrap_or(fixed.len());
        let rest_ty = rest.map(|r| {
            let rcx = cx.param(&r.name);
            match self.ty(&r.type_ref, &rcx) {
                t @ abi::Type::Array(_) => t,
                t => abi::Type::Array(Box::new(t)),
            }
        });
        let mut out = Vec::new();
        for cut in first_cut..=fixed.len() {
            // A rest argument follows every fixed one, so it rides only on
            // the full cut: omitting a parameter before it would shift it.
            let spread = rest.is_some() && cut == fixed.len();
            let mut choices: Vec<Vec<Arm>> = Vec::new();
            for i in 0..cut {
                let followed = i + 1 < cut || spread;
                let mut a: Vec<Arm> = arms[i]
                    .0
                    .iter()
                    .filter(|a| !matches!(a, Arm::Undefined))
                    .cloned()
                    .collect();
                // An absent argument the call still has to pass rides on the
                // first value arm as `T?`, or is passed as `undefined`.
                let absent = arms[i].1 || fixed[i].optional;
                if absent && (followed || !omittable[i]) {
                    match a.iter_mut().find(|a| matches!(a, Arm::Value(_))) {
                        Some(Arm::Value(t)) => {
                            // `x?: T | null` is three states under
                            // `--strict-nullable`, else one absence.
                            let v = std::mem::replace(t, abi::Type::Unit);
                            *t = with_empties(v, false, true, self.opts.strict_nullable);
                        }
                        _ => a.push(Arm::Undefined),
                    }
                } else if absent && omittable[i] && !cx.export {
                    // Omitting the argument is its `undefined`, so a value
                    // arm keeps only the `null` that's left: none by
                    // default, as for `T | undefined`, and `T!` under
                    // `--strict-nullable`.
                    if let Some(Arm::Value(t)) = a.iter_mut().find(|a| matches!(a, Arm::Value(_))) {
                        let (v, undefined, null) =
                            split_empties(std::mem::replace(t, abi::Type::Unit));
                        *t = match (undefined || null) && self.opts.strict_nullable {
                            true => abi::Type::optional(v, true),
                            false => v,
                        };
                    }
                }
                if a.is_empty() {
                    a.push(Arm::Undefined);
                }
                choices.push(a);
            }
            for combo in product(&choices) {
                let mut v = Variant {
                    params: Vec::new(),
                    args: Vec::new(),
                    shaped: false,
                    slots: Vec::new(),
                    lets: Vec::new(),
                };
                for (i, arm) in combo.into_iter().enumerate() {
                    let name = &pnames[i];
                    match arm {
                        Arm::Value(_) if made[i].is_some() => {
                            v.make(name, made[i].as_ref().unwrap(), fills[i].1.clone());
                        }
                        Arm::Value(t) => {
                            let view = matches!(t, abi::Type::View { .. });
                            v.push_param(name, t, tags[i].clone());
                            let p = v.params.last_mut().unwrap();
                            p.unshared = view && unshared[i];
                            p.union = unions[i];
                            if !fills[i].1.is_empty() {
                                v.fill_last(fills[i].1.clone());
                            }
                        }
                        Arm::Const(lit) => v.push_const(name, lit),
                        Arm::Undefined => {
                            v.args.push(abi::Telem::Undefined);
                            v.shaped = true;
                        }
                    }
                }
                if let (true, Some(t)) = (spread, &rest_ty) {
                    let name = &pnames[fixed.len()];
                    v.params.push(param(name, t.clone()));
                    v.args.push(abi::Telem::Spread(name.clone()));
                    v.slots.push(Slot::Param {
                        name: name.clone(),
                        ty: t.clone(),
                        rest: true,
                        tag: None,
                    });
                    v.shaped = true;
                }
                out.push(v);
            }
        }
        out
    }
}

impl Variant {
    /// Fill the parameter just pushed: the call passes a copy of it with
    /// `fields` set, made when the parameter is absent.
    fn fill_last(&mut self, fields: Vec<(String, abi::Expr)>) {
        let (Some(p), Some(Slot::Param { ty, .. }), Some(arg)) = (
            self.params.last_mut(),
            self.slots.last_mut(),
            self.args.last_mut(),
        ) else {
            return;
        };
        if !matches!(p.ty, abi::Type::Nullable(_, _)) {
            p.ty = abi::Type::Nullable(Box::new(p.ty.clone()), false);
            *ty = p.ty.clone();
        }
        *arg = abi::Telem::Fill {
            param: p.name.clone(),
            fields,
        };
        self.shaped = true;
    }

    fn push_param(&mut self, name: &str, ty: abi::Type, tag: Option<String>) {
        self.slots.push(Slot::Param {
            name: name.into(),
            ty: ty.clone(),
            rest: false,
            tag,
        });
        self.params.push(param(name, ty));
        self.args.push(abi::Telem::Param(name.into()));
    }

    /// Pass a `dictionary` the bridge makes, with `fields` set, where the
    /// caller would have nothing to set on it: no parameter.
    fn make(&mut self, name: &str, dictionary: &abi::Path, fields: Vec<(String, abi::Expr)>) {
        let mut new = dictionary.segments.clone();
        new.push("new".into());
        self.lets.push(abi::JsEntry::Let(
            name.into(),
            abi::Expr::Ref {
                path: new,
                call: Some(Vec::new()),
            },
        ));
        if let Some((_, abi::Expr::Lit(value))) = fields.first() {
            self.slots.push(Slot::Const {
                name: name.into(),
                value: value.clone(),
            });
        }
        self.args.push(abi::Telem::Fill {
            param: name.into(),
            fields,
        });
        self.shaped = true;
    }

    fn push_const(&mut self, name: &str, value: abi::Literal) {
        self.args.push(abi::Telem::Lit(value.clone()));
        self.slots.push(Slot::Const {
            name: name.into(),
            value,
        });
        self.shaped = true;
    }
}

/// Whether `t` admits every value: `any`, `unknown`, or a union with one.
fn is_top(t: &TypeRef) -> bool {
    match t {
        TypeRef::Any | TypeRef::Unknown => true,
        TypeRef::Union(u) => u.members().iter().any(is_top),
        _ => false,
    }
}

fn product(choices: &[Vec<Arm>]) -> Vec<Vec<Arm>> {
    let mut out = vec![Vec::new()];
    for c in choices {
        out = out
            .into_iter()
            .flat_map(|prefix| {
                c.iter().map(move |a| {
                    let mut p = prefix.clone();
                    p.push(a.clone());
                    p
                })
            })
            .collect();
    }
    out
}

/// The type parameter the rest parameter is typed by, when bounded by an
/// array or tuple (`...args: Args` with `Args extends any[]`).
fn rest_tparam<'a>(tparams: &'a [TypeParam], params: &[Param]) -> Option<&'a TypeParam> {
    let rest = params.last().filter(|p| p.variadic)?;
    let TypeRef::Reference {
        segments,
        generic_args,
        ..
    } = &rest.type_ref
    else {
        return None;
    };
    tparams.iter().find(|p| {
        matches!(&segments[..], [n] if *n == p.name)
            && generic_args.is_empty()
            && matches!(p.constraint, Some(TypeRef::Array(_) | TypeRef::Tuple(_)))
    })
}

/// The arms of a value read whole as `t`, beside `null` and `undefined`.
fn whole(t: abi::Type, null: bool, undefined: bool, strict: bool) -> Vec<Arm> {
    absent_arms(vec![Arm::Value(t)], null, undefined, strict)
}

/// `null` rides on the first value arm, as `T!`, or beside
/// `undefined` as `T?!` under `--strict-nullable` and plain `T?` otherwise
/// (IR.md §9). Only without a value arm is it a constant.
fn absent_arms(mut arms: Vec<Arm>, null: bool, undefined: bool, strict: bool) -> Vec<Arm> {
    if null {
        match arms.iter_mut().find(|a| matches!(a, Arm::Value(_))) {
            Some(Arm::Value(t)) => {
                let v = std::mem::replace(t, abi::Type::Unit);
                *t = with_empties(v, true, undefined, strict);
            }
            _ => arms.push(Arm::Const(abi::Literal::Null)),
        }
    }
    if undefined || arms.is_empty() {
        arms.push(Arm::Undefined);
    }
    arms
}

/// The empties of a setter's value arm: `T!` where the type admits
/// `null`, and `T` otherwise, in either mode. A setter not called writes
/// nothing, so `null` is a write of its own where an omitted argument's
/// `undefined` stands for it.
fn set_empties(arms: &mut [Arm], strict: bool) {
    if let Some(Arm::Value(t)) = arms.iter_mut().find(|a| matches!(a, Arm::Value(_))) {
        let (v, undefined, null) = split_empties(std::mem::replace(t, abi::Type::Unit));
        // By default `T?` is `null` beside `undefined`: the latter alone
        // is its own arm.
        *t = match null || (undefined && !strict) {
            true => abi::Type::optional(v, true),
            false => v,
        };
    }
}

/// Members keyed by a well-known symbol (`[Symbol.iterator]`) take its
/// name, with `@js(symbol = ...)` and no `name` (§6). Other symbol keys
/// have no IR form.
fn symbol_keys(out: &mut Vec<Overload>) {
    out.retain_mut(|o| {
        let name = match &o.member.kind {
            abi::MemberKind::Method(n) | abi::MemberKind::Get(n) | abi::MemberKind::Set(n) => n,
            _ => return true,
        };
        let Some(symbol) = name
            .strip_prefix("[Symbol.")
            .and_then(|s| s.strip_suffix(']'))
            .map(str::to_string)
        else {
            return true;
        };
        if !ts_gen_abi::validate::WELL_KNOWN_SYMBOLS.contains(&symbol.as_str()) {
            return false;
        }
        match &mut o.member.kind {
            abi::MemberKind::Method(n) | abi::MemberKind::Get(n) | abi::MemberKind::Set(n) => {
                *n = symbol.clone()
            }
            abi::MemberKind::New(_) => unreachable!(),
        }
        o.member
            .meta
            .attrs
            .js
            .retain(|e| !matches!(e, abi::JsEntry::Name(_)));
        o.member.meta.attrs.js.push(abi::JsEntry::Symbol(symbol));
        true
    });
}

/// `@js(index)` access by `key`: `at`, and `setAt` unless read-only.
pub(crate) fn index_members(
    key: abi::Type,
    read: abi::Type,
    write: Option<abi::Type>,
) -> Vec<abi::Member> {
    let key_name = if key == abi::Type::Str { "key" } else { "i" };
    let member = |name: &str, params, result| abi::Member {
        meta: abi::Meta {
            attrs: abi::Attrs {
                js: vec![abi::JsEntry::Index],
                ..Default::default()
            },
            ..Default::default()
        },
        export: false,
        is_static: false,
        kind: abi::MemberKind::Method(name.into()),
        tparams: Vec::new(),
        params,
        result,
        throws: None,
    };
    let mut out = vec![member("at", vec![param(key_name, key.clone())], read)];
    if let Some(value) = write {
        out.push(member(
            "setAt",
            vec![param(key_name, key), param("value", value)],
            abi::Type::Unit,
        ));
    }
    out
}

/// The value arms made nullable in place of a `null` arm, and of an
/// `undefined` one too when `undefined` is set.
fn fold_absent(arms: Vec<Arm>, undefined: bool) -> Vec<Arm> {
    let absent = |a: &Arm| match a {
        Arm::Const(abi::Literal::Null) => true,
        Arm::Undefined => undefined,
        _ => false,
    };
    // A JS caller may pass either empty, which only `T?` reads as none.
    let arms: Vec<Arm> = arms
        .into_iter()
        .map(|a| match a {
            Arm::Value(t @ abi::Type::Nullable(..)) => Arm::Value(abi::Type::optional(t, false)),
            a => a,
        })
        .collect();
    let has_value = arms.iter().any(|a| matches!(a, Arm::Value(_)));
    if !has_value || !arms.iter().any(absent) {
        return arms;
    }
    arms.into_iter()
        .filter(|a| !absent(a))
        .map(|a| match a {
            Arm::Value(t) => Arm::Value(nullable(t)),
            other => other,
        })
        .collect()
}

/// `{@slice view}`: a `*T[]` view beside each `T[]` copy, and a `*u8[]`
/// beside a `buffer`, zero-copy over a memory (IR.md §11). `{@slice mut
/// view}` says the callee writes into it too, as `*mut T[]`.
fn with_views(arms: Vec<Arm>, mutable: bool) -> Vec<Arm> {
    let view = |t: &abi::Type| {
        let elem = match t {
            abi::Type::Vec(e) => e.clone(),
            abi::Type::Buffer => Box::new(abi::Type::Scalar(abi::Scalar::U8)),
            _ => return None,
        };
        Some(abi::Type::View { mutable, elem })
    };
    let mut out: Vec<Arm> = Vec::new();
    for a in arms {
        let view = match &a {
            Arm::Value(t) => view(t),
            _ => None,
        };
        out.push(a);
        // A `buffer` and a `u8[]` arm share the one view of bytes.
        if let Some(v) = view.map(Arm::Value) {
            if !out.contains(&v) {
                out.push(v);
            }
        }
    }
    out
}

/// A typed array over an `ArrayBuffer` (`Uint8Array<ArrayBuffer>`), which
/// rejects a view of shared memory.
fn rejects_shared(t: &TypeRef) -> bool {
    match t {
        TypeRef::Union(u) => u.members().iter().any(rejects_shared),
        TypeRef::Reference {
            segments,
            generic_args,
        } => {
            segments.len() == 1
                && crate::ir::TypedArrayElement::of_typed_array(&segments[0]).is_some()
                && SharedMemory::of_typed_array_args(generic_args) == SharedMemory::Rejected
        }
        _ => false,
    }
}

fn nullable(t: abi::Type) -> abi::Type {
    match t {
        t @ abi::Type::Nullable(_, _) => t,
        t => abi::Type::Nullable(Box::new(t), false),
    }
}

/// A result whose absence crosses to JS as `null`: its `T?`, or its
/// `future<T?>`'s. A `T?!` already has both.
pub(super) fn with_null(t: abi::Type) -> abi::Type {
    match t {
        abi::Type::Nullable(t, _) if !matches!(*t, abi::Type::Nullable(..)) => {
            abi::Type::Nullable(t, true)
        }
        abi::Type::Future(v, e) => abi::Type::Future(Box::new(with_null(*v)), e),
        t => t,
    }
}

fn param(name: &str, ty: abi::Type) -> abi::Param {
    abi::Param {
        name: name.into(),
        ty,
        once: false,
        unshared: false,
        union: false,
        span: abi::Span::default(),
    }
}

impl Lowerer<'_> {
    /// The fields a dictionary parameter's type fixes to one literal: a
    /// required one typed by a string literal, or by exactly a type
    /// parameter the reference gives one; beside the type arguments giving
    /// them, which the caller no longer chooses.
    fn literal_fields(&self, t: &TypeRef, cx: &Tcx) -> LiteralFields {
        let t = t.split_empties().map_or_else(|| t.clone(), |(t, _)| t);
        let TypeRef::Reference {
            segments,
            generic_args,
        } = &t
        else {
            return Default::default();
        };
        let Some(id) = self.resolve_id(segments, cx) else {
            return Default::default();
        };
        let TypeKind::Interface(i) = &self.gctx.get_type(id).kind else {
            return Default::default();
        };
        if !self.is_dictionary(id, 0) {
            return Default::default();
        }
        let (mut args, mut out) = (Vec::new(), Vec::new());
        let mut fill = |field: &str, lit: &str| {
            out.push((
                field.to_string(),
                abi::Expr::Lit(abi::Literal::Str(lit.to_string())),
            ));
        };
        for m in &i.members {
            let Member::Getter(g) = m else { continue };
            if let (TypeRef::StringLiteral(lit), false) = (&g.type_ref, g.optional) {
                fill(&g.js_name, lit);
            }
            if !self.gctx.literal_fills.contains(&(id, g.js_name.clone())) {
                continue;
            }
            for (at, (tp, arg)) in i.type_params.iter().zip(generic_args).enumerate() {
                if let (TypeRef::StringLiteral(lit), true) =
                    (arg, crate::ir::is_type_param(&g.type_ref, &tp.name))
                {
                    fill(&g.js_name, lit);
                    args.push(at);
                }
            }
        }
        (args, out)
    }

    /// The dictionary a parameter's type names, when the call fills its
    /// every field with `fields`: the caller has nothing to set on it.
    fn constant_dictionary(
        &mut self,
        t: &TypeRef,
        fields: &[(String, abi::Expr)],
        cx: &Tcx,
    ) -> Option<abi::Path> {
        if fields.is_empty() {
            return None;
        }
        let t = t.split_empties().map_or_else(|| t.clone(), |(t, _)| t);
        let TypeRef::Reference { segments, .. } = &t else {
            return None;
        };
        let id = self.resolve_id(segments, cx)?;
        let TypeKind::Interface(i) = &self.gctx.get_type(id).kind else {
            return None;
        };
        let filled = |name: &str| fields.iter().any(|(f, _)| f == name);
        let constant = i.extends.is_empty()
            && i.members.iter().all(|m| match m {
                Member::Getter(g) => filled(&g.js_name),
                Member::Setter(s) => filled(&s.js_name),
                _ => false,
            });
        if !constant {
            return None;
        }
        match self.ty(&t, cx) {
            abi::Type::Named(r) => Some(r.path),
            _ => None,
        }
    }

    fn is_callback(&self, t: &abi::Type, from: &Place) -> bool {
        match t {
            abi::Type::Nullable(t, _) => self.is_callback(t, from),
            t => self.is_fn(t, from),
        }
    }
}

/// What makes a member cancellable: the parameter whose dictionary takes
/// the `signal`, and the paths of `AbortController` and `AbortSignal`.
struct Cancel {
    param: String,
    /// The parameter's position in the JS call.
    index: usize,
    /// The dictionary's path, when the bridge can make one (`@js(object)
    /// new()`).
    dictionary: Option<abi::Path>,
    controller: abi::Path,
    signal: abi::Path,
}

/// Make `v` cancellable through the `signal` of its dictionary parameter:
/// a fresh controller lives with the future, its signal fills the
/// dictionary, joined with one the caller set there, and dropping the
/// future aborts it. A variant without the parameter passes a dictionary
/// the bridge makes in its place. Returns the `let` and `cancel` entries.
fn cancellable(v: &mut Variant, cancel: &Cancel) -> Vec<abi::JsEntry> {
    let param = cancel.param.as_str();
    let path = |segments: Vec<String>, call: Option<Vec<abi::Expr>>| abi::Expr::Ref {
        path: segments,
        call,
    };
    let new = |class: &abi::Path| {
        let mut new = class.segments.clone();
        new.push("new".into());
        path(new, Some(Vec::new()))
    };
    let Some(p) = v.params.iter_mut().find(|p| p.name == param) else {
        let rest = v
            .slots
            .iter()
            .any(|s| matches!(s, Slot::Param { rest: true, .. }));
        let args = if v.shaped {
            v.args.len()
        } else {
            v.params.len()
        };
        let Some(dictionary) = cancel.dictionary.as_ref().filter(|_| !rest) else {
            return Vec::new();
        };
        if args > cancel.index {
            return Vec::new();
        }
        let taken = |n: &str| v.params.iter().any(|p| p.name == n);
        let object = names::unique(param, taken);
        let ctl = names::unique("ctl", |n| taken(n) || n == object);
        if !v.shaped {
            v.args = v
                .params
                .iter()
                .map(|p| abi::Telem::Param(p.name.clone()))
                .collect();
            v.shaped = true;
        }
        v.args.resize(cancel.index, abi::Telem::Undefined);
        v.args.push(abi::Telem::Fill {
            param: object.clone(),
            fields: vec![(
                "signal".into(),
                path(vec![ctl.clone(), "signal".into()], None),
            )],
        });
        return vec![
            abi::JsEntry::Let(object, new(dictionary)),
            abi::JsEntry::Let(ctl.clone(), new(&cancel.controller)),
            abi::JsEntry::Cancel(path(vec![ctl, "abort".into()], None)),
        ];
    };
    // A fill creates the dictionary when it's absent.
    if !matches!(p.ty, abi::Type::Nullable(_, _)) {
        p.ty = abi::Type::Nullable(Box::new(p.ty.clone()), false);
    }
    if let Some(Slot::Param { ty, .. }) = v
        .slots
        .iter_mut()
        .find(|s| matches!(s, Slot::Param { name, .. } if name == param))
    {
        if !matches!(ty, abi::Type::Nullable(_, _)) {
            *ty = abi::Type::Nullable(Box::new(ty.clone()), false);
        }
    }
    let ctl = names::unique("ctl", |n| v.params.iter().any(|p| p.name == n));
    if !v.shaped {
        v.args = v
            .params
            .iter()
            .map(|p| abi::Telem::Param(p.name.clone()))
            .collect();
        v.shaped = true;
    }
    let mut any = cancel.signal.segments.clone();
    any.push("any".into());
    let joined = path(
        any,
        Some(vec![abi::Expr::Array(vec![
            path(vec![param.to_string(), "signal".into()], None),
            path(vec![ctl.clone(), "signal".into()], None),
        ])]),
    );
    for t in &mut v.args {
        match t {
            abi::Telem::Param(p) if p == param => {
                *t = abi::Telem::Fill {
                    param: param.to_string(),
                    fields: vec![("signal".into(), joined.clone())],
                };
            }
            abi::Telem::Fill { param: p, fields } if p == param => {
                fields.push(("signal".into(), joined.clone()));
            }
            _ => {}
        }
    }
    vec![
        abi::JsEntry::Let(ctl.clone(), new(&cancel.controller)),
        abi::JsEntry::Cancel(path(vec![ctl, "abort".into()], None)),
    ]
}

/// `@js(object) new();` for a dictionary.
fn object_ctor() -> abi::Member {
    abi::Member {
        meta: abi::Meta {
            attrs: abi::Attrs {
                js: vec![abi::JsEntry::Object],
                ..Default::default()
            },
            ..Default::default()
        },
        export: false,
        is_static: false,
        kind: abi::MemberKind::New(None),
        tparams: Vec::new(),
        params: Vec::new(),
        result: abi::Type::Unit,
        throws: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn build(
    form: &Form,
    is_static: bool,
    v: Variant,
    tparams: Vec<abi::TypeParam>,
    result: abi::Type,
    js_null: bool,
    throws: Option<abi::Path>,
    doc: Option<String>,
) -> Overload {
    let slots = v.slots;
    let mut js = Vec::new();
    let kind = match form {
        Form::Method(n) => {
            let name = names::escape_member(n);
            js.extend(names::rename(&name, n));
            abi::MemberKind::Method(name)
        }
        Form::Ctor => abi::MemberKind::New(None),
        Form::Set(n) => {
            let name = names::escape_member(n);
            js.extend(names::rename(&name, n));
            abi::MemberKind::Set(name)
        }
    };
    if v.shaped {
        js.push(abi::JsEntry::Args(v.args));
    }
    let member = abi::Member {
        meta: abi::Meta {
            doc,
            attrs: abi::Attrs {
                js,
                ..Default::default()
            },
            ..Default::default()
        },
        export: false,
        is_static,
        kind,
        tparams,
        params: v.params,
        result: if js_null { with_null(result) } else { result },
        throws,
    };
    Overload { member, slots }
}

/// The member's key, less the declaration path: what must be unique
/// within one declaration.
fn local_key(m: &abi::Member) -> String {
    let (tag, name) = match &m.kind {
        abi::MemberKind::Method(n) => ("", n.as_str()),
        abi::MemberKind::Get(n) => ("get:", n.as_str()),
        abi::MemberKind::Set(n) => ("set:", n.as_str()),
        abi::MemberKind::New(n) => ("new:", n.as_deref().unwrap_or("")),
    };
    let params: Vec<String> = m.params.iter().map(|p| print_type(&p.ty)).collect();
    format!(
        "{}{tag}{name}({})",
        if m.is_static { "." } else { "#" },
        params.join(",")
    )
}

fn js_name(m: &abi::Member) -> Option<String> {
    m.meta.attrs.js.iter().find_map(|e| match e {
        abi::JsEntry::Name(n) => Some(n.clone()),
        _ => None,
    })
}

/// The IR name, and the name the convention is applied to: a
/// constructor's is `new`.
fn base_name(m: &abi::Member) -> String {
    match &m.kind {
        abi::MemberKind::Method(n) | abi::MemberKind::Get(n) | abi::MemberKind::Set(n) => {
            js_name(m).unwrap_or_else(|| n.clone())
        }
        abi::MemberKind::New(_) => "new".into(),
    }
}

pub(crate) fn rename_member(m: &mut abi::Member, to: &str) {
    let original = base_name(m);
    match &mut m.kind {
        abi::MemberKind::Method(n) | abi::MemberKind::Get(n) | abi::MemberKind::Set(n) => {
            *n = names::escape_member(to);
            m.meta
                .attrs
                .js
                .retain(|e| !matches!(e, abi::JsEntry::Name(_)));
            let symbol = m
                .meta
                .attrs
                .js
                .iter()
                .any(|e| matches!(e, abi::JsEntry::Symbol(_)));
            if *n != original && !symbol {
                m.meta.attrs.js.insert(0, abi::JsEntry::Name(original));
            }
        }
        // `newWithRequest` is `new withRequest(...)`; the JS call is still
        // `new C(...)`.
        abi::MemberKind::New(n) => {
            *n = match to.strip_prefix("new") {
                Some("") | None => None,
                Some(rest) => Some(names::camel(rest)),
            }
        }
    }
}

/// Name every overload of `group` (indices into `overloads`, the first
/// being the primary) by the constant-expansion convention.
fn rename_group(overloads: &mut [Overload], group: &[usize]) {
    let base = base_name(&overloads[group[0]].member);
    // A tagged parameter names its overload like a constant.
    let tags: Vec<Vec<Option<abi::Literal>>> = group
        .iter()
        .map(|&i| {
            overloads[i]
                .slots
                .iter()
                .map(|s| match s {
                    Slot::Param { tag: Some(t), .. } => Some(abi::Literal::Str(t.clone())),
                    _ => None,
                })
                .collect()
        })
        .collect();
    let sigs: Vec<Vec<naming::Slot<'_>>> = group
        .iter()
        .zip(&tags)
        .map(|(&i, tags)| {
            overloads[i]
                .slots
                .iter()
                .zip(tags)
                .flat_map(|(s, tag)| match (s, tag) {
                    (Slot::Param { name, .. }, Some(value)) => {
                        vec![naming::Slot::Const { name, value }]
                    }
                    // A group shares one key, so no position is retyped
                    // but a setter's `value`, which names nothing.
                    (Slot::Param { name, ty, rest, .. }, None) => vec![naming::Slot::Param {
                        name,
                        ty,
                        rest: *rest,
                        dictionary: false,
                    }],
                    (Slot::Const { name, value }, _) => vec![naming::Slot::Const { name, value }],
                })
                .collect()
        })
        .collect();
    let names = naming::variant_names(&base, &sigs);
    for (&i, name) in group.iter().zip(names) {
        rename_member(&mut overloads[i].member, &name);
    }
}

/// A type constructed through more than one source, its own constructors
/// or a value's, names the later sources' constructors after their values
/// (`@js(new = Wrap2) new wrap2(...)`).
pub(crate) fn name_constructs(overloads: &mut [Overload]) {
    let mut first = None;
    for o in overloads {
        let m = &mut o.member;
        let abi::MemberKind::New(name) = &mut m.kind else {
            continue;
        };
        let source = m.meta.attrs.js.new_value().cloned();
        match (&first, &source) {
            (None, _) => first = Some(source),
            (Some(f), Some(p)) if *f != source && name.is_none() => {
                *name = Some(names::escape_member(&names::camel(
                    p.segments.last().unwrap(),
                )));
            }
            _ => {}
        }
    }
}

/// Rename overloads whose keys collide, only on conflict (IR.md §7).
/// Identical overloads are one import. Each set of colliding overloads is
/// named by the constant-expansion convention; anything a rename makes
/// collide again is numbered.
pub(crate) fn resolve_conflicts(overloads: &mut Vec<Overload>, diagnostics: &mut Vec<String>) {
    let mut seen: Vec<Overload> = Vec::new();
    for o in std::mem::take(overloads) {
        if !seen.iter().any(|s| same_overload(&s.member, &o.member)) {
            seen.push(o);
        }
    }
    // TypeScript resolves a call to its first matching overload, so a later
    // one making the same call, differing only in its result, is
    // unreachable: an omitted trailing options object, say.
    let mut reachable: Vec<Overload> = Vec::new();
    for o in seen {
        if !reachable.iter().any(|r| same_call(r, &o)) {
            reachable.push(o);
        }
    }
    *overloads = reachable;
    let keys: Vec<String> = overloads.iter().map(|o| local_key(&o.member)).collect();
    let mut done = vec![false; overloads.len()];
    for i in 0..overloads.len() {
        if done[i] {
            continue;
        }
        let group: Vec<usize> = (i..overloads.len())
            .filter(|&j| keys[j] == keys[i])
            .collect();
        for &j in &group {
            done[j] = true;
        }
        if group.len() > 1 {
            rename_group(overloads, &group);
        }
    }
    let mut taken: Vec<String> = Vec::new();
    for o in overloads.iter_mut() {
        let key = local_key(&o.member);
        if taken.contains(&key) {
            let base = base_name(&o.member);
            let to = names::unique(&base, |n| {
                let mut probe = o.member.clone();
                rename_member(&mut probe, n);
                taken.contains(&local_key(&probe))
            });
            diagnostics.push(format!(
                "overloads of `{base}` collide; one is renamed `{to}`"
            ));
            rename_member(&mut o.member, &to);
        }
        taken.push(local_key(&o.member));
    }
}

/// Overloads making the same JS call: one key, one argument template and
/// the same tags.
fn same_call(a: &Overload, b: &Overload) -> bool {
    let args = |m: &abi::Member| {
        m.meta
            .attrs
            .js
            .iter()
            .filter(|e| matches!(e, abi::JsEntry::Args(_)))
            .cloned()
            .collect::<Vec<_>>()
    };
    let tags = |o: &Overload| {
        o.slots
            .iter()
            .map(|s| match s {
                Slot::Param { tag, .. } => tag.clone(),
                Slot::Const { .. } => None,
            })
            .collect::<Vec<_>>()
    };
    let symbol = |m: &abi::Member| {
        m.meta
            .attrs
            .js
            .iter()
            .find(|e| matches!(e, abi::JsEntry::Symbol(_)))
            .cloned()
    };
    local_key(&a.member) == local_key(&b.member)
        && js_name(&a.member) == js_name(&b.member)
        && symbol(&a.member) == symbol(&b.member)
        && args(&a.member) == args(&b.member)
        && tags(a) == tags(b)
}

/// `t` with its type arguments at `args` left open, as `any`.
fn open_args(t: &TypeRef, args: &[usize]) -> TypeRef {
    let (inner, empties) = match t.split_empties() {
        Some((inner, n)) => (inner, Some(n)),
        None => (t.clone(), None),
    };
    let inner = match inner {
        TypeRef::Reference {
            segments,
            generic_args,
        } => TypeRef::Reference {
            segments,
            generic_args: generic_args
                .into_iter()
                .enumerate()
                .map(|(i, a)| match args.contains(&i) {
                    true => TypeRef::Any,
                    false => a,
                })
                .collect(),
        },
        other => other,
    };
    match empties {
        Some(n) => inner.with_empties(n),
        None => inner,
    }
}

/// The string literals a parameter type passes as type arguments, which
/// tell otherwise-equal overloads apart.
fn type_arg_tag(t: &TypeRef) -> Option<String> {
    let t = t.split_empties().map_or_else(|| t.clone(), |(t, _)| t);
    let TypeRef::Reference { generic_args, .. } = &t else {
        return None;
    };
    let lits: Vec<&str> = generic_args
        .iter()
        .filter_map(|a| match a {
            TypeRef::StringLiteral(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    (!lits.is_empty()).then(|| lits.join("-"))
}

/// Overloads that are the same import: equal but for the doc.
fn same_overload(a: &abi::Member, b: &abi::Member) -> bool {
    let strip = |m: &abi::Member| {
        let mut m = m.clone();
        m.meta.doc = None;
        m
    };
    strip(a) == strip(b)
}

/// The properties of an interface that tell its values from another
/// object's: each required one typed by string, boolean or integer
/// literals, with those literals, where they make few alternatives.
fn literal_props(i: &InterfaceDecl) -> Vec<(String, Vec<abi::Literal>)> {
    let literal = |t: &TypeRef| match t {
        TypeRef::StringLiteral(s) => Some(abi::Literal::Str(s.clone())),
        TypeRef::BooleanLiteral(b) => Some(abi::Literal::Bool(*b)),
        TypeRef::NumberLiteral(n) if n.fract() == 0.0 && n.abs() < 9e15 => {
            Some(abi::Literal::Int(*n as i64))
        }
        _ => None,
    };
    let mut props: Vec<(String, Vec<abi::Literal>)> = i
        .members
        .iter()
        .filter_map(|m| match m {
            Member::Getter(g) if !g.optional && ts_gen_abi::text::is_ident(&g.js_name) => {
                let literals: Option<Vec<abi::Literal>> = match &g.type_ref {
                    TypeRef::Union(u) => u.members().iter().map(literal).collect(),
                    t => literal(t).map(|l| vec![l]),
                };
                Some((g.js_name.clone(), literals?))
            }
            _ => None,
        })
        .collect();
    // More alternatives than these are no test to write out.
    if props.iter().map(|(_, ls)| ls.len()).product::<usize>() > 4 {
        props.retain(|(_, ls)| ls.len() == 1);
    }
    // An interface of constants isn't told apart by all of them.
    props.truncate(4);
    props
}

/// The class an error arm constructs.
struct Constructed {
    class: abi::Path,
    /// Its declaration, where the source has one.
    decl: Option<TypeId>,
    /// What the first alternative of the arm's test reads past the class.
    props: Vec<(String, abi::Literal)>,
}

/// The `args` that construct `class` with the message and each of `props`
/// one of its constructors takes by name. `None` where no constructor
/// takes the message and one of them, or one takes what neither gives.
fn constructor_args(class: &ClassDecl, props: &[(String, abi::Literal)]) -> Option<abi::JsEntry> {
    class.members.iter().find_map(|m| {
        let Member::Constructor(ctor) = m else {
            return None;
        };
        let mut args = Vec::new();
        let (mut message, mut read) = (false, false);
        for p in &ctor.params {
            let name = p.js_name.as_deref().unwrap_or(&p.name);
            match props.iter().find(|(k, _)| k == name) {
                _ if p.variadic => return None,
                _ if name == "message" && !message => {
                    message = true;
                    args.push(abi::Telem::Param(abi::PAYLOAD.into()));
                }
                Some((_, l)) => {
                    read = true;
                    args.push(abi::Telem::Lit(l.clone()));
                }
                None if p.optional => args.push(abi::Telem::Undefined),
                None => return None,
            }
        }
        while args.last() == Some(&abi::Telem::Undefined) {
            args.pop();
        }
        (message && read).then_some(abi::JsEntry::Args(args))
    })
}

/// The error classes every JS host has, declared or not.
const STANDARD_ERRORS: &[&str] = &[
    "Error",
    "AggregateError",
    "EvalError",
    "RangeError",
    "ReferenceError",
    "SyntaxError",
    "TypeError",
    "URIError",
];
