//! The JS call a member makes: its `@js` entries, the constants its
//! `@js(args)` template passes, and the empties of its parameters.
//!
//! An argument the caller doesn't give is an arm of the variant
//! pipeline ([`crate::overloads`]) holding a constant: the `null` of a
//! `T!` parameter, a literal of the template. An `undefined` that can't
//! be omitted is the `Option` of a parameter's first arm.
//!
//! What the call states beyond its parameters is [`Computed`]: a `let`,
//! an argument that is an expression of them, and the `cancel` a dropped
//! future calls (IR.md §7, §16). A binding makes each before its call.

use proc_macro2::{TokenStream, TokenTree};
use quote::{format_ident, quote};
use ts_gen_abi::ir::{
    Base, Class, Expr, JsEntries, JsEntry, Literal, Member, MemberKind, Param, Type,
};
use ts_gen_abi::resolve::{Context, TypeDecl};

use crate::callables::Owner;
use crate::names::{cased, js_namespace_attr, At};
use crate::naming::{rustify, Kind};
use crate::overloads::{Arg, Arm, Given, Variant};
use crate::scopes::{Naming, Scope};
use crate::types::{Pos, Unbound};
use crate::wrappers::{self, Fill, Slot};
use crate::Gen;

/// One JS argument of a call: its name, its arms, and whether it is
/// spread.
pub(crate) type Position = (String, Vec<Arm>, bool);

/// Each position that passes a parameter as itself, with the parameter's
/// index.
pub(crate) type Passed = Vec<(usize, usize)>;

/// Whether the bindings state the entry `e`. A `let` and a `cancel` are
/// what its wrapper computes ([`Computed`]), and an `optional` method is
/// bound as any other: its call throws where the object has none.
pub(crate) fn bound(e: &JsEntry) -> bool {
    use JsEntry::*;
    matches!(
        e,
        Name(_) | Symbol(_) | Args(_) | Let(..) | Cancel(_) | Index | Delete | Optional
    )
}

/// A member whose form no binding states, with why, or `Ok` for one left
/// out without a word: a property under a symbol.
pub(crate) fn form(m: &Member) -> Option<Result<(), Unbound>> {
    if m.meta.attrs.once {
        return Some(Err("`@once`".into()));
    }
    m.meta.attrs.js.iter().find_map(|e| match e {
        // A constructor variable's is bound where the variable is.
        JsEntry::New(_) => Some(Ok(())),
        JsEntry::Symbol(_) if !matches!(m.kind, MemberKind::Method(_)) => Some(Ok(())),
        JsEntry::This(_) => Some(Err("`@js(this)`".into())),
        JsEntry::Super(_) => Some(Err("`@js(super)`".into())),
        _ => None,
    })
}

/// The JS name `m` binds: its rename, a well-known symbol's computed
/// key, or its own.
pub(crate) fn js_name(m: &Member) -> String {
    let js = &m.meta.attrs.js;
    match js.symbol() {
        Some(symbol) => format!("[Symbol.{symbol}]"),
        None => js.rename().or(m.kind.name()).unwrap_or("").to_string(),
    }
}

/// The name of a binding of `base` whose every argument is a `null` the
/// call passes: never the bare one, which would read as omitting them.
pub(crate) fn only_null(base: &str, args: &[Arg]) -> Option<String> {
    let null = |a: &Arg| a.constant() == Some(&Literal::Null);
    match args {
        [] => None,
        args if !args.iter().all(null) => None,
        [_] => Some(format!("{base}_with_null")),
        args => {
            let null = |a: &Arg| format!("{}_null", rustify(Kind::Value, &a.name));
            let each: Vec<String> = args.iter().map(null).collect();
            Some(format!("{base}_with_{}", each.join("_and_")))
        }
    }
}

/// An arm passing `value` in place of a Rust parameter.
fn constant(ty: Type, value: Literal) -> Arm {
    Arm {
        ty,
        word: String::new(),
        given: Given::Const(value),
        literal: false,
        held: false,
    }
}

/// A value a binding computes before its call: an expression of the
/// call's `@js` entries (IR.md §7).
#[derive(Clone, Debug)]
pub(crate) enum Value {
    /// A parameter of the member, as the binding takes it.
    Param(String),
    /// A `let` of the call.
    Let(String),
    Lit(Literal),
    Undefined,
    /// A property of a value, by its JS name.
    Get(Box<Value>, String),
    Call(Callee, Vec<Value>),
    /// An array of the values that are neither `undefined` nor `null`.
    Array(Vec<Value>),
    /// A copy of an object, or a new one, with each field set whose
    /// value isn't `undefined`.
    Fill(Option<Box<Value>>, Vec<(String, Value)>),
}

/// What a computed call calls.
#[derive(Clone, Debug)]
pub(crate) enum Callee {
    New(JsClass),
    /// A static method of a class, by its JS name.
    Static(JsClass, String),
    /// A method of a value, by its JS name.
    Method(Box<Value>, String),
}

/// A class as JS reaches it: its module, the namespaces around it and
/// its name there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct JsClass {
    pub module: Option<String>,
    pub ns: Vec<String>,
    pub name: String,
}

/// What a binding computes of its call.
#[derive(Clone, Debug, Default)]
pub(crate) struct Computed {
    /// Each `let` it makes, in order.
    pub lets: Vec<(String, Value)>,
    /// The arguments it computes, by their place in the template.
    pub args: Vec<(usize, Value)>,
    /// The method of a value that cancels the call.
    pub cancel: Option<(Value, String)>,
    /// The parameters these read that the call isn't passed as
    /// themselves.
    pub routed: Vec<String>,
    /// The parameters a fill copies, each taken as its type alone: it is
    /// absent only to be filled.
    pub copied: Vec<String>,
}

impl Value {
    /// Each value this is made of, itself first.
    fn walk<'v>(&'v self, f: &mut dyn FnMut(&'v Value)) {
        f(self);
        match self {
            Value::Get(base, _) => base.walk(f),
            Value::Call(callee, args) => {
                if let Callee::Method(base, _) = callee {
                    base.walk(f);
                }
                args.iter().for_each(|a| a.walk(f));
            }
            Value::Array(of) => of.iter().for_each(|v| v.walk(f)),
            Value::Fill(over, fields) => {
                over.iter().for_each(|v| v.walk(f));
                fields.iter().for_each(|(_, v)| v.walk(f));
            }
            Value::Param(_) | Value::Let(_) | Value::Lit(_) | Value::Undefined => {}
        }
    }
}

impl Computed {
    /// Every value of it, in the order it is made.
    fn values(&self) -> impl Iterator<Item = &Value> {
        let lets = self.lets.iter().map(|(_, v)| v);
        let args = self.args.iter().map(|(_, v)| v);
        lets.chain(args).chain(self.cancel.iter().map(|(v, _)| v))
    }

    /// The argument computed at `place` of the template.
    pub(crate) fn arg(&self, place: usize) -> Option<&Value> {
        let found = self.args.iter().find(|(at, _)| *at == place);
        found.map(|(_, v)| v)
    }

    /// The routed parameters `v` reads, through the `let`s it names, less
    /// those in `seen`, which they join.
    fn reads(&self, v: &Value, seen: &mut Vec<String>) -> Vec<String> {
        let mut out = Vec::new();
        let mut lets: Vec<&str> = Vec::new();
        let mut pending = vec![v];
        while let Some(v) = pending.pop() {
            v.walk(&mut |v| match v {
                Value::Param(p) if self.routed.contains(p) && !seen.contains(p) => {
                    seen.push(p.clone());
                    out.push(p.clone());
                }
                Value::Let(l) if !lets.contains(&l.as_str()) => {
                    lets.push(l);
                    pending.extend(self.lets.iter().filter(|(n, _)| n == l).map(|(_, v)| v));
                }
                _ => {}
            });
        }
        out
    }
}

/// How what a binding computes fails, as its form returns.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fail {
    /// It isn't caught: the binding returns no failure.
    Never,
    /// As the `Err` of the `Result` the binding returns.
    Result,
    /// As the rejection of the promise the binding returns.
    Reject,
}

impl Fail {
    /// How a binding that returns a `Result` where it `catches` fails.
    pub(crate) fn caught(catches: bool) -> Fail {
        match catches {
            true => Fail::Result,
            false => Fail::Never,
        }
    }

    /// How a binding that returns a promise fails, which a throw it
    /// `catches` rejects.
    pub(crate) fn rejected(catches: bool) -> Fail {
        match catches {
            true => Fail::Reject,
            false => Fail::Never,
        }
    }
}

/// The generics and the bounds an import of these parameters declares.
pub(crate) type Declares<'d> = &'d dyn Fn(&[Slot], &[Arg]) -> (TokenStream, TokenStream);

/// The statements that compute a binding's values, each held as the
/// local type [`Steps::held`], and the imports they call.
struct Steps<'s> {
    fail: Fail,
    error: &'s TokenStream,
    declares: Declares<'s>,
    /// The parameters the binding takes, by their names in the IR.
    slots: Vec<(&'s str, &'s Slot, &'s Arg)>,
    /// Each import, with the module it is of.
    imports: Vec<(Option<String>, TokenStream)>,
    stmts: Vec<TokenStream>,
    /// Each `let` made, as an expression of it.
    lets: Vec<(String, TokenStream)>,
    /// The `let`s that are an object made here, which a fill of one sets
    /// as it is: nothing else has it to see the fields.
    objects: Vec<(String, syn::Ident)>,
    /// The import that reads each property.
    reads: Vec<(String, syn::Ident)>,
    made: usize,
}

/// Whether `ty` is a handle taken by reference.
fn handle(ty: &TokenStream) -> bool {
    let mut tokens = ty.clone().into_iter();
    let by_ref = matches!(tokens.next(), Some(TokenTree::Punct(p)) if p.as_char() == '&');
    by_ref
        && match tokens.next() {
            Some(TokenTree::Ident(id)) => id != "str" && id != "mut" && id != "dyn",
            Some(TokenTree::Punct(p)) => p.as_char() == ':',
            _ => false,
        }
}

impl Steps<'_> {
    fn held() -> TokenStream {
        quote! { __TsGenJs }
    }

    fn name(&mut self, of: &str) -> syn::Ident {
        self.made += 1;
        format_ident!("__ts_gen_{}{}", of, self.made)
    }

    fn slot(&self, name: &str) -> Result<&Slot, Unbound> {
        let found = self.slots.iter().find(|(n, ..)| *n == name);
        found
            .map(|(_, slot, _)| *slot)
            .ok_or_else(|| format!("the parameter `{name}`, which the binding doesn't take"))
    }

    /// The import `item`, of `module`.
    fn import(&mut self, module: &Option<String>, item: TokenStream) {
        self.imports.push((module.clone(), item));
    }

    /// `value` held under a new name, as a reference to it.
    fn hold(&mut self, value: TokenStream) -> TokenStream {
        let (name, held) = (self.name("value"), Steps::held());
        self.stmts.push(quote! { let #name: #held = #value; });
        quote! { &#name }
    }

    /// What an import of a call returns, and the call `made` read as its
    /// value: a throw is what the binding's form fails with.
    fn caught(&self, made: TokenStream) -> (Option<TokenStream>, TokenStream, TokenStream) {
        let (held, error) = (Steps::held(), self.error);
        let catch = Some(quote! { catch });
        match self.fail {
            Fail::Never => (None, held, made),
            Fail::Result => (catch, quote! { Result<#held, #error> }, quote! { #made? }),
            Fail::Reject => (
                catch,
                quote! { Result<#held, ::wasm_bindgen::JsValue> },
                quote! {
                    match #made {
                        Ok(value) => value,
                        Err(thrown) => {
                            return ::wasm_bindgen::JsCast::unchecked_into(
                                ::js_sys::Promise::<::wasm_bindgen::JsValue>::reject(&thrown),
                            )
                        }
                    }
                },
            ),
        }
    }

    /// `v` as an expression of a reference to the held type, after the
    /// statements that make it.
    fn value(&mut self, v: &Value) -> Result<TokenStream, Unbound> {
        let held = Steps::held();
        let cast = quote! { ::wasm_bindgen::JsCast };
        match v {
            Value::Param(p) => {
                let slot = self.slot(p)?;
                let object = slot.constant.is_none() && slot.fill.is_none() && handle(&slot.ty);
                if !object {
                    return Err(format!(
                        "the parameter `{p}`, which the call reads as an object"
                    ));
                }
                let name = &slot.name;
                Ok(quote! { #cast::unchecked_ref::<#held>(#name) })
            }
            Value::Let(name) => {
                let found = self.lets.iter().rev().find(|(n, _)| n == name);
                Ok(found.expect("a `let` in scope is made").1.clone())
            }
            Value::Lit(l) => {
                let made = wrappers::literal(l);
                Ok(self.hold(quote! { #cast::unchecked_into(::wasm_bindgen::JsValue::#made) }))
            }
            Value::Undefined => Ok(self.hold(quote! {
                #cast::unchecked_into(::wasm_bindgen::JsValue::UNDEFINED)
            })),
            Value::Get(of, name) => {
                let of = self.value(of)?;
                let read = match self.reads.iter().find(|(n, _)| n == name) {
                    Some((_, read)) => read.clone(),
                    None => {
                        let read = self.name("get");
                        self.import(
                            &None,
                            quote! {
                                #[wasm_bindgen(method, getter, js_name = #name)]
                                fn #read(this: &#held) -> #held;
                            },
                        );
                        self.reads.push((name.clone(), read.clone()));
                        read
                    }
                };
                Ok(self.hold(quote! { #held::#read(#of) }))
            }
            Value::Call(callee, args) => {
                let mut params = Vec::new();
                let mut passed = Vec::new();
                // The parameters the call takes as the binding does.
                let mut taken: Vec<(Slot, Arg)> = Vec::new();
                for (i, arg) in args.iter().enumerate() {
                    let Value::Param(p) = arg else {
                        let (name, value) = (format_ident!("arg{}", i), self.value(arg)?);
                        params.push(quote! { #name: &#held });
                        passed.push(value);
                        continue;
                    };
                    let found = self.slots.iter().find(|(n, ..)| n == p);
                    let (_, slot, arg) = found.ok_or_else(|| {
                        format!("the parameter `{p}`, which the binding doesn't take")
                    })?;
                    if slot.fill.is_some() {
                        return Err(format!("the parameter `{p}`, filled and passed on"));
                    }
                    let Slot { name, ty, attr, .. } = slot;
                    params.push(quote! { #attr #name: #ty });
                    passed.push(match &slot.constant {
                        Some(c) => c.value.clone(),
                        None => quote! { #name },
                    });
                    taken.push(((*slot).clone(), (*arg).clone()));
                }
                let (slots, of): (Vec<Slot>, Vec<Arg>) = taken.into_iter().unzip();
                let (generics, bounds) = (self.declares)(&slots, &of);
                let (import, made, module, attrs) = match callee {
                    Callee::New(class) => {
                        let import = self.name("new");
                        let (js, ns) = (&class.name, js_namespace_attr(&class.ns));
                        let ns = ns.into_iter();
                        let attrs = quote! { constructor, js_class = #js #(, #ns)* };
                        let made = quote! { #held::#import(#(#passed),*) };
                        (import, made, &class.module, attrs)
                    }
                    Callee::Static(class, name) => {
                        let import = self.name("call");
                        let mut ns = class.ns.clone();
                        ns.push(class.name.clone());
                        let ns = js_namespace_attr(&ns);
                        let attrs = quote! { #ns, js_name = #name };
                        let made = quote! { #import(#(#passed),*) };
                        (import, made, &class.module, attrs)
                    }
                    Callee::Method(on, name) => {
                        let (on, import) = (self.value(on)?, self.name("call"));
                        params.insert(0, quote! { this: &#held });
                        let attrs = quote! { method, js_name = #name };
                        let made = quote! { #held::#import(#on #(, #passed)*) };
                        (import, made, &None, attrs)
                    }
                };
                let (catch, ret, made) = self.caught(made);
                let catch = catch.into_iter();
                let module = module.clone();
                self.import(
                    &module,
                    quote! {
                        #[wasm_bindgen(#attrs #(, #catch)*)]
                        fn #import #generics (#(#params),*) -> #ret #bounds;
                    },
                );
                Ok(self.hold(made))
            }
            Value::Array(of) => {
                let name = self.name("array");
                let of: Result<Vec<TokenStream>, Unbound> =
                    of.iter().map(|v| self.value(v)).collect();
                let of = of?;
                self.stmts.push(quote! {
                    let #name = ::js_sys::Array::new();
                    for item in [#(#of),*] {
                        let absent = ::wasm_bindgen::JsValue::is_undefined(item)
                            || ::wasm_bindgen::JsValue::is_null(item);
                        if !absent {
                            #name.push(item);
                        }
                    }
                });
                Ok(quote! { #cast::unchecked_ref::<#held>(&#name) })
            }
            Value::Fill(over, fields) => {
                let object = match over.as_deref() {
                    Some(Value::Let(l)) => self.objects.iter().find(|(n, _)| n == l),
                    _ => None,
                };
                let name = match object {
                    Some((_, object)) => object.clone(),
                    None => {
                        let over = over.as_deref().map(|v| self.value(v)).transpose()?;
                        let name = self.name("object");
                        self.stmts.push(match over {
                            Some(over) => quote! {
                                let #name: ::js_sys::Object = ::js_sys::Object::assign(
                                    &::js_sys::Object::new(),
                                    #cast::unchecked_ref(#over),
                                );
                            },
                            None => quote! { let #name = ::js_sys::Object::new(); },
                        });
                        name
                    }
                };
                for (field, value) in fields {
                    let value = self.value(value)?;
                    self.stmts.push(quote! {
                        if !::wasm_bindgen::JsValue::is_undefined(#value) {
                            let _ = ::js_sys::Reflect::set_str(
                                &#name,
                                &::js_sys::JsString::from(#field),
                                #value,
                            );
                        }
                    });
                }
                Ok(quote! { #cast::unchecked_ref::<#held>(&#name) })
            }
        }
    }
}

/// The dictionary a `let` of `m` named `over` makes with no argument.
fn made(m: &Member, over: &str) -> Option<Type> {
    m.meta.attrs.js.iter().find_map(|e| match e {
        JsEntry::Let(name, Expr::Ref { path, call }) if name == over => {
            let (new, class) = path.split_last()?;
            let made = new == "new" && call.as_ref().is_some_and(|args| args.is_empty());
            (made && !class.is_empty()).then(|| Type::named(class))
        }
        _ => None,
    })
}

/// Whether the call passes the element `e` of its template as it is: a
/// constant, a parameter, or a dictionary filled with literals alone.
fn passed(m: &Member, e: &Expr) -> bool {
    let param = |name: &str| m.params.iter().any(|p| p.name == name);
    match e {
        Expr::Lit(_) | Expr::Undefined | Expr::Spread(_) => true,
        Expr::Fill {
            over: Some(over),
            fields,
        } => {
            fields.iter().all(|(_, v)| matches!(v, Expr::Lit(_)))
                && (param(over) || made(m, over).is_some())
        }
        e => e.as_name().is_some_and(param),
    }
}

/// Whether `e` names `name`, as a path's head or a fill's object.
fn names(e: &Expr, name: &str) -> bool {
    match e {
        Expr::Ref { path, call } => {
            path.first().is_some_and(|head| head == name)
                || call.iter().flatten().any(|a| names(a, name))
        }
        Expr::Array(of) => of.iter().any(|e| names(e, name)),
        Expr::Fill { over, fields } => {
            over.as_deref() == Some(name) || fields.iter().any(|(_, e)| names(e, name))
        }
        Expr::Spread(rest) => rest == name,
        Expr::Lit(_) | Expr::Undefined => false,
    }
}

impl<'a> Gen<'a> {
    /// The arms of an argument of the type `t`, which admits no empty:
    ///
    /// * the arms of an enum ([`Gen::arm_union`]) are an arm each
    ///   ([`Gen::union_arms`]);
    /// * a `buffer` is its arms, and any other type its one.
    pub(crate) fn value_arms(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Vec<Arm>, Unbound> {
        if matches!(t, Type::Union(_)) {
            return self.union_arms(t, cx, at);
        }
        if let Some(arms) = self.buffer_arms(t, cx, at) {
            return arms;
        }
        Ok(vec![self.arm(t, self.ty(t, cx, at, Pos::Arg)?, cx)])
    }

    /// The constructors `c`, declared at `at`, runs on another value
    /// (`@js(new = a.b)`), each with where it is bound: in the value's
    /// module, under the value's name as the JS class, making the type.
    /// Those of one value are its overloads. They are the type's own in
    /// Rust, so one is `new` unless the IR names it or a member is
    /// `new` already, and is then named for the value.
    pub(crate) fn constructor_variables(
        &self,
        c: &'a Class,
        at: &At<'a>,
    ) -> Vec<(At<'a>, TokenStream)> {
        let (cx, loc) = (at.cx().with_class(c), at.loc(&c.name));
        let skipped = |why: String| self.not_bound(&format!("{}.new", c.name), &why);
        let value = |m: &'a Member| Some((m.meta.attrs.js.new_value()?, m.kind.name()));
        let mut sets: Vec<Vec<&'a Member>> = Vec::new();
        for m in c.members.iter().filter(|m| value(m).is_some()) {
            match sets.iter_mut().find(|s| value(s[0]) == value(m)) {
                Some(set) => set.push(m),
                None => sets.push(vec![m]),
            }
        }
        let snake = |n: &str| rustify(Kind::Value, n);
        // A constant of the name is `NEW`.
        let named = |m: &Member| !matches!(m.kind, MemberKind::New(_) | MemberKind::Const(..));
        let taken = (c.members.iter()).any(|m| named(m) && snake(&js_name(m)) == "new");
        let mut out = Vec::new();
        for set in sets {
            let Some((path, named)) = value(set[0]) else {
                continue;
            };
            let Some((class, ns)) = path.segments.split_last() else {
                continue;
            };
            let to = At {
                module: match &path.base {
                    Base::Module(spec) => Some(spec.as_str()),
                    _ => at.module,
                },
                ns: ns.iter().map(String::as_str).collect(),
            };
            let base = match named {
                Some(name) => snake(name),
                None if taken => snake(class),
                None => "new".to_string(),
            };
            let moved = set.iter().map(|m| {
                let mut moved = (*m).clone();
                moved
                    .meta
                    .attrs
                    .js
                    .retain(|e| !matches!(e, JsEntry::New(_)));
                moved
            });
            let moved: Vec<Member> = moved.collect();
            let moved: Vec<&Member> = moved.iter().collect();
            let id = self.type_ident(&loc);
            let path = match self.type_path(&loc, TypeDecl::Class(c), None, &to.cx(), &to) {
                Ok(path) => path,
                Err(why) => {
                    skipped(why);
                    continue;
                }
            };
            let params = c.tparams.iter().map(|p| cased(Kind::Type, &p.name));
            let path = match c.tparams.is_empty() {
                true => path,
                false => quote! { #path<#(#params),*> },
            };
            let owner = Owner::Type {
                ident: &id,
                path: &path,
                tparams: &c.tparams,
                loc: &loc,
                js_class: Some(class),
                private: false,
            };
            let scope = Scope::default();
            let bind = |v: &Variant<'_>, scope: &Scope| {
                let naming = Naming::new(scope, Some(class));
                let bound = self.callable(v, &owner, &cx, &to, &naming)?;
                match bound.iter().any(|b| b.wrapper.is_some()) {
                    true => Err("a constant of a constructor variable".to_string()),
                    false => Ok(bound),
                }
            };
            let unbound = |v: &Variant<'_>| bind(v, &Scope::default()).err();
            for v in self.variants(&moved, &base, &cx, &to, &unbound, &mut |_, why| {
                skipped(why)
            }) {
                match bind(&v, &scope) {
                    Ok(bound) => {
                        let blocks = bound.into_iter().map(|b| self.extern_block(&to, b.import));
                        out.extend(blocks.map(|block| (to.clone(), block)));
                    }
                    Err(why) => skipped(why),
                }
            }
        }
        out
    }

    /// The arms of a parameter admitting an empty, `None` for one that
    /// admits neither (CONVENTIONS.md, "Writes"). A `T!` has a `null`
    /// arm after its values, and the first arm of a `T?` takes `Option`,
    /// whose `None` passes `undefined`: all but one naming a type
    /// parameter, which `None` would leave to infer, and `Any`, which
    /// holds its empties. A lookup with its key erased admits those of the
    /// type it states.
    pub(crate) fn empty_arms(
        &self,
        p: &Param,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Option<Result<Vec<Arm>, Unbound>> {
        let stated = match &p.ty {
            Type::Index(m, k, _) if self.marker_value(m, k, cx, at).is_none() => {
                ts_gen_abi::keyed::erased(&self.symbols, &p.ty, cx)
            }
            t => t.clone(),
        };
        let (core, undefined, null) = self.symbols.empties(&stated, cx);
        if !undefined && !null {
            return None;
        }
        let top = self.top(&core, cx);
        let arms = || -> Result<Vec<Arm>, Unbound> {
            let mut arms = self.value_arms(&core, cx, at)?;
            // The first arm that takes a value: a literal passes its own.
            let valued = |a: &&mut Arm| !matches!(a.given, Given::Const(_));
            let first = arms.iter_mut().find(valued).filter(|_| undefined && !top);
            let first = first.filter(|a| !self.open(&a.ty, cx));
            if let Some(Arm { ty, given, .. }) = first {
                if let Given::Param(_) = given {
                    let inner = self.ty(ty, cx, at, Pos::Opt)?;
                    *given = Given::Param(quote! { Option<#inner> });
                    *ty = Type::optional(ty.clone(), false);
                }
            }
            if null && !top {
                arms.push(constant(stated.clone(), Literal::Null));
            }
            Ok(arms)
        };
        Some(arms())
    }

    /// The arms of the dictionary `over` that the template of `m` fills
    /// with `fields`, of which a binding sets the literals:
    ///
    /// * a parameter is taken as its type alone, as it is absent only to
    ///   be filled, and passed as a copy with the fields set, less those
    ///   its own setters write only that literal to;
    /// * a `let` making a dictionary to fill with literals alone is no
    ///   parameter of the binding, whose wrapper makes the object.
    ///
    /// Any other fill is an argument the binding computes
    /// ([`Gen::computed`]).
    fn filled(
        &self,
        m: &Member,
        over: &str,
        fields: &[(String, Expr)],
        whole: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Option<Vec<Arm>>, Unbound> {
        let literal = |(field, value): &(String, Expr)| match value {
            Expr::Lit(l) => Some((field.clone(), l.clone())),
            _ => None,
        };
        let literals = fields.iter().filter_map(literal);
        let mut literals: Vec<(String, Literal)> = literals.collect();
        let Some(p) = m.params.iter().find(|p| p.name == over) else {
            let Some(class) = made(m, over).filter(|_| literals.len() == fields.len()) else {
                return Ok(None);
            };
            let fill = Fill {
                made: true,
                fields: literals,
            };
            let given = Given::Filled(self.ty(&class, cx, at, Pos::Arg)?, fill);
            return Ok(Some(vec![Arm {
                given,
                ..constant(class, Literal::Null)
            }]));
        };
        let ty = match &p.ty {
            Type::Nullable(inner, _) => (**inner).clone(),
            t => t.clone(),
        };
        if let Type::Named(r) = &ty {
            if let Some((loc, TypeDecl::Class(c))) = self.symbols.resolve_decl(&r.path, cx) {
                let ccx = loc.context().with_class(c);
                literals.retain(|(field, value)| {
                    let writes =
                        |m: &&Member| matches!(m.kind, MemberKind::Set(_)) && js_name(m) == *field;
                    let only = [Expr::Lit(value.clone())];
                    let mut setters = c.members.iter().filter(writes).peekable();
                    let lone = |p: &Param| self.lone_literal(&p.ty, &ccx).as_ref() == Some(value);
                    let itself = |m: &Member| {
                        m.meta.attrs.js.args() == Some(&only[..])
                            || matches!(&m.params[..], [p] if lone(p))
                    };
                    setters.peek().is_none() || !setters.all(itself)
                });
            }
        }
        let mut arms = self.arms(&Param { ty, ..p.clone() }, whole, cx, at)?;
        for arm in arms.iter_mut().filter(|_| !literals.is_empty()) {
            if let Given::Param(rust) = &arm.given {
                let fields = literals.clone();
                arm.given = Given::Filled(
                    rust.clone(),
                    Fill {
                        made: false,
                        fields,
                    },
                );
            }
        }
        Ok(Some(arms))
    }

    /// The JS arguments of `m` as its `@js(args)` template states them:
    /// a parameter where it is named, a constant where one is written.
    /// A setter's argument is named `setter`, and its literal is a value
    /// the caller writes.
    pub(crate) fn template(
        &self,
        m: &Member,
        template: &[Expr],
        setter: Option<&str>,
        whole: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<(Vec<Position>, Passed), Unbound> {
        let mono = self.options.experimental_generic_mono;
        let param = |name: &str| m.params.iter().find(|p| p.name == name);
        // Each position that passes a parameter as itself, by its index.
        let mut passed = Vec::new();
        let computed = || "an argument the bridge computes".to_string();
        let plan = self.computed(m, cx)?.unwrap_or_default();
        // A parameter the computed arguments read stands where the first
        // of them that reads it does, and after them all otherwise.
        let mut routed = Vec::new();
        let routes = |names: Vec<String>, out: &mut Vec<Position>| -> Result<(), Unbound> {
            for name in names {
                let p = param(&name).ok_or_else(computed)?;
                let arms = match plan.copied.contains(&name) {
                    true => {
                        let ty = match &p.ty {
                            Type::Nullable(inner, _) => (**inner).clone(),
                            t => t.clone(),
                        };
                        self.arms(&Param { ty, ..p.clone() }, whole, cx, at)?
                    }
                    false => self.arms(p, whole, cx, at)?,
                };
                out.push((name, arms, false));
            }
            Ok(())
        };
        let mut out = Vec::new();
        for (i, e) in template.iter().enumerate() {
            let unnamed = setter.map_or_else(|| format!("arg{i}"), str::to_string);
            let named = |p: &Param| setter.map_or_else(|| p.name.clone(), str::to_string);
            if let Some(value) = plan.arg(i) {
                routes(plan.reads(value, &mut routed), &mut out)?;
                let arm = Arm {
                    given: Given::Computed(i),
                    ..constant(Type::Unit, Literal::Null)
                };
                out.push((unnamed, vec![arm], false));
                continue;
            }
            out.push(match e {
                Expr::Lit(Literal::Null) => {
                    let null = constant(Type::Lit(Literal::Null), Literal::Null);
                    (unnamed, vec![null], false)
                }
                Expr::Lit(l) => (
                    unnamed,
                    vec![constant(Type::Lit(l.clone()), l.clone())],
                    false,
                ),
                Expr::Undefined => {
                    let undefined = Arm {
                        given: Given::Undefined,
                        ..constant(Type::Unit, Literal::Null)
                    };
                    (unnamed, vec![undefined], false)
                }
                Expr::Spread(name) => {
                    let p = param(name).ok_or_else(computed)?;
                    // wasm-bindgen spreads any sequence under mono, and a
                    // list of `JsValue` without it.
                    let arms = match mono {
                        true => self.arms(p, whole, cx, at)?,
                        false => vec![self.arm(&p.ty, quote! { &[JsValue] }, cx)],
                    };
                    (named(p), arms, true)
                }
                Expr::Fill {
                    over: Some(over),
                    fields,
                } => {
                    let arms = self.filled(m, over, fields, whole, cx, at)?;
                    let arms = arms.ok_or_else(computed)?;
                    (param(over).map_or_else(|| over.clone(), named), arms, false)
                }
                e => {
                    let p = e.as_name().and_then(param).ok_or_else(computed)?;
                    let j = m.params.iter().position(|o| std::ptr::eq(o, p));
                    passed.extend(j.map(|j| (out.len(), j)));
                    (named(p), self.arms(p, whole, cx, at)?, false)
                }
            });
        }
        let rest = plan.routed.iter().filter(|name| !routed.contains(name));
        routes(rest.cloned().collect(), &mut out)?;
        Ok((out, passed))
    }

    /// What a binding of `m` computes of its call, `None` where the call
    /// is its parameters and constants alone:
    ///
    /// * each `let`, but one that only makes the dictionary a fill of
    ///   literals sets ([`Gen::filled`]);
    /// * each argument of the template that is an expression: a path
    ///   through a `let` or a parameter, a call, an array, a fill that
    ///   sets what isn't a literal;
    /// * the `cancel`, a method of a `let` or a parameter. One of the
    ///   call's own result, `$result`, is left out: an `async fn` import
    ///   holds no handle of it.
    ///
    /// A path names a parameter, a `let`, or a class and its constructor
    /// or a static method. A parameter is read once where a call takes
    /// it, as the binding takes it, and any number of times as the object
    /// a path or a fill reads.
    pub(crate) fn computed(
        &self,
        m: &Member,
        cx: &Context<'_>,
    ) -> Result<Option<Computed>, Unbound> {
        let js = &m.meta.attrs.js;
        let template = m.args();
        let stated = js.iter().filter_map(|e| match e {
            JsEntry::Let(name, e) => Some((name, e)),
            _ => None,
        });
        let stated: Vec<(&String, &Expr)> = stated.collect();
        let cancel = js.iter().find_map(|e| match e {
            JsEntry::Cancel(e) => Some(e),
            _ => None,
        });
        let cancel = cancel.filter(|e| !names(e, "$result"));
        let computes: Vec<(usize, &Expr)> = template
            .iter()
            .enumerate()
            .filter(|(_, e)| !passed(m, e))
            .collect();
        // A `let` only a fill of literals names is the object it makes.
        let read = |name: &str| {
            let by_let = stated.iter().any(|(_, e)| names(e, name));
            by_let
                || computes.iter().any(|(_, e)| names(e, name))
                || cancel.is_some_and(|e| names(e, name))
        };
        let filled = |name: &str| {
            let fills = |e: &Expr| matches!(e, Expr::Fill { over: Some(over), .. } if over == name);
            template.iter().any(|e| passed(m, e) && fills(e))
        };
        let lets = stated
            .iter()
            .filter(|(name, _)| read(name) || !(made(m, name).is_some() && filled(name)));
        let lets: Vec<&(&String, &Expr)> = lets.collect();
        if lets.is_empty() && computes.is_empty() && cancel.is_none() {
            return Ok(None);
        }
        let mut plan = Computed::default();
        // Each `let` in scope, with the class it is an instance of.
        let mut scope: Vec<(&str, Option<&Class>)> = Vec::new();
        for (name, e) in lets {
            let (value, class) = self.value(m, e, &scope, cx)?;
            scope.push((name.as_str(), class));
            plan.lets.push(((*name).clone(), value));
        }
        for (i, e) in computes {
            plan.args.push((i, self.value(m, e, &scope, cx)?.0));
        }
        if let Some(e) = cancel {
            let unbound = || "a `@js(cancel)` that is no method of a value".to_string();
            let Expr::Ref { path, call: None } = e else {
                return Err(unbound());
            };
            let called = Expr::Ref {
                path: path.clone(),
                call: Some(Vec::new()),
            };
            match self.value(m, &called, &scope, cx)?.0 {
                Value::Call(Callee::Method(on, name), _) => plan.cancel = Some((*on, name)),
                _ => return Err(unbound()),
            }
        }
        // How each parameter is read: as a call's argument, which takes
        // it as the binding does, or as an object.
        let mut taken: Vec<&str> = Vec::new();
        let mut held: Vec<&str> = Vec::new();
        let mut copied: Vec<String> = Vec::new();
        for v in plan.values() {
            v.walk(&mut |v| {
                let (args, rest): (&[Value], Vec<&Value>) = match v {
                    Value::Call(Callee::Method(on, _), args) => (args, vec![on]),
                    Value::Call(_, args) => (args, Vec::new()),
                    Value::Get(on, _) => (&[], vec![on]),
                    Value::Array(of) => (&[], of.iter().collect()),
                    Value::Fill(over, fields) => {
                        if let Some(Value::Param(p)) = over.as_deref() {
                            if !copied.contains(p) {
                                copied.push(p.clone());
                            }
                        }
                        let fields = fields.iter().map(|(_, v)| v);
                        (&[], over.as_deref().into_iter().chain(fields).collect())
                    }
                    _ => (&[], Vec::new()),
                };
                let param = |v: &'_ Value| match v {
                    Value::Param(p) => m.params.iter().find(|o| o.name == *p),
                    _ => None,
                };
                taken.extend(args.iter().filter_map(param).map(|p| p.name.as_str()));
                held.extend(rest.into_iter().filter_map(param).map(|p| p.name.as_str()));
            });
        }
        // A `let` or an argument that is a parameter alone reads it as an
        // object too.
        for v in plan.values() {
            if let Value::Param(p) = v {
                held.extend(
                    m.params
                        .iter()
                        .find(|o| o.name == *p)
                        .map(|p| p.name.as_str()),
                );
            }
        }
        for p in &m.params {
            let name = p.name.as_str();
            let (taken, held) = (
                taken.iter().filter(|n| **n == name).count(),
                held.iter().filter(|n| **n == name).count(),
            );
            let direct = template.iter().any(|e| passed(m, e) && names(e, name));
            if taken > 1 || taken == 1 && (held > 0 || direct) {
                return Err(format!(
                    "the parameter `{name}`, which the call's arguments read more than once"
                ));
            }
            if taken + held > 0 && !direct {
                plan.routed.push(p.name.clone());
            }
        }
        copied.retain(|p| plan.routed.contains(p));
        plan.copied = copied;
        Ok(Some(plan))
    }

    /// What a wrapper of `plan` runs before its call, and each argument
    /// it computes, by its place in the template. `slots` are the
    /// parameters of `args`, with no receiver. A throw is what `fail`
    /// says, `error` being the binding's own, and the `cancel` is stated
    /// where `cancels`: the form is one a caller drops while it pends.
    ///
    /// Every value is held as a type local to the wrapper, so an import
    /// here reaches a class by its JS name alone: it needs no binding of
    /// the class, whose constructor the output may name otherwise or not
    /// at all.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn steps(
        &self,
        plan: &Computed,
        args: &[Arg],
        slots: &[Slot],
        fail: Fail,
        cancels: bool,
        error: &TokenStream,
        declares: Declares<'_>,
    ) -> Result<(wrappers::Computed, Vec<(usize, TokenStream)>), Unbound> {
        let named = args.iter().zip(slots);
        let mut steps = Steps {
            fail,
            error,
            declares,
            slots: named.map(|(a, s)| (a.name.as_str(), s, a)).collect(),
            imports: Vec::new(),
            stmts: Vec::new(),
            lets: Vec::new(),
            objects: Vec::new(),
            reads: Vec::new(),
            made: 0,
        };
        // A computed argument is no parameter, whatever it is named.
        steps
            .slots
            .retain(|(_, _, a)| !matches!(a.arm.given, Given::Computed(_)));
        for (name, value) in &plan.lets {
            let made = steps.value(value)?;
            if matches!(value, Value::Fill(None, fields) if fields.is_empty()) {
                let object = format_ident!("__ts_gen_object{}", steps.made);
                steps.objects.push((name.clone(), object));
            }
            steps.lets.push((name.clone(), made));
        }
        let mut passed = Vec::new();
        for (place, value) in &plan.args {
            passed.push((*place, steps.value(value)?));
        }
        let held = Steps::held();
        let cancel = match plan.cancel.as_ref().filter(|_| cancels) {
            Some((on, name)) => {
                let on = steps.value(on)?;
                steps.import(
                    &None,
                    quote! {
                        #[wasm_bindgen(method, js_name = #name, catch)]
                        fn __ts_gen_cancel(this: &#held) -> Result<(), ::wasm_bindgen::JsValue>;
                    },
                );
                Some(quote! { let _ = #held::__ts_gen_cancel(#on); })
            }
            None => None,
        };
        let mut modules: Vec<Option<String>> = vec![None];
        for (module, _) in &steps.imports {
            if !modules.contains(module) {
                modules.push(module.clone());
            }
        }
        let blocks = modules.iter().map(|module| {
            let of = steps.imports.iter().filter(|(m, _)| m == module);
            let items = of.map(|(_, item)| item);
            let ty = module.is_none().then(|| quote! { type #held; });
            let at = At {
                module: module.as_deref(),
                ns: Vec::new(),
            };
            self.extern_block(&at, quote! { #ty #(#items)* })
        });
        let stmts = &steps.stmts;
        let before = quote! { #(#blocks)* #(#stmts)* };
        Ok((wrappers::Computed { before, cancel }, passed))
    }

    /// The class `t` names, written in `cx`.
    fn class_of(&self, t: &Type, cx: &Context<'_>) -> Option<&'a Class> {
        let t = match t {
            Type::Nullable(inner, _) => inner,
            t => t,
        };
        let Type::Named(r) = t else { return None };
        match self.symbols.resolve_decl(&r.path, cx)? {
            (_, TypeDecl::Class(c)) => Some(c),
            _ => None,
        }
    }

    /// The expression `e` of a call of `m` as a value, with the class it
    /// is an instance of where a path through it names a member. `scope`
    /// is the `let`s before it.
    fn value(
        &self,
        m: &Member,
        e: &Expr,
        scope: &[(&str, Option<&'a Class>)],
        cx: &Context<'_>,
    ) -> Result<(Value, Option<&'a Class>), Unbound> {
        let unbound = |what: &str| format!("{what}, which a binding doesn't compute");
        let named = |name: &str| -> Option<(Value, Option<&'a Class>)> {
            if let Some((name, class)) = scope.iter().rev().find(|(n, _)| *n == name) {
                return Some((Value::Let(name.to_string()), *class));
            }
            let p = m.params.iter().find(|p| p.name == name)?;
            Some((Value::Param(p.name.clone()), self.class_of(&p.ty, cx)))
        };
        // The JS name of the member `name` of a value's class.
        let js = |class: Option<&Class>, name: &str, is_static: bool| {
            let found = class.into_iter().flat_map(|c| &c.members).find(|m| {
                m.is_static == is_static
                    && !matches!(m.kind, MemberKind::New(_) | MemberKind::Set(_))
                    && m.kind.name() == Some(name)
            });
            found.map_or_else(|| name.to_string(), js_name)
        };
        let values = |of: &[Expr]| -> Result<Vec<Value>, Unbound> {
            (of.iter().map(|e| Ok(self.value(m, e, scope, cx)?.0))).collect()
        };
        match e {
            Expr::Lit(l) => Ok((Value::Lit(l.clone()), None)),
            Expr::Undefined => Ok((Value::Undefined, None)),
            Expr::Spread(_) => Err(unbound("a spread")),
            Expr::Array(of) => Ok((Value::Array(values(of)?), None)),
            Expr::Fill { over, fields } => {
                let over = match over {
                    Some(over) => {
                        let found = named(over).ok_or_else(|| unbound(&format!("`{over}`")))?;
                        Some(Box::new(found.0))
                    }
                    None => None,
                };
                let fields = fields
                    .iter()
                    .map(|(field, e)| Ok((field.clone(), self.value(m, e, scope, cx)?.0)));
                let fields: Result<Vec<_>, Unbound> = fields.collect();
                Ok((Value::Fill(over, fields?), None))
            }
            Expr::Ref { path, call } => {
                let written = || unbound(&format!("`{}`", path.join(".")));
                let (head, rest) = path.split_first().ok_or_else(written)?;
                if let Some((mut value, mut class)) = named(head) {
                    let (reads, method) = match call {
                        Some(_) => {
                            let (method, reads) = rest.split_last().ok_or_else(written)?;
                            (reads, Some(method))
                        }
                        None => (rest, None),
                    };
                    for name in reads {
                        let read = class.into_iter().flat_map(|c| &c.members).find(|m| {
                            !m.is_static
                                && matches!(m.kind, MemberKind::Get(_))
                                && m.kind.name() == Some(name.as_str())
                        });
                        value = Value::Get(Box::new(value), js(class, name, false));
                        class = read.and_then(|m| self.class_of(&m.result, cx));
                    }
                    return match (method, call) {
                        (Some(method), Some(args)) => {
                            let callee = Callee::Method(Box::new(value), js(class, method, false));
                            Ok((Value::Call(callee, values(args)?), None))
                        }
                        _ => Ok((value, class)),
                    };
                }
                // The longest head of the path that names a class.
                let found = (1..path.len()).rev().find_map(|n| {
                    let named = ts_gen_abi::ir::Path::new(&path[..n]);
                    match self.symbols.resolve_decl(&named, cx)? {
                        (loc, TypeDecl::Class(c)) => Some((n, loc, c)),
                        _ => None,
                    }
                });
                let (n, loc, c) = found.ok_or_else(written)?;
                let (Some(args), [name]) = (call, &path[n..]) else {
                    return Err(written());
                };
                let class = JsClass {
                    name: self.js_name(&loc),
                    ns: self.js_namespace(&At {
                        module: loc.module.as_deref(),
                        ns: loc.path[..loc.path.len() - 1]
                            .iter()
                            .map(String::as_str)
                            .collect(),
                    }),
                    module: loc.module.clone(),
                };
                if name != "new" {
                    let callee = Callee::Static(class, js(Some(c), name, true));
                    return Ok((Value::Call(callee, values(args)?), None));
                }
                // A dictionary's is the object it makes of its arguments.
                let object = c.members.iter().any(|m| {
                    matches!(m.kind, MemberKind::New(_)) && m.meta.attrs.js.object().is_some()
                });
                match (object, args.is_empty()) {
                    (true, true) => Ok((Value::Fill(None, Vec::new()), Some(c))),
                    (true, false) => Err(written()),
                    (false, _) => Ok((Value::Call(Callee::New(class), values(args)?), Some(c))),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, GenerateOptions};

    /// The bindings of `members` in a generic class `C<K>`, beside a
    /// class `A`.
    fn class(members: &str) -> String {
        let ir = format!(
            "ir 1;\nclass A {{}}\nenum StrOrA {{ Text(str); A(A); }}\nclass C<K> {{ {members} }}"
        );
        rust(&ir, &GenerateOptions::new()).replace("<K: ::wasm_bindgen::JsGeneric>", "")
    }

    #[track_caller]
    fn has(out: &str, item: &str) {
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat(out).contains(&flat(item)), "no `{item}` in:\n{out}");
    }

    /// The bindings of `members`, beside what a cancellable call names.
    fn cancellable(members: &str, options: &GenerateOptions) -> String {
        let ir = format!(
            "ir 1;\nclass AbortSignal {{ static any(signals: arr<AbortSignal>): AbortSignal throws; }}\n\
             class AbortController {{ new() throws; get signal(): AbortSignal; abort() throws; }}\n\
             interface Options {{ @js(object) new(); get signal(): AbortSignal?; set signal(value: AbortSignal); }}\n\
             class Job {{ new(input: JobInput) throws; get signal(): AbortSignal; }}\n\
             enum JobInput {{ Job(Job); Str(str); }}\n{members}"
        );
        assert_eq!(crate::warnings(&ir, options), "");
        rust(&ir, options)
    }

    const WAIT: &str = "@js(args = (ms, options? { signal = AbortSignal.any([options.signal, ctl.signal]) }), let ctl = AbortController.new(), cancel = ctl.abort)\nwait(ms: f64, options: Options?): future<str>;";
    const RUN: &str = "@js(args = (job, { signal = AbortSignal.any([job.signal, ctl.signal]) }), let job = Job.new(input), let ctl = AbortController.new(), cancel = ctl.abort)\nrun(input: JobInput): future<str>;";

    #[test]
    fn a_cancellable_call_is_a_wrapper_computing_its_arguments() {
        let out = cancellable(WAIT, &GenerateOptions::new());
        // The import takes what the wrapper computes, and the wrapper the
        // dictionary, as its type alone.
        has(
            &out,
            "async fn __wait(ms: f64, arg1: &::wasm_bindgen::JsValue) -> Result<String, JsValue>;",
        );
        has(
            &out,
            "pub async fn wait(ms: f64, options: &Options) -> Result<String, JsValue> {",
        );
        has(&out, "#[wasm_bindgen(constructor, js_class = \"AbortController\", catch)] fn __ts_gen_new1() -> Result<__TsGenJs, JsValue>;");
        has(
            &out,
            "#[wasm_bindgen(js_namespace = \"AbortSignal\", js_name = \"any\", catch)]",
        );
        // The caller's dictionary is copied, and the copy passed.
        has(&out, "::js_sys::Object::assign( &::js_sys::Object::new(),");
        has(&out, "__wait( ms, ::wasm_bindgen::JsCast::unchecked_ref::<__TsGenJs>(&__ts_gen_object3), ) .await;");
    }

    #[test]
    fn only_a_dropped_future_runs_the_cancel() {
        let out = cancellable(WAIT, &GenerateOptions::new());
        let (awaited, promise) = out.split_once("pub fn wait_promise").expect("both forms");
        has(awaited, "#[wasm_bindgen(method, js_name = \"abort\", catch)] fn __ts_gen_cancel(this: &__TsGenJs)");
        has(awaited, "let mut __ts_gen_pending = __TsGenPending(Some(|| { let _ = __TsGenJs::__ts_gen_cancel(&__ts_gen_value2); }));");
        has(awaited, "__ts_gen_pending.0 = None; __ts_gen_settled");
        // The promise's form joins the signals and states no cancel.
        has(promise, "js_name = \"any\"");
        assert!(!promise.contains("__ts_gen_cancel"), "{promise}");
        assert!(!promise.contains("__TsGenPending"), "{promise}");
        let options = GenerateOptions::new().promise_returns(crate::PromiseReturns::Promise);
        let out = cancellable(WAIT, &options);
        has(
            &out,
            "pub fn wait(ms: f64, options: &Options) -> Promise<String> {",
        );
        assert!(!out.contains("__ts_gen_cancel"), "{out}");
    }

    #[test]
    fn a_step_that_throws_fails_as_its_binding_does() {
        let out = cancellable(RUN, &GenerateOptions::new());
        let (awaited, promise) = out.split_once("pub fn run_promise").expect("both forms");
        has(awaited, "= __TsGenJs::__ts_gen_new1(input)?;");
        has(promise, "match __TsGenJs::__ts_gen_new1(input) { Ok(value) => value, Err(thrown) => { return ::wasm_bindgen::JsCast::unchecked_into(");
        has(promise, ">::reject(&thrown))");
        let options = GenerateOptions::new().error_type("crate::Error");
        let out = cancellable(RUN, &options);
        has(
            &out,
            "fn __ts_gen_new1(input: &Job) -> Result<__TsGenJs, crate::Error>;",
        );
    }

    #[test]
    fn a_parameter_a_step_takes_is_taken_arm_by_arm() {
        let out = cancellable(RUN, &GenerateOptions::new());
        // Each arm constructs with its own argument, and the import is
        // passed the job made.
        has(
            &out,
            "pub async fn run(input: &Job) -> Result<String, JsValue> {",
        );
        has(&out, "#[wasm_bindgen(constructor, js_class = \"Job\", catch)] fn __ts_gen_new1(input: &Job) -> Result<__TsGenJs, JsValue>;");
        has(
            &out,
            "pub async fn run_with_str(input: &str) -> Result<String, JsValue> {",
        );
        has(&out, "#[wasm_bindgen(constructor, js_class = \"Job\", catch)] fn __ts_gen_new1(input: &str) -> Result<__TsGenJs, JsValue>;");
        has(&out, "async fn __run_with_str( arg0: &::wasm_bindgen::JsValue, arg1: &::wasm_bindgen::JsValue, ) -> Result<String, JsValue>;");
    }

    #[test]
    fn a_let_that_makes_the_dictionary_is_filled_as_it_is() {
        let ir = "@js(args = (ms, options? { signal = ctl.signal }), let options = Options.new(), let ctl = AbortController.new(), cancel = ctl.abort)\nwait(ms: f64): future<str>;";
        let out = cancellable(ir, &GenerateOptions::new());
        has(
            &out,
            "pub async fn wait(ms: f64) -> Result<String, JsValue> {",
        );
        has(&out, "let __ts_gen_object1 = ::js_sys::Object::new();");
        assert!(!out.contains("Object::assign"), "{out}");
    }

    #[test]
    fn a_cancel_of_the_result_binds_nothing() {
        let ir = "class Task { cancel() throws; }\n@js(cancel = $result.cancel)\nstart(ms: f64): future<Task>;";
        let out = cancellable(ir, &GenerateOptions::new());
        has(
            &out,
            "pub async fn start(ms: f64) -> Result<Task, JsValue>;",
        );
    }

    #[test]
    fn a_step_no_binding_computes_leaves_the_member_unbound() {
        let ir = "ir 1;\nclass AbortController { new() throws; abort() throws; }\n@js(args = (ms, ...rest), let ctl = AbortController.new(rest), cancel = ctl.abort)\nwait(ms: f64, ...rest: arr<f64>): future<str>;";
        let warned = crate::warnings(ir, &GenerateOptions::new());
        assert!(warned.contains("wait"), "{warned}");
        assert!(!rust(ir, &GenerateOptions::new()).contains("fn wait"));
    }

    #[test]
    fn a_null_arm_is_a_wrapper_passing_null() {
        let out = class("f(a: A!);");
        has(&out, "pub fn f(this: &C<K>, a: &A);");
        has(&out, "#[wasm_bindgen(method, js_name = \"f\")] fn __f_with_null(this: &C<K>, a: &::wasm_bindgen::JsValue);");
        has(
            &out,
            "pub fn f_with_null(&self) { self.__f_with_null(&::wasm_bindgen::JsValue::NULL) }",
        );
    }

    #[test]
    fn a_lookup_has_the_empties_of_the_type_it_states() {
        let ir = "ir 1;\nclass A {}\ninterface N { get a(): A!; get b(): A?; }\nput<K in keyof N>(key: K, value: N[K] = A!);\nplain(key: str, value: A!);\nopt<K in keyof N>(key: K, value: N[K] = A?!, last: f64);";
        let out = rust(ir, &GenerateOptions::new());
        let warned = crate::warnings(ir, &GenerateOptions::new());
        assert_eq!(warned, "", "{out}");
        has(&out, "pub fn plain(key: &str, value: &A);");
        has(&out, "pub fn put(key: &str, value: &A);");
        has(&out, "#[wasm_bindgen(js_name = \"put\")] fn __put_with_null(key: &str, value: &::wasm_bindgen::JsValue);");
        has(
            &out,
            "pub fn put_with_null(key: &str) { __put_with_null(key, &::wasm_bindgen::JsValue::NULL) }",
        );
        has(&out, "pub fn opt(key: &str, value: Option<&A>, last: f64);");
        has(&out, "pub fn opt_with_null(key: &str, last: f64)");
    }

    #[test]
    fn several_null_arms_are_named_by_parameter_after_the_values() {
        let out = class("f(a: A!, b: A!);");
        let names: Vec<&str> = out
            .lines()
            .filter_map(|l| l.trim().strip_prefix("pub fn "))
            .filter_map(|l| l.split('(').next())
            .collect();
        let expected = [
            "f",
            "f_with_b_null",
            "f_with_a_null",
            "f_with_a_null_and_b_null",
        ];
        assert_eq!(names, expected, "{out}");
    }

    #[test]
    fn a_null_arm_is_named_by_its_parameter_cased() {
        let out = class("f(firstOne: A!, secondOne: A!);");
        has(
            &out,
            "pub fn f_with_first_one_null_and_second_one_null(&self)",
        );
    }

    #[test]
    fn an_optional_another_argument_follows_is_an_option() {
        let out = class("f(a: A?, b: f64); g(a: A?!, b: f64); h(a: str?, b: arr<f64>?, c: f64);");
        has(&out, "pub fn f(this: &C<K>, a: Option<&A>, b: f64);");
        has(&out, "pub fn g(this: &C<K>, a: Option<&A>, b: f64);");
        has(&out, "pub fn g_with_null(&self, b: f64)");
        has(
            &out,
            "a: Option<&str>, #[wasm_bindgen(slice = \"array\")] b: Option<&[f64]>, c: f64",
        );
    }

    #[test]
    fn only_the_first_arm_of_a_union_is_an_option() {
        let out = class("f(a: StrOrA?, b: f64);");
        has(&out, "pub fn f(this: &C<K>, a: Option<&str>, b: f64);");
        has(&out, "pub fn f_with_a(this: &C<K>, a: &A, b: f64);");
    }

    #[test]
    fn a_type_parameter_and_any_hold_their_own_empties() {
        let out = class("f(a: K?, b: Any?!, c: f64);");
        has(&out, "pub fn f(this: &C<K>, a: &K, b: &JsValue, c: f64);");
        assert!(!out.contains("with_null"), "{out}");
    }

    #[test]
    fn a_setter_has_a_null_arm() {
        let out = class("set s(value: A!); @js(name = \"t\", args = (null)) set tNull();");
        has(&out, "pub fn set_s(this: &C<K>, val: &A);");
        has(&out, "#[wasm_bindgen(method, setter, js_name = \"s\")] fn __set_s_with_null(this: &C<K>, val: &::wasm_bindgen::JsValue);");
        has(&out, "pub fn set_s_with_null(&self)");
        has(
            &out,
            "#[wasm_bindgen(method, setter, js_name = \"t\")] fn __set_t_with_null(",
        );
        has(&out, "pub fn set_t_with_null(&self)");
    }

    #[test]
    fn a_binding_of_nulls_alone_never_takes_the_bare_name() {
        let out = class("@js(args = (null)) f(); @js(args = (null, null)) g();");
        has(&out, "pub fn f_with_null(&self)");
        has(&out, "pub fn g_with_arg0_null_and_arg1_null(&self)");
    }

    #[test]
    fn a_template_orders_the_arguments_and_passes_its_constants() {
        let out =
            class("@js(args = (b, a)) f(a: str, b: A); @js(args = (\"x\", a, 5, true)) g(a: str);");
        has(&out, "pub fn f(this: &C<K>, b: &A, a: &str);");
        has(
            &out,
            "fn __g(this: &C<K>, arg0: &str, a: &str, arg2: f64, arg3: bool);",
        );
        has(
            &out,
            "pub fn g(&self, a: &str) { self.__g(\"x\", a, 5.0, true) }",
        );
    }

    #[test]
    fn a_string_constant_is_any_string_to_a_mono_import() {
        let ir = "ir 1;\nclass C { @js(args = (\"x\", 5)) g(); }";
        let out = rust(ir, &GenerateOptions::new().experimental_generic_mono(true));
        has(
            &out,
            "fn __g(this: &C, arg0: impl ::wasm_bindgen::JsStringLike, arg1: f64);",
        );
        has(&out, "pub fn g(&self) { self.__g(\"x\", 5.0) }");
    }

    #[test]
    fn a_literal_names_its_overload_beside_another() {
        let out =
            class("@js(name = \"f\", args = (a, \"json\")) fJson(a: str): Any; f(a: str): str;");
        has(&out, "pub fn f(this: &C<K>, a: &str) -> String;");
        has(
            &out,
            "pub fn f_json(&self, a: &str) -> JsValue { self.__f_json(a, \"json\") }",
        );
    }

    /// The bindings of `members` in a class `C`, beside a dictionary `D`
    /// whose `mode` only its constructor writes.
    fn filling(members: &str) -> String {
        let d = "interface D { @js(object) new(); set type(value: str); \
                 @js(name = \"mode\", args = (\"m\")) set modeM(); }";
        let ir = format!("ir 1;\n{d}\nclass C {{ {members} }}");
        rust(&ir, &GenerateOptions::new())
    }

    #[test]
    fn a_fill_sets_its_literals_on_a_copy_of_the_dictionary() {
        let out = filling(
            "f(a: str); @js(name = \"f\", args = (a, o? { type = \"text\", n = 1 })) \
             fText(a: str, o: D?);",
        );
        has(&out, "fn __f_text_with_o(this: &C, a: &str, o: &D);");
        has(
            &out,
            "pub fn f_text_with_o(&self, a: &str, o: &D) { \
             let o: ::js_sys::Object = ::js_sys::Object::assign( \
             &::js_sys::Object::new(), ::wasm_bindgen::JsCast::unchecked_ref(o), );",
        );
        has(
            &out,
            "&::js_sys::JsString::from(\"type\"), &::wasm_bindgen::JsValue::from_str(\"text\"),",
        );
        has(
            &out,
            "&::js_sys::JsString::from(\"n\"), &::wasm_bindgen::JsValue::from_f64(1.0),",
        );
        has(
            &out,
            "self.__f_text_with_o(a, ::wasm_bindgen::JsCast::unchecked_ref(&o))",
        );
    }

    #[test]
    fn a_fill_of_a_let_is_a_dictionary_the_wrapper_makes() {
        let out = filling(
            "f(); @js(name = \"f\", args = (o? { type = \"b\" }), let o = D.new()) fB(); \
             @js(args = (o? { type = \"b\" }), let o = D.new()) new b();",
        );
        has(
            &out,
            "#[wasm_bindgen(method, js_name = \"f\")] fn __f_b(this: &C, o: &D);",
        );
        has(&out, "pub fn f_b(&self) { let o = ::js_sys::Object::new();");
        // A constructor named for its constant is `new` with that constant.
        has(&out, "#[wasm_bindgen(constructor)] fn __new(o: &D) -> C;");
        has(&out, "pub fn new() -> C { let o = ::js_sys::Object::new();");
    }

    #[test]
    fn a_fill_the_dictionary_s_setters_write_leaves_the_parameter_as_it_is() {
        let out = filling("@js(args = (d? { mode = \"m\" })) f(d: D?);");
        has(&out, "pub fn f(this: &C, d: &D);");
    }

    #[test]
    fn a_fill_of_what_the_call_makes_is_computed() {
        // `o` is made for the call alone, and `d` is the caller's.
        let out = filling(
            "@js(args = (d? { s = c.s }), let c = D.new()) g(d: D?); \
             @js(args = (a, o? { s = c.s }), let o = D.new(), let c = D.new()) h(a: str);",
        );
        has(&out, "fn __g(this: &C, arg0: &::wasm_bindgen::JsValue);");
        has(&out, "pub fn g(&self, d: &D) {");
        has(
            &out,
            "fn __h(this: &C, a: &str, arg1: &::wasm_bindgen::JsValue);",
        );
        has(&out, "pub fn h(&self, a: &str) {");
    }

    #[test]
    fn a_spread_is_variadic() {
        let out = class("f(a: str, ...rest: arr<str>);");
        has(
            &out,
            "#[wasm_bindgen(method, variadic)] pub fn f(this: &C<K>, a: &str, rest: &[JsValue]);",
        );
        // Beside the list it spreads it has no name of its own.
        let out = class("g(v: arr<str>); g(...v: arr<str>);");
        has(&out, "pub fn g(this: &C<K>, v: &[String]);");
        has(&out, "pub fn g_2(this: &C<K>, v: &[JsValue]);");
    }

    #[test]
    fn a_setter_literal_is_a_constant() {
        let out = class("@js(name = \"s\", args = (true)) set sTrue();");
        has(&out, "fn __set_s(this: &C<K>, val: bool);");
        has(&out, "pub fn set_s(&self) {");
    }

    #[test]
    fn a_setter_s_parameter_a_template_names_binds_as_one_it_doesnt() {
        let ir = "ir 1;\nenum E { A(i8); @js(\"x\") B; }\n\
                  interface I { set a(p: E); @js(args = (p)) set b(p: E); }";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub fn set_a(this: &I, val: i8);");
        has(&out, "pub fn set_a_x(&self) {");
        has(&out, "pub fn set_b(this: &I, val: i8);");
        has(&out, "pub fn set_b_x(&self) {");
        assert!(!out.contains("&E"), "{out}");
    }

    #[test]
    fn an_undefined_argument_is_passed_by_the_wrapper() {
        let ir = "ir 1;\nclass A {}\nclass C {\n  @js(args = (a, undefined, b)) f(a: str, b: A);\n  @js(args = (a, undefined, 1)) g(a: str);\n}\n@js(args = (a, undefined, c)) free(a: A, c: A);";
        let ir = ts_gen_abi::text::parse(ir).unwrap();
        let (out, diagnostics) =
            crate::generate_from_ir(ir, None, |_| {}, &GenerateOptions::new()).unwrap();
        assert!(
            diagnostics.warnings.is_empty(),
            "{:?}",
            diagnostics.warnings
        );
        has(
            &out,
            "fn __f(this: &C, a: &str, arg1: &::wasm_bindgen::JsValue, b: &A);",
        );
        has(
            &out,
            "pub fn f(&self, a: &str, b: &A) {\n        self.__f(a, &::wasm_bindgen::JsValue::UNDEFINED, b)\n    }",
        );
        has(
            &out,
            "pub fn g(&self, a: &str) {\n        self.__g(a, &::wasm_bindgen::JsValue::UNDEFINED, 1.0)\n    }",
        );
        has(
            &out,
            "pub fn free(a: &A, c: &A) {\n    __free(a, &::wasm_bindgen::JsValue::UNDEFINED, c)\n}",
        );
    }

    #[test]
    fn forms_without_a_binding_are_skipped() {
        let ir = "ir 1;\nclass A {}\nclass C {\n  @js(symbol = toStringTag) get tag(): str;\n  @js(this = a) g(a: A);\n  @js(let x = 1) h();\n}";
        let ir = ts_gen_abi::text::parse(ir).unwrap();
        let (out, diagnostics) =
            crate::generate_from_ir(ir, None, |_| {}, &GenerateOptions::new()).unwrap();
        let said = diagnostics.warnings.join("\n");
        assert!(
            said.contains("`C.g`: no binding for `@js(this)`; skipped"),
            "{said}"
        );
        assert!(!said.contains("C.tag"), "{said}");
        assert!(!out.contains("fn g("));
        assert!(!out.contains("fn tag("), "{out}");
        // A `let` is what the wrapper makes before the call.
        assert!(out.contains("fn __h(this: &C);"), "{out}");
        assert!(out.contains("pub fn h(&self) {"), "{out}");
    }

    #[test]
    fn a_constructor_variable_is_bound_where_the_variable_is() {
        let ir = "ir 1;\nnamespace N { interface Stub<T> { @js(new = N.Wrap) new(value: T) throws; @js(new = N.Wrap) new(value: T, n: f64) throws; @js(new = N.Wrap2) new wrap2() throws; } }";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "#[wasm_bindgen(constructor, js_class = \"Wrap\", js_namespace = \"N\", catch)] pub fn new<T: ::wasm_bindgen::JsGeneric>(value: &T) -> Result<Stub<T>, JsValue>;");
        has(&out, "js_name = \"Wrap\"");
        has(&out, "pub fn new_with_n<T: ::wasm_bindgen::JsGeneric>(");
        has(&out, "js_name = \"Wrap2\"");
        has(
            &out,
            "pub fn wrap2<T: ::wasm_bindgen::JsGeneric>() -> Result<Stub<T>, JsValue>;",
        );
    }

    #[test]
    fn a_constructor_variable_beside_a_member_new_is_named_for_the_variable() {
        let ir = "ir 1;\ninterface CapNew { New(); @js(new = CN) new(); }";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "#[wasm_bindgen(method, js_name = \"New\")] pub fn new(this: &CapNew);",
        );
        has(&out, "#[wasm_bindgen(constructor, js_class = \"CN\", js_name = \"CN\")] pub fn cn() -> CapNew;");
    }

    #[test]
    fn a_variable_is_a_getter_and_a_setter() {
        let out = rust(
            "ir 1;\nget v(): f64;\nset v(value: f64);",
            &GenerateOptions::new(),
        );
        has(&out, "#[wasm_bindgen(getter)] pub fn v() -> f64;");
        has(&out, "#[wasm_bindgen(setter)] pub fn set_v(val: f64);");
        assert!(!out.contains("static"), "{out}");
    }

    #[test]
    fn a_wrapper_states_its_type_s_parameter_once() {
        let out = rust(
            "ir 1;\nclass Boxed<T = Any> { static from<T>(value: T!): Boxed<T>; }",
            &GenerateOptions::new(),
        );
        has(&out, "impl<T: ::wasm_bindgen::JsGeneric> Boxed<T> {\n    pub fn from_with_null_typed() -> Boxed<T> {");
    }
}
