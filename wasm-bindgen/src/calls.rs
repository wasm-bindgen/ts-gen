//! The JS call a member makes: its `@js` entries, the constants its
//! `@js(args)` template passes, and the empties of its parameters.
//!
//! An argument the caller doesn't give is an arm of the variant
//! pipeline ([`crate::overloads`]) holding a constant: the `null` of a
//! `T!` parameter, a literal of the template. An `undefined` that can't
//! be omitted is the `Option` of a parameter's first arm.

use proc_macro2::TokenStream;
use quote::quote;
use ts_gen_abi::ir::{
    Base, Class, Expr, JsEntries, JsEntry, Literal, Member, MemberKind, Param, Type,
};
use ts_gen_abi::resolve::{Context, TypeDecl};

use crate::callables::Owner;
use crate::names::{cased, At};
use crate::naming::{rustify, Kind};
use crate::overloads::{Arg, Arm, Given, Variant};
use crate::scopes::{Naming, Scope};
use crate::types::{Pos, Unbound};
use crate::wrappers::Fill;
use crate::Gen;

/// One JS argument of a call: its name, its arms, and whether it is
/// spread.
pub(crate) type Position = (String, Vec<Arm>, bool);

/// Each position that passes a parameter as itself, with the parameter's
/// index.
pub(crate) type Passed = Vec<(usize, usize)>;

/// Whether the bindings state the entry `e`. A `let` and a `cancel` are
/// the bridge's own, which a call through wasm-bindgen does without, and
/// an `optional` method is bound as any other: its call throws where the
/// object has none.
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
    ///   parameter of the binding, whose wrapper makes the object;
    /// * any other `let` is the bridge's, and `None`.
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
            let class = m.meta.attrs.js.iter().find_map(|e| match e {
                JsEntry::Let(name, Expr::Ref { path, call }) if name == over => {
                    let (new, class) = path.split_last()?;
                    let made = new == "new" && call.as_ref().is_some_and(|args| args.is_empty());
                    (made && !class.is_empty()).then(|| Type::named(class))
                }
                _ => None,
            });
            let Some(class) = class.filter(|_| literals.len() == fields.len()) else {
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
        let mut out = Vec::new();
        for (i, e) in template.iter().enumerate() {
            let unnamed = setter.map_or_else(|| format!("arg{i}"), str::to_string);
            let named = |p: &Param| setter.map_or_else(|| p.name.clone(), str::to_string);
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
                } => match self.filled(m, over, fields, whole, cx, at)? {
                    Some(arms) => (param(over).map_or_else(|| over.clone(), named), arms, false),
                    // An object the bridge makes and fills with what it
                    // computes, which a binding doesn't pass.
                    None => continue,
                },
                e => {
                    let p = e.as_name().and_then(param).ok_or_else(computed)?;
                    let j = m.params.iter().position(|o| std::ptr::eq(o, p));
                    passed.extend(j.map(|j| (out.len(), j)));
                    (named(p), self.arms(p, whole, cx, at)?, false)
                }
            });
        }
        Ok((out, passed))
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
    fn a_fill_the_binding_does_not_set_leaves_the_parameter_or_the_argument_out() {
        // What the dictionary's setters write themselves, and what the
        // bridge computes: `o` is made for the call alone.
        let out = filling(
            "@js(args = (d? { mode = \"m\" })) f(d: D?); @js(args = (d? { s = c.s })) g(d: D?); \
             @js(args = (a, o? { s = c.s }), let o = D.new()) h(a: str);",
        );
        has(&out, "pub fn f(this: &C, d: &D);");
        has(&out, "pub fn g(this: &C, d: &D);");
        has(&out, "pub fn h(this: &C, a: &str);");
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
        assert!(out.contains("pub fn h(this: &C);"), "{out}");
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
