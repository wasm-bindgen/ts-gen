//! `ts-gen-wasm-bindgen`: generate `wasm-bindgen` Rust bindings from the
//! ts-gen IR.
//!
//! The entry point is [`generate_from_ir`], which takes an IR (`ts-gen`
//! lowers `.d.ts` files to one, against [`ts_gen_abi::STD_IR`]) and
//! produces formatted Rust source code as a string.

mod aliases;
mod buffers;
mod callables;
mod calls;
mod decls;
mod dictionaries;
mod enums;
mod errors;
mod externals;
mod families;
mod gates;
mod generics;
mod keyed;
mod names;
mod naming;
mod overloads;
mod scopes;
mod sequences;
mod structs;
mod types;
mod unions;
mod wrappers;

use std::cell::RefCell;

use ts_gen_abi::ir::{Decl, Ir};
use ts_gen_abi::resolve::Symbols;
use ts_gen_abi::surface::{Root, Surface};

pub use externals::ExternalMap;

/// How a `Promise<T>`-returning method or function is bound.
///
/// An `async fn` import calls JS when it is first polled. A sync binding
/// returning the promise starts the call at once, so the promise can be
/// handed on (`ctx.wait_until(..)`, `Promise::race`) or awaited later.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PromiseReturns {
    /// An `async fn name()` beside a sync `name_promise()` returning the
    /// promise.
    #[default]
    Both,
    /// One sync `name()` returning `Promise<T, E>`, started at the call. A
    /// synchronous throw is its rejection.
    Promise,
    /// Only the `async fn name()`.
    Async,
}

/// Options for controlling code generation output.
#[derive(Debug, Clone, Default)]
pub struct GenerateOptions {
    /// Rust path of the default error type for fallible bindings
    /// (`@throws`-less callables that catch JS exceptions); `None`
    /// means wasm-bindgen's `JsValue`. Bindings whose `@throws`
    /// JSDoc names a specific type still use that type.
    ///
    /// wasm-bindgen's `catch` lowers to `take_last_exception()?`, so
    /// any type implementing `From<JsValue>` works here: a project's
    /// own error enum, or `::js_sys::Error` for the typed `Error`
    /// API (`message`, `name`, `cause`, …). The trade-off with a
    /// `js_sys` class is that JS code throwing a non-Error value
    /// (`throw "oops"`) is an unchecked cast at the FFI boundary.
    error_type: Option<String>,

    /// How promise returns are bound (see [`PromiseReturns`]).
    promise_returns: PromiseReturns,

    /// Name of a generated error enum collecting every type named in a
    /// `@throws` across the output, with `From<JsValue>` dispatching by
    /// `instanceof` (most derived class first) and an `Other(JsValue)`
    /// fallback. When set, every `@throws`-typed binding returns
    /// `Result<T, ThisEnum>` — a union keeps its members instead of
    /// collapsing to the LUB, and a single type routes through the same
    /// enum so callers have one `?`-able type. Untyped bindings keep the
    /// `error_type` default. `None` keeps the LUB lowering.
    error_enum: Option<String>,

    /// Opt generic imports into wasm-bindgen's experimental
    /// per-monomorphization codegen. Type parameters are emitted without
    /// `JsGeneric` bounds and cross the ABI at their concrete Rust types.
    experimental_generic_mono: bool,

    /// The output surface: the roots whose declarations are emitted. The
    /// IR still defines the *type universe* for resolution; the roots only
    /// select what gets emitted as public Rust code.
    ///
    /// * Empty → implicit default: emit the IR's globals. No `module`
    ///   block's declarations are emitted.
    /// * Non-empty → authoritative: emit exactly what the roots hold, and
    ///   the types their signatures reach. Each module is
    ///   emitted in a `pub mod` named by its specifier (`node:fs` →
    ///   `node::fs`), except the `--lib-name` module, which is emitted
    ///   at the top level.
    ///
    /// A module that is fully covered by `--external` is always
    /// suppressed from emission regardless of its presence here.
    roots: Vec<Root>,

    /// Gate each item on the cargo features its declarations state with
    /// `@feature`, and on those of every item it names. Off, a feature
    /// states nothing: a crate that declares no features of its own
    /// compiles every binding.
    features: bool,

    /// Format the output in process, with `prettyplease`, and not with a
    /// `rustfmt` process.
    in_process_format: bool,
}

impl GenerateOptions {
    /// Create code-generation options with the default behavior.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the default error type for fallible bindings to a Rust path
    /// such as `crate::Error`. The type must implement `From<JsValue>`.
    pub fn error_type(mut self, path: impl Into<String>) -> Self {
        self.error_type = Some(path.into());
        self
    }

    /// Shorthand for [`error_type`](Self::error_type) with
    /// `::js_sys::Error`; `false` restores the `JsValue` default.
    pub fn errors_as_error(mut self, enabled: bool) -> Self {
        self.error_type = enabled.then(|| "::js_sys::Error".to_string());
        self
    }

    /// Choose how promise returns are bound.
    pub fn promise_returns(mut self, mode: PromiseReturns) -> Self {
        self.promise_returns = mode;
        self
    }

    /// Generate an enum of this name over every `@throws` type and
    /// return it from every `@throws`-typed binding.
    pub fn error_enum(mut self, name: impl Into<String>) -> Self {
        self.error_enum = Some(name.into());
        self
    }

    /// Configure wasm-bindgen's experimental per-monomorphization codegen.
    pub fn experimental_generic_mono(mut self, enabled: bool) -> Self {
        self.experimental_generic_mono = enabled;
        self
    }

    /// Configure whether items are gated on the cargo features their
    /// declarations state. The `[features]` table the gates are written
    /// against is [`Generated::features`].
    pub fn features(mut self, enabled: bool) -> Self {
        self.features = enabled;
        self
    }

    /// Configure whether the output is formatted by `rustfmt`, a process
    /// per output. Off, `prettyplease` formats it in process, as it does
    /// where there is no `rustfmt`: the same items, laid out differently.
    pub fn rustfmt(mut self, enabled: bool) -> Self {
        self.in_process_format = !enabled;
        self
    }

    /// Select the roots emitted as public Rust code.
    pub fn roots(mut self, roots: Vec<Root>) -> Self {
        self.roots = roots;
        self
    }
}

/// What a generation makes.
#[derive(Clone, Debug)]
pub struct Generated {
    /// The Rust source.
    pub rust: String,
    /// The `[features]` table of a `Cargo.toml` the gates of
    /// [`GenerateOptions::features`] are written against, in the order of
    /// its names: `None` without them.
    pub features: Option<String>,
    pub diagnostics: Diagnostics,
}

/// The warnings a generation reports.
#[derive(Clone, Debug, Default)]
pub struct Diagnostics {
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

impl Diagnostics {
    pub(crate) fn warn(&mut self, message: impl Into<String>) {
        let message = message.into();
        if !self.warnings.contains(&message) {
            self.warnings.push(message);
        }
    }

    /// Print the warnings to stderr.
    pub fn emit(&self) {
        for w in &self.warnings {
            eprintln!("[ts-gen warning]: {w}");
        }
        for e in &self.errors {
            eprintln!("[ts-gen error]: {e}");
        }
    }
}

/// Format Rust source via `rustfmt`.
///
/// Falls back to `prettyplease` if `rustfmt` is not available.
fn rustfmt(file: &syn::File) -> anyhow::Result<String> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let code = quote::ToTokens::to_token_stream(file).to_string();
    let mut child = match Command::new("rustfmt")
        .arg("--edition=2021")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return Ok(prettyplease::unparse(file)),
    };

    child.stdin.take().unwrap().write_all(code.as_bytes())?;

    let output = child.wait_with_output()?;
    if output.status.success() {
        Ok(String::from_utf8(output.stdout)?)
    } else {
        Ok(prettyplease::unparse(file))
    }
}

/// The JS standard library as a lib IR.
fn std_ir() -> &'static Ir {
    static STD: std::sync::OnceLock<Ir> = std::sync::OnceLock::new();
    STD.get_or_init(|| ts_gen_abi::text::parse(ts_gen_abi::STD_IR).expect("the std lib IR parses"))
}

/// What every emitter reads: the IR with its scope analysis and surface,
/// and the generation's settings.
pub(crate) struct Gen<'a> {
    pub(crate) symbols: Symbols<'a>,
    pub(crate) surface: Surface,
    pub(crate) options: &'a GenerateOptions,
    pub(crate) externals: ExternalMap,
    pub(crate) lib_name: Option<&'a str>,
    /// The `module` blocks `--external` covers whole, which another crate
    /// declares.
    pub(crate) externalised: std::collections::HashSet<String>,
    /// The enum of a `buffer`, once one is read.
    pub(crate) unions: RefCell<unions::Table>,
    /// Whether each alias asked of reaches itself.
    pub(crate) recursive: RefCell<std::collections::HashMap<ts_gen_abi::resolve::Location, bool>>,
    pub(crate) names: scopes::Names,
    /// The enums standing for one literal each.
    pub(crate) literals: std::collections::HashSet<ts_gen_abi::resolve::Location>,
    /// The enums read as their arms.
    pub(crate) reading: RefCell<enums::Readings>,
    /// The enums the program can hold a value of.
    pub(crate) held: std::collections::HashSet<ts_gen_abi::resolve::Location>,
    /// Whether the IR is a lib, whose every enum a program over it can
    /// hold.
    pub(crate) lib: bool,
    pub(crate) families: families::Families<'a>,
    pub(crate) keyed: keyed::Keyed<'a>,
    /// The external types named bare, each with the path its `use` names.
    pub(crate) uses: RefCell<std::collections::BTreeMap<String, String>>,
    /// Whether a binding reads a `buffer` result as its bytes.
    pub(crate) reads_bytes: std::cell::Cell<bool>,
    /// The member whose overloads are being bound, as a warning names it.
    pub(crate) site: RefCell<Option<String>>,
    /// Whether an item of the output is `#[deprecated]`.
    pub(crate) deprecates: std::cell::Cell<bool>,
    /// The `type interface`s declared, each by the module the output
    /// declares it in and its name there.
    pub(crate) maps: RefCell<Vec<(Vec<String>, String)>>,
    /// Which type of a struct a path to one names, where a wrapper
    /// converts between the two: none anywhere else.
    pub(crate) side: std::cell::Cell<Option<structs::Side>>,
    /// Why each struct asked of has no binding, if it has none.
    pub(crate) unbound_structs:
        RefCell<std::collections::HashMap<ts_gen_abi::resolve::Location, Option<String>>>,
    diagnostics: RefCell<Diagnostics>,
}

impl Gen<'_> {
    pub(crate) fn warn(&self, message: impl Into<String>) {
        self.diagnostics.borrow_mut().warn(message);
    }

    /// What `bind` makes, less the warnings, the errors and the imports
    /// of one that made nothing: they describe no binding.
    pub(crate) fn bound<T>(
        &self,
        bind: impl FnOnce() -> Result<T, types::Unbound>,
    ) -> Result<T, types::Unbound> {
        let said = |d: &Diagnostics| (d.warnings.len(), d.errors.len());
        let (warnings, errors) = said(&self.diagnostics.borrow());
        let uses = self.uses.borrow().clone();
        let made = bind();
        if made.is_err() {
            let mut diagnostics = self.diagnostics.borrow_mut();
            diagnostics.warnings.truncate(warnings);
            diagnostics.errors.truncate(errors);
            *self.uses.borrow_mut() = uses;
        }
        made
    }

    pub(crate) fn error(&self, message: impl Into<String>) {
        let message = message.into();
        let errors = &mut self.diagnostics.borrow_mut().errors;
        if !errors.contains(&message) {
            errors.push(message);
        }
    }

    /// The declaration or member `of` has no binding, for `reason`.
    pub(crate) fn not_bound(&self, of: &str, reason: &str) {
        self.skipped(of, "", reason, false)
    }

    /// The member `of`, an accessor with its `form`, has no binding:
    /// `overload` where others of its callable are bound.
    pub(crate) fn skipped(&self, of: &str, form: &str, reason: &str, overload: bool) {
        let skipped = match overload {
            true => "overload skipped",
            false => "skipped",
        };
        self.warn(format!("`{of}`{form}: no binding for {reason}; {skipped}"));
    }
}

/// A method that reads or writes a JS property, `@js(getter, name =
/// "classList") getClassList()`, as the getter or setter of it, which
/// wasm-bindgen binds as one (CONVENTIONS.md, "Properties"): Rust has a
/// getter and a setter of other types.
fn accessors(items: &mut [Decl]) {
    use ts_gen_abi::ir::{JsEntries, JsEntry, Member, MemberKind};
    let member = |m: &mut Member| {
        let js = &mut m.meta.attrs.js;
        let kind = match js.iter().find_map(|e| match e {
            JsEntry::Getter => Some(MemberKind::Get as fn(String) -> MemberKind),
            JsEntry::Setter => Some(MemberKind::Set as fn(String) -> MemberKind),
            _ => None,
        }) {
            Some(kind) => kind,
            None => return,
        };
        let name = js.rename().map(str::to_owned);
        let name = name.unwrap_or_else(|| m.kind.name().unwrap_or_default().to_string());
        js.retain(|e| !matches!(e, JsEntry::Getter | JsEntry::Setter | JsEntry::Name(_)));
        let ir = match name.as_str() {
            "new" => "new_".to_string(),
            _ => name.clone(),
        };
        if ir != name {
            js.insert(0, JsEntry::Name(name));
        }
        m.kind = kind(ir);
    };
    for d in items {
        match d {
            Decl::Namespace(n) => accessors(&mut n.items),
            Decl::Module(m) => accessors(&mut m.items),
            Decl::Class(c) => c.members.iter_mut().for_each(member),
            Decl::Member(m) => member(m),
            Decl::Enum(_) | Decl::Alias(_) | Decl::Struct(_) => {}
        }
    }
}

/// Each declaration and member of `items` with the features of what
/// encloses it before its own, each once: those it is part of (IR.md,
/// "Features and deprecation"). None where `kept` is off, which gates
/// nothing.
fn features(items: &mut [Decl], outer: &[String], kept: bool) {
    use ts_gen_abi::ir::Attrs;
    let within = |attrs: &mut Attrs, outer: &[String]| {
        let own = std::mem::take(&mut attrs.feature);
        for f in outer.iter().cloned().chain(own).filter(|_| kept) {
            if !attrs.feature.contains(&f) {
                attrs.feature.push(f);
            }
        }
        attrs.feature.clone()
    };
    for d in items {
        match d {
            Decl::Namespace(n) => features(&mut n.items, &within(&mut n.meta.attrs, outer), kept),
            Decl::Module(m) => features(&mut m.items, &within(&mut m.meta.attrs, outer), kept),
            Decl::Class(c) => {
                let inner = within(&mut c.meta.attrs, outer);
                for m in &mut c.members {
                    within(&mut m.meta.attrs, &inner);
                }
            }
            Decl::Enum(e) => {
                let inner = within(&mut e.meta.attrs, outer);
                for m in &mut e.members {
                    within(&mut m.meta.attrs, &inner);
                }
            }
            Decl::Member(m) => drop(within(&mut m.meta.attrs, outer)),
            Decl::Alias(a) => drop(within(&mut a.meta.attrs, outer)),
            Decl::Struct(s) => {
                let inner = within(&mut s.meta.attrs, outer);
                for f in &mut s.fields {
                    within(&mut f.meta.attrs, &inner);
                }
            }
        }
    }
}

/// Generate Rust source from an IR, with the generator's warnings.
/// `lib_name` is the specifier of the `module` block emitted at the top
/// level, and `externals` sets up the external map.
pub fn generate_from_ir(
    ir: Ir,
    lib_name: Option<&str>,
    externals: impl FnOnce(&mut ExternalMap),
    options: &GenerateOptions,
) -> anyhow::Result<(String, Diagnostics)> {
    generate(ir, lib_name, externals, options).map(|made| (made.rust, made.diagnostics))
}

/// [`generate_from_ir`], with the `[features]` table of its gates.
pub fn generate(
    ir: Ir,
    lib_name: Option<&str>,
    externals: impl FnOnce(&mut ExternalMap),
    options: &GenerateOptions,
) -> anyhow::Result<Generated> {
    let mut ir = ir;
    features(&mut ir.items, &[], options.features);
    generics::apart(&mut ir.items);
    let mut map = ExternalMap::new();
    externals(&mut map);
    accessors(&mut ir.items);
    let libs = [std_ir()];
    let (externalised, partial) = names::externalised(&ir, &map, &options.roots);
    let external = |root: &&Root| matches!(root, Root::Module(m) if externalised.contains(m));
    let mut roots: Vec<Root> = options
        .roots
        .iter()
        .filter(|r| !external(r))
        .cloned()
        .collect();
    if options.roots.is_empty() {
        roots.push(Root::Global);
    }
    // Reach stops at a module `--external` maps, as at a lib.
    let mut reached = std::borrow::Cow::Borrowed(&ir);
    if !externalised.is_empty() {
        let mapped = |d: &Decl| matches!(d, Decl::Module(m) if externalised.contains(&m.spec));
        reached.to_mut().items.retain(|d| !mapped(d));
    }
    let gen = Gen {
        symbols: Symbols::with_libs(&ir, &libs),
        surface: ts_gen_abi::surface::surface(&reached, &libs, &roots),
        externalised,
        options,
        externals: map,
        lib_name,
        unions: RefCell::default(),
        recursive: RefCell::default(),
        names: scopes::Names::default(),
        literals: Default::default(),
        reading: RefCell::default(),
        held: Default::default(),
        lib: ir.lib.is_some(),
        families: families::Families::new(&ir, &libs, options.experimental_generic_mono),
        keyed: keyed::Keyed::new(&ir),
        uses: RefCell::default(),
        reads_bytes: Default::default(),
        site: RefCell::default(),
        deprecates: Default::default(),
        maps: Default::default(),
        side: Default::default(),
        unbound_structs: RefCell::default(),
        diagnostics: RefCell::default(),
    };
    let mut gen = gen;
    gen.names = scopes::Names::build(&gen, &ir.items);
    let mut literals = Default::default();
    aliases::bound_elements(
        &gen.symbols,
        &ir.items,
        &names::At::default(),
        &mut literals,
    );
    gen.literals = literals;
    gen.held = gen.held_enums(&ir, &libs);
    partial.into_iter().for_each(|warning| gen.warn(warning));
    let named = |root: &Root| match root {
        Root::Module(spec) => Some(spec.clone()),
        // A spec that isn't a path is one lexical segment.
        Root::Decl(path) if path.base == ts_gen_abi::ir::Base::Lexical => {
            Some(path.segments.join("."))
        }
        Root::Decl(path) => Some(ts_gen_abi::text::print_path(path)),
        Root::Ir | Root::Global => None,
    };
    let mut missing: Vec<String> = gen.surface.missing().iter().filter_map(named).collect();
    missing.sort();
    for name in missing {
        gen.warn(format!(
            "`--export {name}`: no module or declaration named `{name}` in the IR"
        ));
    }
    // A lib's is declared, for the IRs that name it.
    let maps = match gen.lib {
        true => Vec::new(),
        false => gen.map_roots(&reached, &libs, &roots),
    };
    for name in maps.into_iter().filter_map(named) {
        gen.warn(format!(
            "`--export {name}`: `{name}` is a `type interface` in the IR, which declares nothing \
             by itself in Rust; `ts-gen --root {name}` keeps it a dictionary"
        ));
    }
    let mut root = decls::Mod::default();
    gen.take_names(&ir.items, &names::At::default());
    gen.declare(&ir.items, &names::At::default(), &mut root);
    let items = root.tokens();
    let keyed = gen.keyed_support();
    let error_enum = options.error_enum.as_deref();
    let error_enum = error_enum.map(|name| gen.error_enum(name, &ir.items));
    let lib_enums = gen.lib_enums();
    let unions = gen.union_enums();
    let bytes = gen.bytes_helper();
    let uses = gen.external_uses();
    let tokens = quote::quote! {
        #[allow(unused_imports)]
        use wasm_bindgen::prelude::*;
        #[allow(unused_imports)]
        use js_sys::*;
        #uses
        #items
        #keyed
        #lib_enums
        #unions
        #error_enum
        #bytes
    };
    let mut file = syn::parse2::<syn::File>(tokens.clone()).map_err(|e| {
        anyhow::anyhow!("generated tokens are not valid syn:\n{e}\n\nTokens:\n{tokens}")
    })?;
    // A lib's are for the IRs that name them.
    if !gen.lib {
        decls::unnamed_maps(&mut file, &gen.maps.borrow());
    }
    // An output with neither is left as its emitters made it.
    let table = match options.features || gen.deprecates.get() {
        true => gates::apply(&mut file, &gen.features_stated(&ir.items), options.features)?,
        false => None,
    };
    let formatted = match options.in_process_format {
        true => prettyplease::unparse(&file),
        false => rustfmt(&file)?,
    };
    Ok(Generated {
        rust: format!("// Generated by ts-gen. Do not edit.\n\n{formatted}"),
        features: table.map(|table| table.toml()),
        diagnostics: gen.diagnostics.into_inner(),
    })
}

#[cfg(test)]
pub(crate) fn rust(ir: &str, options: &GenerateOptions) -> String {
    let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
    let (rust, _) = generate_from_ir(ir, None, |_| {}, options).expect("the IR generates");
    let body = rust.split_once("use wasm_bindgen::prelude::*;\n");
    body.map_or(rust.clone(), |(_, items)| items.to_string())
}

/// The warnings of generating `ir`, one a line.
#[cfg(test)]
pub(crate) fn warnings(ir: &str, options: &GenerateOptions) -> String {
    let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
    let (_, diagnostics) = generate_from_ir(ir, None, |_| {}, options).expect("the IR generates");
    diagnostics.warnings.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mono() -> GenerateOptions {
        GenerateOptions::new().experimental_generic_mono(true)
    }

    #[test]
    fn a_class_is_a_type_and_its_members() {
        let out = rust(
            "ir 1;\nclass Greeter { new(name: str) throws; greet(): str throws; get size(): f64; set size(value: f64); static make(): Greeter; }",
            &GenerateOptions::new(),
        );
        for item in [
            "pub type Greeter;",
            "#[wasm_bindgen(constructor, catch)]\n    pub fn new(name: &str) -> Result<Greeter, JsValue>;",
            "#[wasm_bindgen(method, catch)]\n    pub fn greet(this: &Greeter) -> Result<String, JsValue>;",
            "#[wasm_bindgen(method, getter)]\n    pub fn size(this: &Greeter) -> f64;",
            "#[wasm_bindgen(method, setter)]\n    pub fn set_size(this: &Greeter, val: f64);",
            "pub fn make() -> Greeter;",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
    }

    #[test]
    fn a_method_of_a_property_is_its_getter_or_setter() {
        let ir = "ir 1;\nclass List {}\nclass El {\n  @js(getter, name = \"classList\") getClassList(): List;\n  \
                  @js(setter, name = \"classList\") setClassList(value: str);\n  \
                  @js(getter, name = \"level\") static getLevel(): f64;\n  \
                  @js(setter, name = \"level\") static setLevel(value: str);\n}\n\
                  @js(getter) version(): f64;\n@js(setter, name = \"version\") setVersion(value: str);";
        let out = rust(ir, &GenerateOptions::new());
        for item in [
            "#[wasm_bindgen(method, getter, js_name = \"classList\")]\n    pub fn class_list(this: &El) -> List;",
            "#[wasm_bindgen(method, setter, js_name = \"classList\")]\n    pub fn set_class_list(this: &El, val: &str);",
            "pub fn level() -> f64;",
            "pub fn set_level(val: &str);",
            "#[wasm_bindgen(getter)]\n    pub fn version() -> f64;",
            "#[wasm_bindgen(setter)]\n    pub fn set_version(val: &str);",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        assert!(!out.contains("get_class_list"), "{out}");
    }

    #[test]
    fn a_method_that_throws_is_one_catching_binding() {
        let ir = "ir 1;\nclass A { go(): f64 throws; stay(): f64; }";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            assert!(out.contains("#[wasm_bindgen(method, catch)]\n    pub fn go(this: &A) -> Result<f64, JsValue>;"), "{out}");
            assert!(
                out.contains("#[wasm_bindgen(method)]\n    pub fn stay(this: &A) -> f64;"),
                "{out}"
            );
            assert_eq!(out.matches("fn ").count(), 2, "{out}");
        }
    }

    #[test]
    fn a_path_resolves_in_the_scope_it_is_written_in() {
        let ir = "ir 1;\nclass Loc {}\nnamespace NN {\n  class Loc {}\n  class User { near(l: Loc); far(l: .Loc); }\n}\nclass Top { take(l: NN.Loc); }";
        let out = rust(ir, &GenerateOptions::new());
        assert!(out.contains("pub fn near(this: &User, l: &Loc);"), "{out}");
        assert!(
            out.contains("pub fn far(this: &User, l: &super::Loc);"),
            "{out}"
        );
        assert!(
            out.contains("pub fn take(this: &Top, l: &nn::Loc);"),
            "{out}"
        );
    }

    #[test]
    fn an_interface_is_a_shape() {
        let out = rust(
            "ir 1;\ninterface Opts { get depth(): f64; }\nclass C { use(o: Opts); }",
            &GenerateOptions::new(),
        );
        assert!(out.contains("is_type_of = JsValue :: is_object"), "{out}");
    }

    #[test]
    fn overloads_are_named_for_what_they_add() {
        let out = rust(
            "ir 1;\nclass Multi { new() throws; new(n: f64) throws; new(s: str, n: f64) throws; }",
            &mono(),
        );
        assert!(
            out.contains("pub fn new() -> Result<Multi, JsValue>;"),
            "{out}"
        );
        assert!(
            out.contains("pub fn new_with_n(n: f64) -> Result<Multi, JsValue>;"),
            "{out}"
        );
        assert!(out.contains("pub fn new_with_s_and_n("), "{out}");
    }

    #[test]
    fn a_method_declares_the_type_parameters_it_names() {
        let ir =
            "ir 1;\ninterface Details<T> { get value(): T; set value(value: T); get key(): str; }";
        let erased = rust(ir, &GenerateOptions::new());
        assert!(
            erased.contains("pub type Details<T: ::wasm_bindgen::JsGeneric = JsValue>;"),
            "{erased}"
        );
        assert!(
            erased.contains("pub fn value<T: ::wasm_bindgen::JsGeneric>(this: &Details<T>) -> T;"),
            "{erased}"
        );
        assert!(
            erased.contains(
                "pub fn set_value<T: ::wasm_bindgen::JsGeneric>(this: &Details<T>, val: &T);"
            ),
            "{erased}"
        );
        let mono = rust(ir, &mono());
        assert!(mono.contains("pub type Details<T = JsValue>;"), "{mono}");
        assert!(
            mono.contains("T: ::wasm_bindgen::convert::FromWasmAbi;"),
            "{mono}"
        );
        assert!(
            mono.contains("pub fn set_value<T>(this: &Details<T>, val: T)"),
            "{mono}"
        );
        assert!(
            mono.contains("pub fn key_js_string<T>(this: &Details<T>) -> JsString;"),
            "{mono}"
        );
    }

    #[test]
    fn a_future_is_an_async_fn_beside_its_promise() {
        let ir = "ir 1;\ninterface Holder<T> { get v(): T; }\nclass Flags { load(key: str): future<Holder<Str>>; tags(): future<arr<str>>; count(): future<f64>; }";
        let erased = rust(ir, &GenerateOptions::new());
        assert!(
            erased.contains(
                "pub async fn load(this: &Flags, key: &str) -> Result<Holder<JsString>, JsValue>;"
            ),
            "{erased}"
        );
        assert!(
            erased.contains(
                "pub fn load_promise(this: &Flags, key: &str) -> Promise<Holder<JsString>>;"
            ),
            "{erased}"
        );
        assert!(
            erased.contains("pub async fn tags(this: &Flags) -> Result<Vec<String>, JsValue>;"),
            "{erased}"
        );
        assert!(
            erased.contains("pub fn tags_promise(this: &Flags) -> Promise<Array<JsString>>;"),
            "{erased}"
        );
        let mono = rust(ir, &mono());
        assert!(
            mono.contains("-> Result<Holder<String>, JsValue>;"),
            "{mono}"
        );
        assert!(mono.contains("pub async fn load_js_string("), "{mono}");
        assert!(
            mono.contains(
                "pub async fn tags_js_string(this: &Flags) -> Result<Array<JsString>, JsValue>;"
            ),
            "{mono}"
        );
        assert!(!mono.contains("count_js_string"), "{mono}");
    }

    #[test]
    fn a_namespace_is_a_module_and_a_js_namespace() {
        let out = rust(
            "ir 1;\nnamespace Outer { namespace Inner { class Thing { static make(): Thing throws; } run() throws; } }",
            &mono(),
        );
        assert!(out.contains("pub mod outer {"), "{out}");
        assert!(out.contains("pub mod inner {"), "{out}");
        assert!(
            out.contains("js_namespace = [\"Outer\" , \"Inner\"]"),
            "{out}"
        );
    }
}
