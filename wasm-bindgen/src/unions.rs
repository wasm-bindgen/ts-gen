//! The arms of an enum: those a parameter of it binds one by one, the
//! variants its Rust enum tells apart, and the type arms share.
//!
//! A read tells an enum's arms apart at runtime, so its Rust enum has a
//! variant for each arm a read can tell: a literal as a unit variant, any
//! other type as a tuple variant of its return lowering, shapes last and
//! several as the one `Object`.

use std::collections::{HashMap, HashSet};

use proc_macro2::{TokenStream, TokenTree};
use quote::quote;
use ts_gen_abi::enums::FlatArm;
use ts_gen_abi::instance::{self, Alt, Head};
use ts_gen_abi::ir::{
    Bound, ClassKind, Decl, Holds, Ir, JsEntries, Literal, Path, PropKind, Scalar, Type, TypeParam,
    TypeRef,
};
use ts_gen_abi::naming as shared;
use ts_gen_abi::resolve::{Context, Location, TypeDecl};
use ts_gen_abi::text::print_type;

use crate::names::{ident, At};
use crate::naming::to_pascal_case;
use crate::overloads::{Arm, Given};
use crate::types::{Pos, Unbound};
use crate::Gen;

/// The enums the output declares for no declaration of the IR's: a
/// `buffer`'s two classes, where one is read, and each enum of a lib
/// that no crate declares, where one is named.
#[derive(Clone, Default)]
pub(crate) struct Table {
    /// The type names taken at the top level.
    taken: HashSet<String>,
    /// Its name and its item at the end of the output, once it is read.
    buffer: Option<(String, TokenStream)>,
    /// Each lib enum named, with its lib and its name at the top level.
    pub(crate) libs: Vec<(Location, usize, String)>,
}

/// One variant of an enum.
pub(crate) struct Variant {
    pub name: String,
    /// The arm: a literal, or the type its payload holds.
    pub ty: Type,
    pub payload: Option<TokenStream>,
    /// The test of its own the arm is told by ([`Gen::arm_test`]).
    pub test: Option<TokenStream>,
}

/// An arm of an enum as its variant is declared from: its type, and the
/// test of its own it is told by.
pub(crate) type Tested = (Type, Option<TokenStream>);

/// A variant before it is named: its arm, its payload and its test.
type Kept = (Type, Option<TokenStream>, Option<TokenStream>);

/// The variants the arms of an enum make.
pub(crate) struct Arms {
    pub variants: Vec<Variant>,
    pub fallback: bool,
    /// The shapes that share its `Object` arm, as the IR spells each.
    pub merged: Vec<String>,
    /// The Rust type of each of those shapes.
    pub shapes: Vec<TokenStream>,
    /// Each payload whose arms don't all have the test one of them has,
    /// as the IR spells it.
    pub untold: Vec<String>,
}

impl Table {
    /// `name`, numbered where it is taken.
    fn declare(&mut self, name: &str) -> String {
        let mut out = name.to_string();
        let mut n = 2;
        while !self.taken.insert(out.clone()) {
            out = format!("{name}{n}");
            n += 1;
        }
        out
    }
}

/// The global `name`, from any context.
fn global(name: &str) -> Type {
    Type::Named(TypeRef {
        path: Path::rooted([name]),
        args: Vec::new(),
    })
}

/// `t` under the empties it admits: `undefined`, `null` or both.
pub(crate) fn under_empties(mut t: Type, undefined: bool, null: bool) -> Type {
    for (admits, null) in [(undefined, false), (null, true)] {
        if admits {
            t = Type::Nullable(Box::new(t), null);
        }
    }
    t
}

/// `name` as the identifier a test in JS spells a class or a property
/// by, where it is one in Rust too.
fn js_ident(name: &str) -> Option<proc_macro2::Ident> {
    let mut chars = name.chars();
    let first = chars.next()?;
    let plain = (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name != "_";
    plain.then(|| proc_macro2::Ident::new(name, proc_macro2::Span::call_site()))
}

/// Whether `is_type_of` takes `name` as the first of a class's path:
/// `move` starts a closure there, and a JS keyword that is no value
/// names no class (`default` is a module's).
fn js_class_head(name: &str) -> bool {
    const NO_VALUE: &[&str] = &[
        "arguments",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "debugger",
        "delete",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "finally",
        "for",
        "function",
        "if",
        "implements",
        "in",
        "instanceof",
        "interface",
        "let",
        "null",
        "package",
        "private",
        "protected",
        "public",
        "return",
        "static",
        "switch",
        "throw",
        "try",
        "typeof",
        "var",
        "void",
        "while",
        "with",
        "yield",
    ];
    name != "move" && !NO_VALUE.contains(&name)
}

/// The literal a test in JS holds a property `===` to.
fn test_literal(l: &Literal) -> TokenStream {
    let signed = |negative: bool, n: proc_macro2::Literal| match negative {
        true => quote! { -#n },
        false => quote! { #n },
    };
    match l {
        Literal::Str(s) => quote! { #s },
        Literal::Int(n) => signed(
            *n < 0,
            proc_macro2::Literal::u64_unsuffixed(n.unsigned_abs()),
        ),
        Literal::Float(n) => signed(
            n.0.is_sign_negative(),
            proc_macro2::Literal::f64_unsuffixed(n.0.abs()),
        ),
        Literal::Bool(b) => quote! { #b },
        Literal::Null => quote! { null },
    }
}

/// The kinds of value a property is tested for, each by the word
/// `is_type_of` names it by ([`KIND_WORDS`]).
const KINDS: &[(PropKind<Head>, &str)] = &[
    (PropKind::Str, "string"),
    (PropKind::Number, "number"),
    (PropKind::Bool, "boolean"),
    (PropKind::BigInt, "bigint"),
    (PropKind::Array, "array"),
];

/// What `is_type_of` takes for no class where it stands alone as a
/// property's kind: the kinds, and the rest of what `typeof` tells.
const KIND_WORDS: &[&str] = &[
    "string",
    "number",
    "boolean",
    "bigint",
    "array",
    "object",
    "function",
    "symbol",
    "undefined",
];

/// `t` with each path as its names alone: what a warning spells,
/// however the type was reached.
fn by_name(t: &Type) -> Type {
    t.map_named(&|r| {
        let path = Path::new(r.path.segments.iter().cloned());
        let args = r.args.iter().map(by_name).collect();
        Some(Type::Named(TypeRef { path, args }))
    })
}

impl<'a> Gen<'a> {
    /// The arms of a parameter of type `t`: one per arm of its
    /// enum, as [`Gen::arm_union`] gives them, and the one any other
    /// type is. A string literal is a constant the binding passes. An arm
    /// that is an enum with a value arm is itself, beside an arm per arm
    /// of it, one level down: before them, as a held enum is.
    pub(crate) fn union_arms(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Vec<Arm>, Unbound> {
        self.arms_of_union(t, true, cx, at)
    }

    fn arms_of_union(
        &self,
        t: &Type,
        nests: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Vec<Arm>, Unbound> {
        let given = match t {
            Type::Union(arms) => arms.clone(),
            t => {
                let (bare, ..) = self.symbols.empties(t, cx);
                vec![self.symbols.absolute(&bare, cx, &HashMap::new())]
            }
        };
        let mut arms: Vec<Arm> = Vec::new();
        for ty in normal(given) {
            if let Some(buffer) = self.buffer_arms(&ty, cx, at) {
                arms.extend(buffer?);
                continue;
            }
            let nested = self
                .arm_union(&ty, cx)
                .filter(|_| nests && self.valued(&ty, cx));
            if let Some(nested) = nested {
                let whole = self.arm(&ty, self.ty(&ty, cx, at, Pos::Arg)?, cx);
                let each = self.arms_of_union(&nested, false, cx, at)?;
                arms.extend([whole].into_iter().chain(each));
                continue;
            }
            let arm = match &ty {
                Type::Lit(l) => Arm {
                    ty: ty.clone(),
                    word: String::new(),
                    given: Given::Const(l.clone()),
                    literal: true,
                    held: false,
                },
                _ => self.arm(&ty, self.ty(&ty, cx, at, Pos::Arg)?, cx),
            };
            arms.push(arm);
        }
        Ok(arms)
    }

    /// Whether `t` is a shape: an interface the output declares that has
    /// no runtime class and no test of its own ([`Gen::type_test`]), so
    /// any object is one.
    pub(crate) fn is_shape(&self, t: &Type, cx: &Context<'_>) -> bool {
        self.declared_interface(t, cx)
            .is_some_and(|loc| self.type_test(&loc).is_none())
    }

    /// Where the interface `t` names in `cx` is, for one the output
    /// declares.
    fn declared_interface(&self, t: &Type, cx: &Context<'_>) -> Option<Location> {
        let Type::Named(r) = t else { return None };
        let lib = self.symbols.lib_of(&r.path, cx).is_some();
        match self.symbols.resolve_decl(&r.path, cx)? {
            (loc, TypeDecl::Class(c)) => {
                let declared =
                    c.kind == ClassKind::Interface && !lib && !self.stands_for_external(c, &loc);
                declared.then_some(loc)
            }
            _ => None,
        }
    }

    /// The `instance` of the class or interface at `loc` as `is_type_of`
    /// takes a test in JS: alternatives joined by `|`, each a JS class, properties
    /// in brackets, or both. `None` when it has no `instance`, or one that
    /// names a class its `extern` block can't: a class of another module,
    /// a name that is no identifier in Rust, or one the macro reads as
    /// no class ([`js_class_head`]).
    pub(crate) fn type_test(&self, loc: &Location) -> Option<TokenStream> {
        let alts = instance::of_type(&self.symbols, &loc.absolute(), &Context::default())?;
        self.test(&alts, loc.module.as_deref())
    }

    /// The test of its own the arm `a` of an enum is told by, as the
    /// `is_type_of` of its variant, which is read unchecked as the arm's
    /// type once the test passes: `None` for an arm with none, one that
    /// holds no class or interface, and a test that can't be written.
    /// A variant's classes are globals, as an enum is of no module.
    ///
    /// A test that isn't written is warned of: the arm is then read by
    /// its type's test, which may take what the IR's test leaves to a
    /// later arm.
    pub(crate) fn arm_test(&self, a: &FlatArm<'_>) -> Option<TokenStream> {
        let test = a.arm.meta.attrs.js.instance()?;
        let cx = a.context();
        let alts = instance::alts(&self.symbols, test, &cx)?;
        let class = |t: &Type| match self.symbols.head(t, &cx) {
            Type::Named(r) => matches!(
                self.symbols.resolve_decl(&r.path, &cx),
                Some((_, TypeDecl::Class(_)))
            ),
            _ => false,
        };
        let held = matches!(a.arm.payload.as_slice(), [t] if class(t));
        let stated = held.then(|| self.test(&alts, None)).flatten();
        if stated.is_none() {
            let moduled = |h: &Head| matches!(h, Head::Class(of, _) if of.module.is_some());
            let names = |alt: &Alt| {
                let kinds = alt.props.iter().filter_map(|(_, holds)| match holds {
                    Holds::Kind(PropKind::Class(of)) => Some(of),
                    _ => None,
                });
                alt.head.iter().chain(kinds).any(moduled)
            };
            let why = match (held, alts.iter().any(names)) {
                (false, _) => "as it holds no class or interface",
                (true, true) => {
                    "which names a class of a module where a variant's classes are globals"
                }
                (true, false) => "which names a class `is_type_of` can't",
            };
            self.warn(format!(
                "`{}`: its arm `{}` is read by its type's test, not by `{}`, {why}",
                a.owner,
                a.arm.name,
                instance::spell(&alts)
            ));
        }
        stated
    }

    /// `alts` as `is_type_of` takes a test in JS, where each class is
    /// found in `module`, or else is a global.
    fn test(&self, alts: &[Alt], module: Option<&str>) -> Option<TokenStream> {
        let lone = alts.len() == 1;
        // A class as its JS path, for one the test can name.
        let class = |head: &Head| {
            let path = match head {
                Head::Class(of, lib) if of.module.as_deref() == module => self.js_path_of(of, *lib),
                Head::Global(p) | Head::Interface(p) if module.is_none() => p.segments.clone(),
                _ => return None,
            };
            if path.first().is_some_and(|s| !js_class_head(s)) {
                return None;
            }
            path.iter().map(|s| js_ident(s)).collect::<Option<Vec<_>>>()
        };
        let alts = alts.iter().map(|a| {
            let head = match &a.head {
                Some(head) => Some(class(head)?),
                None => None,
            };
            let props = a.props.iter().map(|(name, holds)| {
                // `true` and `false` are literals wherever they're
                // written, so they are names only quoted.
                let name = match js_ident(name) {
                    Some(id) if name != "true" && name != "false" => quote! { #id },
                    _ => quote! { #name },
                };
                Some(match holds {
                    Holds::There => name,
                    Holds::Lit(is) => {
                        let is = test_literal(is);
                        quote! { #name = #is }
                    }
                    Holds::Kind(PropKind::Class(of)) => {
                        let of = class(of)?;
                        let first = of.first()?.to_string();
                        // A literal's word starts no class there, and
                        // one that alone is a kind's is written as the
                        // global it names.
                        let word = of.len() == 1 && KIND_WORDS.contains(&&*first);
                        match (first.as_str(), word, module) {
                            ("true" | "false", ..) | (_, true, Some(_)) => return None,
                            (_, true, None) => quote! { #name: globalThis.#(#of).* },
                            _ => quote! { #name: #(#of).* },
                        }
                    }
                    Holds::Kind(kind) => {
                        let (_, word) = KINDS.iter().find(|(k, _)| k == kind)?;
                        let word = proc_macro2::Ident::new(word, proc_macro2::Span::call_site());
                        quote! { #name: #word }
                    }
                })
            });
            let props = props.collect::<Option<Vec<_>>>()?;
            // A path alone is a Rust function to `is_type_of`.
            Some(match head {
                Some(c) if a.props.is_empty() && !lone => quote! { #(#c).* },
                Some(c) => quote! { #(#c).* [#(#props),*] },
                None => quote! { [#(#props),*] },
            })
        });
        let alts = alts.collect::<Option<Vec<_>>>()?;
        Some(quote! { #(#alts)|* })
    }

    /// The variants the arms `arms` of an enum make, each payload as
    /// `at` names it.
    ///
    /// Arms of one payload are one variant, which is told by a test of
    /// its own where each of them is told by that test: a variant reads
    /// what passes its test alone, so the test of one arm would lose the
    /// values of another.
    pub(crate) fn declared_arms(&self, arms: &[Tested], at: &At<'_>) -> Result<Arms, Unbound> {
        let cx = Context::default();
        let mut kept: Vec<Kept> = Vec::new();
        let mut shapes: Vec<Kept> = Vec::new();
        let mut payloads: Vec<String> = Vec::new();
        let mut catch_all = false;
        // A `buffer` is one of two classes.
        let classes = |(a, test): &Tested| match a {
            Type::Buffer => vec![
                (global("ArrayBuffer"), None),
                (global("ArrayBufferView"), None),
            ],
            a => vec![(a.clone(), test.clone())],
        };
        // Each arm, its payload and that as text, and its test.
        let mut read: Vec<(Type, Option<TokenStream>, String, Option<TokenStream>)> = Vec::new();
        for (a, test) in arms.iter().flat_map(classes) {
            let payload = match a {
                Type::Lit(_) => None,
                _ => Some(self.ty(&a, &cx, at, Pos::Ret)?),
            };
            let text = payload.as_ref().map(|p| p.to_string()).unwrap_or_default();
            read.push((a, payload, text, test));
        }
        let told = |payload: &str| -> Option<TokenStream> {
            let mut tests = read
                .iter()
                .filter(|(_, _, text, _)| text == payload)
                .map(|(.., test)| test.as_ref());
            let first = tests.next()??;
            let same =
                |t: Option<&TokenStream>| t.is_some_and(|t| t.to_string() == first.to_string());
            tests.all(same).then(|| first.clone())
        };
        let mut untold: Vec<String> = Vec::new();
        for (a, payload, text, own) in &read {
            let Some(payload) = payload else {
                kept.push((a.clone(), None, None));
                continue;
            };
            let test = told(text);
            let spelled = print_type(&by_name(a));
            if own.is_some() && test.is_none() && !untold.contains(&spelled) {
                untold.push(spelled);
            }
            let arm = (a.clone(), Some(payload.clone()), test.clone());
            if self.is_unresolved(payload) {
                catch_all = true;
            } else if payloads.contains(text) {
                continue;
            } else if test.is_none()
                && (text == "Object" || text.starts_with("Object <") || self.is_shape(a, &cx))
            {
                payloads.push(text.clone());
                shapes.push(arm);
            } else {
                payloads.push(text.clone());
                kept.push(arm);
            }
        }
        // Shapes can't be told apart, so several are the one `Object`.
        let merged = shapes.len() > 1;
        let spelled_shape = |(a, ..): &Kept| print_type(&by_name(a));
        let sharing: Vec<String> = match merged {
            true => shapes.iter().map(spelled_shape).collect(),
            false => Vec::new(),
        };
        let sharing_types: Vec<TokenStream> = match merged {
            true => shapes.iter().filter_map(|(_, p, _)| p.clone()).collect(),
            false => Vec::new(),
        };
        let shape = match merged {
            true => Some((global("Object"), Some(quote! { Object }), None)),
            false => shapes.pop(),
        };
        let fallback = shape.is_some() && !catch_all;
        kept.extend(shape);
        if catch_all {
            kept.push((Type::Any, Some(quote! { JsValue }), None));
        }
        Ok(Arms {
            variants: variants(kept, &|e| self.ty(e, &cx, at, Pos::Elem).ok()),
            fallback,
            merged: sharing,
            shapes: sharing_types,
            untold,
        })
    }

    /// The item of the enum `arms` under the name `id`.
    pub(crate) fn enum_item(&self, id: &syn::Ident, arms: &Arms) -> TokenStream {
        let variants = arms.variants.iter().map(|v| {
            let name = ident(&v.name);
            match (&v.ty, &v.payload) {
                (_, Some(payload)) => match &v.test {
                    Some(test) => quote! { #[wasm_bindgen(is_type_of = #test)] #name(#payload) },
                    None => quote! { #name(#payload) },
                },
                (Type::Lit(l), _) => match crate::enums::literal_value(l) {
                    Some(value) => quote! { #name = #value },
                    None => quote! { #name },
                },
                _ => quote! { #name },
            }
        });
        let mut attrs = vec![quote! { private }];
        attrs.extend(arms.fallback.then(|| quote! { fallback }));
        quote! {
            #[wasm_bindgen(#(#attrs),*)]
            #[derive(Clone, Debug)]
            pub enum #id {
                #(#variants),*
            }
        }
    }

    /// Says that the shapes of `arms`, the variants of the enum `name`,
    /// share its `Object` arm, and that arms of one payload aren't told
    /// by the test one of them has.
    pub(crate) fn warn_merged(&self, name: &str, arms: &Arms) {
        if !arms.merged.is_empty() {
            self.warn(format!(
                "`{}` in one enum can't be told apart at runtime; they share one `Object` arm of `{name}`",
                arms.merged.join("`, `"),
            ));
        }
        for payload in &arms.untold {
            self.warn(format!(
                "`{name}`: its arms of `{payload}` are one variant, read by its type's test, as they don't all have the one test"
            ));
        }
    }

    /// Takes the name of each type the output declares among `items` and
    /// the containers inside them, which the enum of a `buffer` isn't
    /// named.
    pub(crate) fn take_names(&self, items: &'a [Decl], at: &At<'a>) {
        for d in items {
            match d {
                Decl::Class(_) | Decl::Enum(_) | Decl::Alias(_) => {
                    let loc = at.loc(d.name().unwrap_or_default());
                    if self.surface.ty(&loc).is_some() {
                        let name = self.type_ident(&loc).to_string();
                        self.unions.borrow_mut().taken.insert(name);
                    }
                }
                Decl::Namespace(n) => self.take_names(&n.items, &at.inside(&n.name)),
                Decl::Module(m) => {
                    let inner = At {
                        module: Some(&m.spec),
                        ns: Vec::new(),
                    };
                    self.take_names(&m.items, &inner)
                }
                Decl::Member(_) => {}
            }
        }
    }

    /// The enum of the two classes a `buffer` is, declared at the end of
    /// the output where one is first read, and named bare, which every
    /// module's glob import of its parent brings in.
    pub(crate) fn buffer_enum(&self) -> Result<TokenStream, Unbound> {
        if let Some((name, _)) = &self.unions.borrow().buffer {
            let id = ident(name);
            return Ok(quote! { #id });
        }
        let arms = self.declared_arms(&[(Type::Buffer, None)], &At::default())?;
        let mut table = self.unions.borrow_mut();
        let name = table.declare(&shared::arm_name(&Type::Buffer));
        let id = ident(&name);
        table.buffer = Some((name, self.enum_item(&id, &arms)));
        Ok(quote! { #id })
    }

    /// The name of the enum at `loc` of the lib `lib`, which no crate
    /// declares: the output declares it at the end, under its own name,
    /// and names it bare as [`Gen::buffer_enum`] is.
    pub(crate) fn lib_enum(&self, loc: &Location, lib: usize) -> TokenStream {
        let mut table = self.unions.borrow_mut();
        let named = |(at, of, _): &&(Location, usize, String)| at == loc && *of == lib;
        let name = match table.libs.iter().find(named) {
            Some((.., name)) => name.clone(),
            None => {
                let name = table.declare(loc.path.last().map_or("", String::as_str));
                table.libs.push((loc.clone(), lib, name.clone()));
                name
            }
        };
        let id = ident(&name);
        quote! { #id }
    }

    /// The enum declared at the end of the output.
    pub(crate) fn union_enums(&self) -> TokenStream {
        let table = self.unions.borrow();
        let item = table.buffer.as_ref().map(|(_, item)| item);
        quote! { #item }
    }

    /// The enums the program can hold a value of: one something reads,
    /// as a result, a getter or a callback's argument, one an export
    /// takes, one in an element or a type argument, a class's parameter,
    /// parent or row, and an arm of one it holds. A parameter of an
    /// import that binds each arm holds only its arms' enums, as the
    /// caller gives the arm.
    pub(crate) fn held_enums(&self, ir: &'a Ir, libs: &[&'a Ir]) -> HashSet<Location> {
        let keys = ts_gen_abi::key::Keys::with_libs(ir, libs);
        let mut walk = Held {
            symbols: &self.symbols,
            found: Vec::new(),
            aliases: HashSet::new(),
        };
        self.held_in(&ir.items, &At::default(), &mut walk);
        for k in keys.members() {
            walk.tparams(&k.member.tparams, &k.cx);
            walk.ty(&k.member.result, &k.cx);
            let import = matches!(k.role, ts_gen_abi::key::Role::Import(_));
            for p in &k.member.params {
                let each = self.valued(&p.ty, &k.cx) || self.lone_literal(&p.ty, &k.cx).is_some();
                match import && each {
                    true => {
                        let arms = self.arms_given(&p.ty, &k.cx);
                        arms.iter().for_each(|a| walk.ty(a, &Context::default()));
                    }
                    false => walk.ty(&p.ty, &k.cx),
                }
            }
        }
        let mut held = HashSet::new();
        while let Some((loc, t)) = walk.found.pop() {
            if held.insert(loc) {
                let arms = self.arms_given(&t, &Context::default());
                arms.iter().for_each(|a| walk.ty(a, &Context::default()));
            }
        }
        held
    }

    /// The payload arms of the enum `t` names, absolute.
    fn arms_given(&self, t: &Type, cx: &Context<'_>) -> Vec<Type> {
        let symbols = &self.symbols;
        let arms = ts_gen_abi::union::with_flat(symbols, t, cx, |flat| {
            ts_gen_abi::union::payloads(symbols, flat)
        });
        arms.flatten().unwrap_or_default()
    }

    /// [`Gen::held_enums`] of the classes of `items`: their parameters,
    /// parents and rows.
    fn held_in(&self, items: &'a [Decl], at: &At<'a>, walk: &mut Held<'_, 'a>) {
        for d in items {
            match d {
                Decl::Class(c) => {
                    let cx = at.cx().with_class(c);
                    walk.tparams(&c.tparams, &cx);
                    for r in &c.extends {
                        walk.ty(&Type::Named(r.clone()), &cx);
                    }
                    for (_, t) in c.assoc.iter().flat_map(|a| &a.rows) {
                        walk.ty(t, &cx);
                    }
                }
                Decl::Namespace(n) => self.held_in(&n.items, &at.inside(&n.name), walk),
                Decl::Module(m) => {
                    let at = At {
                        module: Some(&m.spec),
                        ns: Vec::new(),
                    };
                    self.held_in(&m.items, &at, walk);
                }
                Decl::Enum(_) | Decl::Alias(_) | Decl::Member(_) => {}
            }
        }
    }

    /// Whether a parameter of the enum `t`, which binds each arm, is also
    /// taken whole: where the program can hold one
    /// ([`Gen::held_enums`]), and where a lib declares it, since a
    /// program over the lib can read one the lib's own members never do.
    /// Every literal arm is a constant or a value of its primitive, so
    /// none lacks a binding of its own.
    pub(crate) fn takes_whole(&self, t: &Type, cx: &Context<'_>) -> bool {
        let (inner, ..) = self.symbols.empties(t, cx);
        let Type::Named(r) = self.symbols.head(&inner, cx) else {
            return false;
        };
        let Some((loc, TypeDecl::Enum(_))) = self.symbols.resolve_decl(&r.path, cx) else {
            return false;
        };
        self.lib || self.symbols.lib_of(&r.path, cx).is_some() || self.held.contains(&loc)
    }
}

/// The enums a walk of types finds, each with its type, absolute.
struct Held<'s, 'a> {
    symbols: &'s ts_gen_abi::resolve::Symbols<'a>,
    found: Vec<(Location, Type)>,
    /// The aliases walked, so one that reaches itself ends.
    aliases: HashSet<Location>,
}

impl Held<'_, '_> {
    /// Every enum `t`, written in `cx`, names, through its aliases.
    fn ty(&mut self, t: &Type, cx: &Context<'_>) {
        let mut named = Vec::new();
        t.walk(&mut |t| {
            if let Type::Named(_) = t {
                named.push(t.clone());
            }
        });
        for t in named {
            let Type::Named(r) = &t else { continue };
            match self.symbols.resolve_decl(&r.path, cx) {
                Some((loc, TypeDecl::Enum(_))) => {
                    let t = self.symbols.absolute(&t, cx, &HashMap::new());
                    self.found.push((loc, t));
                }
                Some((loc, TypeDecl::Alias(_))) if self.aliases.insert(loc.clone()) => {
                    let head = self.symbols.head(&t, cx);
                    self.ty(&head, cx);
                }
                _ => {}
            }
        }
    }

    fn tparams(&mut self, ps: &[TypeParam], cx: &Context<'_>) {
        for p in ps {
            let bound = match &p.bound {
                Some(Bound::In(rows)) => rows.iter().collect(),
                Some(Bound::Subtype(t)) => vec![t],
                _ => Vec::new(),
            };
            for t in bound.into_iter().chain(&p.default) {
                self.ty(t, cx);
            }
        }
    }
}

/// The variants of the arms `kept`, each named for its literal or its
/// payload, a name used twice numbered. `held` is the type of a list's
/// element.
fn variants(kept: Vec<Kept>, held: &dyn Fn(&Type) -> Option<TokenStream>) -> Vec<Variant> {
    let mut used = HashSet::new();
    let mut out = Vec::new();
    for (ty, payload, test) in kept {
        let base = match (&ty, &payload) {
            (Type::Lit(_), _) => shared::arm_name(&ty),
            // A record is named as written, where it reads as the
            // `Object` of its values, and a list by the name of its
            // elements, whatever they read as.
            (Type::Named(r), Some(p))
                if r.path
                    .segments
                    .last()
                    .is_some_and(|n| n.ends_with("Record"))
                    && p.to_string().starts_with("Object") =>
            {
                shared::arm_name(&ty)
            }
            // A typed array is named for its class.
            (Type::Vec(e) | Type::View { elem: e, .. }, Some(p)) => match &**e {
                Type::Scalar(s) => s
                    .typed_array()
                    .map_or_else(|| payload_name(p), str::to_string),
                _ => payload_name(p),
            },
            (Type::Array(e) | Type::ArrBox(e), Some(p)) => match element_name(e, held) {
                Some(name) => format!("VecOf{name}"),
                None => payload_name(p),
            },
            (Type::Tuple(_) | Type::TupleBox(_), Some(_)) => "Tuple".to_string(),
            (_, Some(payload)) => payload_name(payload),
            _ => "JsValue".to_string(),
        };
        let mut name = base.clone();
        let mut n = 2;
        while !used.insert(name.clone()) {
            name = format!("{base}{n}");
            n += 1;
        }
        out.push(Variant {
            name,
            ty,
            payload,
            test,
        });
    }
    out
}

/// `arms`, each type once: a number literal beside another kind of arm a
/// number, and a boolean literal a boolean.
fn normal(arms: Vec<Type>) -> Vec<Type> {
    let ints = arms.iter().all(|a| matches!(a, Type::Lit(Literal::Int(_))));
    let lone = arms.len() == 1;
    let mut out: Vec<Type> = Vec::new();
    for a in arms {
        let a = match a {
            Type::Lit(Literal::Int(_)) if !ints => Type::Scalar(Scalar::F64),
            // A literal alone is the constant of an enum of it.
            Type::Lit(Literal::Float(_)) if !lone => Type::Scalar(Scalar::F64),
            Type::Lit(Literal::Bool(_)) if !lone => Type::Scalar(Scalar::Bool),
            Type::StrBox => Type::Str,
            a => a,
        };
        if !out.contains(&a) {
            out.push(a);
        }
    }
    out
}

/// What names a list of `e` in its variant, where its type does: a
/// declaration, a tuple, a union or an element that can be empty, or a
/// list, which is named for what it holds: as `held` types it, where
/// that is none of these.
fn element_name(e: &Type, held: &dyn Fn(&Type) -> Option<TokenStream>) -> Option<String> {
    match e {
        Type::Array(e) | Type::ArrBox(e) => {
            let of = element_name(e, held).or_else(|| Some(payload_name(&held(e)?)))?;
            Some(format!("VecOf{of}"))
        }
        Type::Tuple(_) | Type::TupleBox(_) => Some("Tuple".into()),
        Type::Named(_) => Some(shared::arm_name(e)),
        Type::Str | Type::StrBox => Some("String".into()),
        // An element that is one of several is any value by name.
        Type::Union(_) | Type::Nullable(..) | Type::Buffer => Some("JsValue".into()),
        _ => None,
    }
}

/// The name of a tuple variant: its payload's Rust type, a list as
/// `VecOf` its element and a safe integer as `Safe` its integer.
fn payload_name(payload: &TokenStream) -> String {
    let mut head = String::new();
    let mut tokens = payload.clone().into_iter();
    for t in tokens.by_ref() {
        match t {
            TokenTree::Ident(id) => head = id.to_string(),
            TokenTree::Punct(p) if p.as_char() == '<' => break,
            _ => {}
        }
    }
    let rest: TokenStream = tokens.collect();
    match head.as_str() {
        "Vec" => format!("VecOf{}", payload_name(&rest)),
        // Two widths are two arms.
        "SafeInteger" => format!("Safe{}", payload_name(&rest)),
        _ if head.starts_with(char::is_lowercase) => {
            let (first, tail) = head.split_at(1);
            format!("{}{tail}", first.to_uppercase())
        }
        _ => to_pascal_case(&head),
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, warnings, GenerateOptions};

    fn has(out: &str, item: &str) {
        assert!(out.contains(item), "no `{item}` in:\n{out}");
    }

    fn check(ir: &str, options: &GenerateOptions, items: &[&str]) {
        let out = rust(ir, options);
        items.iter().for_each(|item| has(&out, item));
    }

    fn all(out: &str, items: &[&str]) {
        items.iter().for_each(|item| has(out, item));
    }

    fn mono() -> GenerateOptions {
        GenerateOptions::new()
            .experimental_generic_mono(true)
            .fallible(true)
    }

    #[test]
    fn an_enum_of_payloads_is_an_enum_of_their_rust_types_a_read_is() {
        let out = rust(
            "ir 1;\nclass Leaf {}\nenum Body { Text(str); Leaf(Leaf); }\nenum Size { @js(\"auto\") Auto; Number(f64); }\nclass A { get body(): Body; find(): Body!; get size(): Size; }",
            &GenerateOptions::new(),
        );
        all(&out, &["pub fn body(this: &A) -> Body;", "pub fn find(this: &A) -> Option<Body>;", "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Body {\n    String(String),\n    Leaf(Leaf),\n}", "pub enum Size {\n    Auto = \"auto\",\n    F64(f64),\n}"]);
        assert_eq!(out.matches("pub enum Body").count(), 1, "{out}");
    }

    #[test]
    fn a_list_borrows_its_enum_which_converts_from_each_source_of_a_payload() {
        let ir = "ir 1;\nclass Day {}\nenum DayLike { Day(Day); Text(str); @js(\"none\") None; Number(f64); }\ninterface Cal { find(days: arr<DayLike>): DayLike; }";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            let sources = [
                "Day",
                "&Day",
                "&str",
                "::std::string::String",
                "&::std::string::String",
                "::js_sys::JsString",
                "&::js_sys::JsString",
                "f64",
            ];
            for source in sources {
                let conversion = format!("impl ::core::convert::From<{source}> for DayLike {{");
                has(&out, &conversion);
            }
            // A literal converts from nothing.
            let conversions = out.matches("impl ::core::convert::From<").count();
            assert_eq!(conversions, sources.len(), "{out}");
            has(&out, "days: &[DayLike])");
            assert!(!out.contains("Into<"), "{out}");
        }
    }

    #[test]
    fn arms_of_one_rust_payload_are_one_variant_with_one_conversion_from_a_source() {
        let out = rust(
            "ir 1;\nenum X { A(str); B(Str); C(arr<str>); D(arr<Str>); E(Any); }\nuse(x: X);",
            &GenerateOptions::new(),
        );
        has(&out, "pub enum X {\n    String(String),\n    VecOfString(Vec<String>),\n    JsValue(JsValue),\n}");
        for source in ["&str", "Vec<String>", "JsValue"] {
            let conversion = format!("impl ::core::convert::From<{source}> for X {{");
            assert_eq!(out.matches(&conversion).count(), 1, "{out}");
        }
    }

    #[test]
    fn a_parameter_of_a_payload_enum_is_a_binding_per_arm() {
        check("ir 1;\nclass Opts {}\nenum Value { Text(str); Number(f64); }\nshow();\nshow(value: Value);\nshow(value: Value, opts: Opts);", &GenerateOptions::new(), &[
                "pub fn show();",
                "pub fn show_with_str(value: &str);",
                "pub fn show_with_f64(value: f64);",
                "pub fn show_with_str_and_opts(value: &str, opts: &Opts);",
                "pub fn show_with_f64_and_opts(value: f64, opts: &Opts);",
            ]);
    }

    #[test]
    fn a_parameter_passes_a_literal_arm_and_borrows_an_enum_that_is_an_arm() {
        check(
            "ir 1;\nclass Leaf {}\nenum Inner { @js(\"a\") A; Number(f64); }\nenum Outer { Inner(Inner); Leaf(Leaf); }\nenum Deep { @js(\"z\") Z; Outer(Outer); }\nnest(p: Outer, q: Deep);\nread(): Deep;",
            &GenerateOptions::new(),
            &[
                // An enum that is an arm is itself and its own arms, one
                // level down, its literals among them.
                "pub fn nest(p: &Outer, q: &Deep);",
                "pub fn nest_with_inner_and_deep(p: &Inner, q: &Deep);",
                "pub fn nest_with_leaf_and_outer(p: &Leaf, q: &Outer);",
                "pub fn nest_with_f64_and_inner(p: f64, q: &Inner);",
                "pub fn nest_z(p: &Outer) {\n    __nest_z(p, \"z\")\n}",
                "pub fn nest_z_with_leaf(p: &Leaf) {\n    __nest_z_with_leaf(p, \"z\")\n}",
                "pub fn nest_a_z() {",
                "pub enum Outer {\n    A = \"a\",\n    F64(f64),\n    Leaf(Leaf),\n}",
                "pub enum Deep {\n    Z = \"z\",\n    A = \"a\",\n    F64(f64),\n    Leaf(Leaf),\n}",
            ],
        );
    }

    #[test]
    fn two_union_parameters_are_named_in_full() {
        check(
            "ir 1;\nclass A {}\nclass B {}\nenum AB { A(A); B(B); }\ncompare(one: AB, two: AB);",
            &GenerateOptions::new(),
            &[
                "pub fn compare(one: &A, two: &A);",
                "pub fn compare_with_b_and_a(one: &B, two: &A);",
                "pub fn compare_with_a_and_b(one: &A, two: &B);",
                "pub fn compare_with_b_and_b(one: &B, two: &B);",
            ],
        );
    }

    #[test]
    fn a_setter_of_a_union_is_a_setter_per_arm() {
        check("ir 1;\nenum Id { Text(str); Number(f64); }\ninterface S { set id(value: Id); }", &GenerateOptions::new(), &["#[wasm_bindgen(method, setter)]\n    pub fn set_id(this: &S, val: &str);", "#[wasm_bindgen(method, setter, js_name = \"id\")]\n    pub fn set_id_with_f64(this: &S, val: f64);"]);
    }

    #[test]
    fn a_union_written_where_a_type_is_has_no_binding() {
        let ir = "ir 1;\nread(): f64 | str;\ntake(x: str | f64);\neach(x: str | f64);\nlist(x: arr<str | f64>);";
        let out = rust(ir, &GenerateOptions::new());
        assert!(!out.contains("fn "), "{out}");
        let said = warnings(ir, &GenerateOptions::new());
        let skipped = ["read", "take", "each", "list"]
            .map(|f| format!("`{f}`: no binding for a union the IR declares no enum for; skipped"));
        assert_eq!(said, skipped.join("\n"));
    }

    #[test]
    fn a_list_of_lists_is_named_for_what_they_hold() {
        let ir = "ir 1;\nenum A { No(bool); L(arr<arr<f64>>); }\nenum B { No(bool); L(Arr<arr<arr<U8>>>); }\nenum C { No(bool); L(arr<arr<u53>>); }\nenum D { No(bool); L(arr<arr<Any>>); }\nenum E { No(f64); L(arr<arr<bool>>); }\nenum F { No(bool); L(arr<arr<fn()>>); }\ninterface K { get a(): A; get b(): B; get c(): C; get d(): D; get e(): E; get f(): F; }";
        for options in [GenerateOptions::new(), mono()] {
            check(
                ir,
                &options,
                &[
                    "VecOfVecOfF64(Vec<Array<Number>>),",
                    "VecOfVecOfVecOfU8(Vec<Array<Array<Number>>>),",
                    "VecOfVecOfSafeU64(Vec<Array<Number>>),",
                    "VecOfVecOfJsValue(Vec<Array>),",
                    "VecOfVecOfBool(Vec<Array<Boolean>>),",
                    "VecOfVecOfFunction(Vec<Array<Function<fn() -> Undefined>>>),",
                ],
            );
        }
    }

    const TESTED: &str = "ir 1;\nclass R2Object { get key(): str; }\n@js(instance = [body, bodyUsed]) interface R2ObjectBody extends R2Object { get body(): str; get bodyUsed(): bool; }\n@js(instance = [kind = \"ok\"]) interface Ok { get kind(): str; }\n@js(instance = [kind = \"fail\"] | [kind = \"fatal\", code = -1, lost = null, hard = true, rate = 0.5]) interface Fail { get kind(): str; }\ninterface Plain { get a(): f64; }\n";

    #[test]
    fn an_instance_is_the_test_of_its_type() {
        let ir = format!("{TESTED}@js(instance = DOMException[name = \"AbortError\"]) interface AbortError {{ get name(): str; }}\n@js(instance = R2Object) interface Whole extends R2Object {{}}\n@js(instance = ns.Deep | R2Object | Whole) interface Either {{}}\n@js(instance = Shape[sides = 4]) class Shape {{ get sides(): f64; }}\nnamespace ns {{ @js(name = \"Deeper\") class Deep {{}} }}\nclass C {{ a(): R2ObjectBody; b(): Ok; c(): Fail; d(): Plain; e(): AbortError; f(): Whole; g(): Either; h(): Shape; }}");
        check(
            &ir,
            &GenerateOptions::new(),
            &[
                "(extends = R2Object , extends = Object , is_type_of = [body , bodyUsed])]",
                "is_type_of = [kind = \"ok\"])]",
                "is_type_of = [kind = \"fail\"] | [kind = \"fatal\" , code = - 1 , lost = null , hard = true , rate = 0.5])]",
                "is_type_of = DOMException [name = \"AbortError\"])]",
                // A path alone would be a Rust function.
                "is_type_of = R2Object [])]",
                // A class is named by its JS path, and a test written in
                // terms of another is that test.
                "is_type_of = ns . Deeper | R2Object)]",
                "(extends = Object , is_type_of = Shape [sides = 4])]",
                // An interface with no `instance` is any object.
                "(extends = Object , is_type_of = JsValue :: is_object)]",
            ],
        );
    }

    #[test]
    fn a_property_that_reads_as_a_literal_is_quoted() {
        // `true` and `false` are literals to the macro, where any other
        // keyword is a name.
        let ir = "ir 1;\n@js(instance = [true, false = 1, null, self, type = \"x\"]) interface Flags { get type(): str; }\nclass C { a(): Flags; }";
        check(
            ir,
            &GenerateOptions::new(),
            &["is_type_of = [\"true\" , \"false\" = 1 , null , self , type = \"x\"])]"],
        );
    }

    #[test]
    fn a_test_that_names_a_class_the_macro_cant_take_is_any_object() {
        // `move` starts a closure in Rust, and a keyword that is no value
        // in JS names no class. Either is a name after the first.
        let ir = "ir 1;\n@js(instance = move[kind = \"a\"]) interface Moved { get kind(): str; }\n@js(instance = [kind = \"b\"] | class[kind = \"c\"]) interface Classed { get kind(): str; }\n@js(instance = ns.class.move[kind = \"d\"] | this[kind = \"e\"]) interface Deep { get kind(): str; }\nclass C { a(): Moved; b(): Classed; c(): Deep; }";
        let out = rust(ir, &GenerateOptions::new());
        all(
            &out,
            &[
                "is_type_of = JsValue :: is_object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Moved;",
                "is_type_of = JsValue :: is_object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Classed;",
                "is_type_of = ns . class . move [kind = \"d\"] | this [kind = \"e\"])]",
            ],
        );
    }

    #[test]
    fn a_test_that_names_a_class_of_another_module_is_any_object() {
        let ir = "ir 1;\nclass Shape {}\nmodule \"m\" {\n  class Local {}\n  @js(instance = Shape[sides = 4]) interface Square { get sides(): f64; }\n  @js(instance = Local[sides = 3] | [flat = true]) interface Tri { get sides(): f64; }\n  class C { a(): Square; b(): Tri; }\n  export { C, Local, Square, Tri };\n}";
        let options = GenerateOptions::new().roots(vec![crate::Root::Module("m".into())]);
        let out = rust(ir, &options);
        all(
            &out,
            &[
                "is_type_of = JsValue :: is_object)]\n        #[derive(Debug, Clone, PartialEq, Eq)]\n        pub type Square;",
                "is_type_of = Local [sides = 3] | [flat = true])]",
            ],
        );
    }

    #[test]
    fn a_tested_interface_is_a_variant_in_its_place() {
        let ir = format!("{TESTED}enum Got {{ R2ObjectBody(R2ObjectBody); R2Object(R2Object); }}\nenum Head {{ R2ObjectBody(R2ObjectBody); R2Object(R2Object); Str(str); }}\nenum OkOrFail {{ Ok(Ok); Fail(Fail); }}\nenum Scaled {{ Ok(Ok); Fail(Fail); N(f64); }}\nenum Mixed {{ Ok(Ok); R2Object(R2Object); Plain(Plain); }}\nenum Open {{ Ok(Ok); R2Object(R2Object); Rest(Any); }}\nenum Bytes {{ Ok(Ok); Fail(Fail); View(Uint8Array); }}\nclass C {{ a(): Got; b(): Head; c(): OkOrFail; d(): Scaled; e(): Mixed; f(): Open; g(): Bytes; }}");
        let out = rust(&ir, &GenerateOptions::new());
        all(
            &out,
            &[
                // Each arm is tested, as listed, and a value none takes
                // fails the read.
                "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Got {\n    R2ObjectBody(R2ObjectBody),\n    R2Object(R2Object),\n}",
                "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Head {\n    R2ObjectBody(R2ObjectBody),\n    R2Object(R2Object),\n    String(String),\n}",
                // Tested interfaces are told apart, where shapes would
                // share the one `Object`, and an unknown tag is neither.
                "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum OkOrFail {\n    Ok(Ok_),\n    Fail(Fail),\n}",
                "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Scaled {\n    Ok(Ok_),\n    Fail(Fail),\n    F64(f64),\n}",
                "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Bytes {\n    Ok(Ok_),\n    Fail(Fail),\n    Uint8Array(Uint8Array),\n}",
                // A shape is still the last, and takes the rest.
                "#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum Mixed {\n    Ok(Ok_),\n    R2Object(R2Object),\n    Plain(Plain),\n}",
                "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Open {\n    Ok(Ok_),\n    R2Object(R2Object),\n    JsValue(JsValue),\n}",
            ],
        );
        assert_eq!(warnings(&ir, &GenerateOptions::new()), "");
    }

    #[test]
    fn an_interface_told_from_one_with_no_test_is_read_ahead_of_it() {
        // `R2Object` as an interface: any object, the one shape of the
        // enum, after the interface that is told from it.
        let ir = "ir 1;\ninterface R2Object { get key(): str; }\n@js(instance = [body, bodyUsed]) interface R2ObjectBody extends R2Object { get body(): str; get bodyUsed(): bool; }\nenum Got { R2ObjectBody(R2ObjectBody); R2Object(R2Object); }\nenum Head { R2ObjectBody(R2ObjectBody); R2Object(R2Object); Str(str); }\nclass C { a(): Got; b(): Head; }";
        let out = rust(ir, &GenerateOptions::new());
        all(
            &out,
            &[
                "(extends = Object , is_type_of = JsValue :: is_object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type R2Object;",
                "(extends = R2Object , extends = Object , is_type_of = [body , bodyUsed])]",
                "#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum Got {\n    R2ObjectBody(R2ObjectBody),\n    R2Object(R2Object),\n}",
                "#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum Head {\n    R2ObjectBody(R2ObjectBody),\n    String(String),\n    R2Object(R2Object),\n}",
            ],
        );
        assert_eq!(warnings(ir, &GenerateOptions::new()), "");
    }

    #[test]
    fn a_property_of_a_kind_is_tested_by_the_kinds_word() {
        let ir = "ir 1;\nclass Shape {}\nnamespace ns { @js(name = \"Deeper\") class Deep {} }\n@js(instance = Shape[a: str, b: f64, c: bool, d: bigint, e: arr, f: Shape, g: ns.Deep, h: RangeError, true: str]) interface Kinds {}\nclass C { a(): Kinds; }";
        check(
            ir,
            &GenerateOptions::new(),
            &["is_type_of = Shape [a : string , b : number , c : boolean , d : bigint , e : array , f : Shape , g : ns . Deeper , h : RangeError , \"true\" : string])]"],
        );
    }

    #[test]
    fn a_kind_the_macro_cant_name_is_any_object() {
        // A class of a word `typeof` tells is no class to the macro
        // where it stands alone, so a global of one is written as the
        // global's property, which a module's block can't name. Nor can
        // a block name a class that isn't its module's.
        let ir = "ir 1;\nclass Shape {}\n@js(instance = [a: string, b: object]) interface Worded {}\n@js(instance = [a: ns.string, b: String]) interface Pathed {}\n@js(instance = [a: delete]) interface Keyed {}\n@js(instance = [a: true.b]) interface Lit {}\nmodule \"m\" {\n  @js(instance = [at: Shape]) interface Placed {}\n  class symbol {}\n  @js(instance = [at: symbol]) interface Local {}\n  class C { a(): Placed; b(): Local; }\n  export { C, Placed, Local, symbol };\n}\nclass D { a(): Worded; b(): Pathed; c(): Keyed; d(): Lit; }";
        let options = GenerateOptions::new()
            .roots(vec![crate::Root::Module("m".into()), crate::Root::Global]);
        let out = rust(ir, &options);
        all(
            &out,
            &[
                "is_type_of = [a : globalThis . string , b : globalThis . object])]",
                "is_type_of = [a : ns . string , b : String])]",
                "is_type_of = JsValue :: is_object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Keyed;",
                "is_type_of = JsValue :: is_object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Lit;",
                "is_type_of = JsValue :: is_object)]\n        #[derive(Debug, Clone, PartialEq, Eq)]\n        pub type Placed;",
                "is_type_of = JsValue :: is_object)]\n        #[derive(Debug, Clone, PartialEq, Eq)]\n        pub type Local;",
            ],
        );
    }

    /// Two interfaces that share a literal, the first of which holds a
    /// list where the second may hold anything.
    const TOLD: &str = "ir 1;\n@js(instance = [role = \"user\"] | [role = \"system\"]) interface Listed { get role(): str; get content(): arr<str>; }\n@js(instance = [role = \"user\"] | [role = \"system\"] | [role = \"assistant\"]) interface Easy { get role(): str; get content(): Any; }\ninterface Plain { get a(): str; }\ninterface Other { get b(): str; }\n";

    /// The test of `Listed[content: arr]`, each alternative of the
    /// interface's with the property.
    const LISTED: &str = "# [wasm_bindgen (is_type_of = [role = \"user\" , content : array] | [role = \"system\" , content : array])]\n    Listed(Listed),";

    #[test]
    fn an_arm_with_a_test_of_its_own_is_a_variant_read_by_it() {
        let ir = format!("{TOLD}enum Message {{ @js(instance = Listed[content: arr]) Listed(Listed); Easy(Easy); }}\nenum Outer {{ Message(Message); N(f64); }}\nclass C {{ next(): Message; send(m: Message); outer(): Outer; }}");
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(&ir, &options);
            all(
                &out,
                &[
                    &format!("#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Message {{\n    {LISTED}\n    Easy(Easy),\n}}"),
                    // The arms of an enum that is an arm are tested as
                    // they are in it.
                    &format!("#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Outer {{\n    {LISTED}\n    Easy(Easy),\n    F64(f64),\n}}"),
                    // The type is tested as it was, and what is written
                    // isn't tested.
                    "(extends = Object , is_type_of = [role = \"user\"] | [role = \"system\"])]",
                    "impl ::core::convert::From<Listed> for Message {",
                    "impl ::core::convert::From<&Easy> for Message {",
                    "pub fn send_with_listed(this: &C, m: &Listed)",
                    "pub fn send_with_easy(this: &C, m: &Easy)",
                ],
            );
            assert_eq!(warnings(&ir, &options), "");
        }
    }

    #[test]
    fn an_arm_with_a_test_of_its_own_is_no_shape() {
        // `Plain` is told by its test and `Other` is the one shape,
        // which takes the rest, where the two would share an `Object`.
        let ir = format!("{TOLD}class Shape {{}}\nnamespace ns {{ class Deep {{}} }}\nenum Shaped {{ @js(instance = [a: str]) Plain(Plain); Other(Other); }}\nenum Placed {{ @js(instance = Shape[at: ns.Deep] | [at: RangeError]) Shape(Shape); Easy(Easy); }}\nclass C {{ a(): Shaped; b(): Placed; }}");
        let out = rust(&ir, &GenerateOptions::new());
        all(
            &out,
            &[
                "#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum Shaped {\n    # [wasm_bindgen (is_type_of = [a : string])]\n    Plain(Plain),\n    Other(Other),\n}",
                // A class's arm is read by the arm's test alone.
                "pub enum Placed {\n    # [wasm_bindgen (is_type_of = Shape [at : ns . Deep] | [at : RangeError])]\n    Shape(Shape),\n    Easy(Easy),\n}",
            ],
        );
        assert_eq!(warnings(&ir, &GenerateOptions::new()), "");
    }

    #[test]
    fn an_arm_whose_test_cant_be_stated_is_read_by_its_type() {
        // A variant is read unchecked as its payload once its test
        // passes, so only a class or an interface has one; arms of one
        // payload are one variant, told by the test they all have; and a
        // variant's class is a global.
        let ir = format!("{TOLD}enum Held {{ @js(instance = [length: f64]) Text(str); Easy(Easy); }}\nenum Twice {{ @js(instance = Listed[content: arr]) Listed(Listed); Easy(Easy); Again(Listed); }}\nenum Both {{ @js(instance = Listed[content: arr]) Listed(Listed); Easy(Easy); @js(instance = Listed[content: arr]) Again(Listed); }}\nmodule \"m\" {{\n  class Local {{}}\n  enum Moduled {{ @js(instance = [at: Local]) Plain(.Plain); Easy(.Easy); }}\n  class C {{ a(): Moduled; }}\n  export {{ C, Local }};\n}}\nclass D {{ a(): Held; b(): Twice; c(): Both; }}");
        let options = GenerateOptions::new()
            .roots(vec![crate::Root::Module("m".into()), crate::Root::Global]);
        let out = rust(&ir, &options);
        all(
            &out,
            &[
                "pub enum Held {\n    String(String),\n    Easy(Easy),\n}",
                "pub enum Twice {\n    Listed(Listed),\n    Easy(Easy),\n}",
                &format!("pub enum Both {{\n    {LISTED}\n    Easy(Easy),\n}}"),
                "pub enum Moduled {\n        Easy(super::Easy),\n        Plain(super::Plain),\n    }",
            ],
        );
        // Each is said, as the IR's test is one a bridge still runs.
        assert_eq!(
            warnings(&ir, &options).lines().collect::<Vec<_>>(),
            [
"`Held`: its arm `Text` is read by its type's test, not by `[length: f64]`, as it holds no class or interface",
                "`Twice`: its arms of `Listed` are one variant, read by its type's test, as they don't all have the one test",
                "`\"m\".Moduled`: its arm `Plain` is read by its type's test, not by `[at: \"m\".Local]`, which names a class of a module where a variant's classes are globals",
            ]
        );
    }

    #[test]
    fn an_arm_whose_test_names_what_the_macro_takes_for_no_class_is_warned_of() {
        let ir = format!("{TOLD}enum Keyed {{ @js(instance = [at: delete]) Plain(Plain); Easy(Easy); }}\nclass D {{ a(): Keyed; }}");
        let out = rust(&ir, &GenerateOptions::new());
        all(
            &out,
            &["pub enum Keyed {\n    Easy(Easy),\n    Plain(Plain),\n}"],
        );
        assert_eq!(
            warnings(&ir, &GenerateOptions::new()),
            "`Keyed`: its arm `Plain` is read by its type's test, not by `[at: delete]`, which names a class `is_type_of` can't"
        );
    }

    #[test]
    fn a_list_of_elements_that_can_be_empty_is_named_for_the_empty() {
        let ir = "ir 1;\nenum A { N(f64); L(arr<f64!>); }\nenum B { N(f64); L(arr<f64?>); }\nenum D { N(f64); L(arr<arr<f64!>>); }\ninterface K { get a(): A; get b(): B; get d(): D; }";
        check(
            ir,
            &mono(),
            &[
                "VecOfJsValue(Vec<JsNullable<Number>>),",
                "VecOfJsValue(Vec<JsOption<Number>>),",
                "VecOfVecOfJsValue(Vec<Array<JsNullable<Number>>>),",
            ],
        );
    }

    #[test]
    fn a_tuple_arm_is_the_variant_tuple() {
        check(
            "ir 1;\nclass A {}\nenum First { Pair((f64, f64)); A(A); }\nenum Second { Pair((str, f64)); Text(str); }\nfirst(): First;\nsecond(): Second;",
            &GenerateOptions::new(),
            &[
                "Tuple(ArrayTuple<(Number, Number)>),",
                "Tuple(ArrayTuple<(JsString, Number)>),",
            ],
        );
    }

    #[test]
    fn a_typed_array_arm_is_named_for_its_class() {
        check(
            "ir 1;\nenum X { A(i16[]); B(arr<i16>); C(f64); }\nenum Y { A(u8[]); B(str); }\nenum Z { A(arr<i8[]>); B(bool); }\nx(): X;\ny(): Y;\nz(): Z;",
            &GenerateOptions::new(),
            &[
                "pub enum X {\n    Int16Array(Vec<i16>),\n    F64(f64),\n}",
                "Uint8Array(Vec<u8>),",
                "VecOfInt8Array(Vec<Int8Array>),",
            ],
        );
    }

    #[test]
    fn a_safe_integer_arm_is_named_for_its_integer() {
        check(
            "ir 1;\nenum A { I(i53); U(u53); B(bool); }\nenum B { L(arr<u53>); B(bool); }\na(): A;\nb(): B;",
            &GenerateOptions::new(),
            &[
                "SafeI64(::wasm_bindgen::SafeInteger<i64>),\n    SafeU64(::wasm_bindgen::SafeInteger<u64>),",
                "VecOfSafeU64(Vec<::wasm_bindgen::SafeInteger<u64>>),",
            ],
        );
    }

    #[test]
    fn shapes_go_last_and_several_share_an_object_arm() {
        check("ir 1;\nclass Ticket {}\ninterface Opts { get a(): f64; }\ninterface Init { get b(): f64; }\nenum One { Opts(Opts); Ticket(Ticket); }\nenum Two { Opts(Opts); Init(Init); Ticket(Ticket); }\nenum Both { Opts(Opts); Init(Init); }\npick(): One;\npickAny(): Two;\nboth(): Both;", &GenerateOptions::new(), &["#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum One {\n    Ticket(Ticket),\n    Opts(Opts),\n}", "pub enum Two {\n    Ticket(Ticket),\n    Object(Object),\n}", "pub type Both = Object;", "pub fn both() -> Object;", "impl ::core::convert::From<&Init> for Two {"]);
    }

    #[test]
    fn shapes_sharing_an_object_arm_are_warned_of_once_for_the_enum() {
        let ir = "ir 1;\nclass Ticket {}\ninterface Opts { get a(): f64; }\ninterface Init { get b(): f64; }\ninterface More { get c(): f64; }\nenum First { Opts(Opts); Init(Init); More(More); Ticket(Ticket); }\nenum Unread { Opts(Opts); Init(Init); Text(str); }\nfirst(): First;\nsecond(x: First): First;";
        let said = warnings(ir, &GenerateOptions::new());
        let lines = [
            "`Opts`, `Init`, `More` in one enum can't be told apart at runtime; they share one `Object` arm of `First`",
            "`Opts`, `Init` in one enum can't be told apart at runtime; they share one `Object` arm of `Unread`",
        ];
        assert_eq!(said, lines.join("\n"));
    }

    #[test]
    fn a_literal_variant_is_named_as_a_string_enum_s() {
        check(
            "ir 1;\nenum Unit { @js(\"text/plain\") TextPlain; @js(\"a.b\") AB; @js(\"\") Empty; @js(\"*\") Star; }\nenum Mixed { @js(\"text/plain\") TextPlain; @js(\"a.b\") AB; @js(\"\") Empty; @js(\"*\") Star; N(f64); }\nread(): Mixed;\nunit(): Unit;",
            &GenerateOptions::new(),
            &[
                "pub enum Unit {\n    TextPlain = \"text/plain\",\n    AB = \"a.b\",\n    Empty = \"\",\n    Star = \"*\",\n}",
                "pub enum Mixed {\n    TextPlain = \"text/plain\",\n    AB = \"a.b\",\n    Empty = \"\",\n    Star = \"*\",\n    F64(f64),\n}",
            ],
        );
    }

    #[test]
    fn an_arm_of_any_value_is_the_catch_all_after_the_others() {
        check(
            "ir 1;\nclass A {}\nenum Loose { Any(Any); A(A); Text(str); }\nread(): Loose;",
            &GenerateOptions::new(),
            &["#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Loose {\n    A(A),\n    String(String),\n    JsValue(JsValue),\n}"],
        );
    }

    #[test]
    fn a_variable_of_an_enum_reads_as_it() {
        let ir = "ir 1;\nclass A {}\nenum Mode { @js(\"a\") A; @js(\"b\") B; }\nenum Pick { Text(str); A(A); }\nget mode(): Mode;\nget pick(): Pick?!;\nget picks(): arr<Pick>;";
        check(
            ir,
            &GenerateOptions::new(),
            &[
                "pub static mode: Mode;",
                "pub static pick: Option<Nullable<Pick>>;",
                "pub static picks: Vec<Pick>;",
            ],
        );
        check(ir, &mono(), &["pub static pick: Nullable<Option<Pick>>;"]);
        assert_eq!(warnings(ir, &GenerateOptions::new()), "");
    }

    #[test]
    fn a_variable_of_a_buffer_is_any_value() {
        let ir = "ir 1;\nget b(): buffer;\nget c(): buffer?;";
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let options = GenerateOptions::new();
        let (out, diagnostics) = crate::generate_from_ir(ir, None, |_| {}, &options).unwrap();
        all(
            &out,
            &["pub static b: JsValue;", "pub static c: Option<JsValue>;"],
        );
        // No variable reads its bytes, or names the enum of its classes.
        assert!(!out.contains("pub enum Buffer"), "{out}");
        assert!(!out.contains("__ts_gen_buffer_bytes"), "{out}");
        let erased =
            "union `ArrayBuffer | ArrayBufferView` has no common supertype, erased to JsValue";
        assert_eq!(diagnostics.warnings, [erased]);
    }

    #[test]
    fn a_buffer_arm_is_its_two_classes_beside_a_class_named_buffer() {
        let ir = "ir 1;\nclass Buffer { get n(): f64; }\nenum V { Bytes(buffer); Text(str); Node(Buffer); }\nenum L { Each(arr<buffer>); Text(str); }\ntype Bytes = buffer;\ninterface O { get v(): V; }\n\
                  other(): buffer;\ntake(p: V);\nlists(): L;";
        let items = [
            "pub enum V {\n    ArrayBuffer(ArrayBuffer),\n    Uint8Array(Uint8Array),\n    String(String),\n    Buffer(Buffer),\n}",
            "pub fn v(this: &O) -> V;",
            "pub fn take(p: &V);",
            // The enum of a buffer read alone is numbered beside the class.
            "pub fn other_js_buffer() -> Buffer2;",
            "pub enum Buffer2 {\n    ArrayBuffer(ArrayBuffer),\n    Uint8Array(Uint8Array),\n}",
            "pub type Bytes = Buffer2;",
        ];
        check(ir, &GenerateOptions::new(), &items);
        check(
            ir,
            &GenerateOptions::new(),
            &[
                "pub fn take_with_buffer(p: &Buffer);",
                "pub fn take_with_str(p: &str);",
                "VecOfJsValue(Vec<JsValue>),",
            ],
        );
        check(ir, &mono(), &items);
        // The buffer's arm is named `Buffer` too, so the class is named by
        // its parameter.
        check(
            ir,
            &mono(),
            &[
                "pub fn take_with_p_buffer(p: &Buffer);",
                "VecOfJsValue(Vec<Buffer2>),",
            ],
        );
    }
}
