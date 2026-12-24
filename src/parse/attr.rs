//! `--attr`: the annotations an `--annotate` side file carries, stated on
//! the command line at a JS path (`Response.status=abi(u16)`). Both say
//! the same thing, so the attributes are written out as a side file of the
//! declarations they name and applied by [`annotate`]; `once` marks a
//! parameter for the lowering, as `Options::once` (IR.md §14).

use indexmap::IndexMap;

use crate::context::{GlobalContext, TypeId};
use crate::ir::{AbiScalar, Member, Module, Param, SliceModeHint, TypeKind};
use crate::parse::annotate::{self, Space};
use crate::parse::docs::STRUCT_TAG;

/// One `path=attr` pair.
#[derive(Clone, Debug, PartialEq)]
pub struct Attr {
    /// JS names: `Owner`, `Owner.member`, `Owner.member.param`,
    /// `function` or `function.param`.
    pub path: Vec<String>,
    pub kind: AttrKind,
}

/// An attribute, named as its side-file tag is without `@tw-`.
#[derive(Clone, Debug, PartialEq)]
pub enum AttrKind {
    /// `once`: a callback parameter called at most once.
    Once,
    /// `readonly`: a property whose setter isn't emitted.
    Readonly,
    /// `abi(<scalar>)`: `@tw-abi`.
    Abi(AbiScalar),
    /// `throws(<types>)`: `@throws {<types>}`.
    Throws(String),
    /// `slice(<mode>)`: `{@slice <mode>}`.
    Slice(String),
    /// `retype(<type>)`: `@retype`, with the type the side member declares.
    Retype(String),
    /// `feature(<names>)`: `@tw-feature`, one of these for each name of
    /// the list.
    Feature(String),
    /// `struct`: `@tw-struct`.
    Struct,
}

const NAMES: &str =
    "once, readonly, struct, abi(<scalar>), throws(<types>), slice(<mode>), retype(<type>), feature(<names>)";

impl AttrKind {
    fn name(&self) -> &'static str {
        match self {
            AttrKind::Once => "once",
            AttrKind::Readonly => "readonly",
            AttrKind::Abi(_) => "abi",
            AttrKind::Throws(_) => "throws",
            AttrKind::Slice(_) => "slice",
            AttrKind::Retype(_) => "retype",
            AttrKind::Feature(_) => "feature",
            AttrKind::Struct => "struct",
        }
    }
}

/// The pairs of one `--attr` value: `path=attr`, separated by commas
/// outside parentheses (`f=retype(Map<string, number>)`).
pub fn parse(spec: &str) -> Result<Vec<Attr>, String> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0usize, 0);
    for (i, c) in spec.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth
                    .checked_sub(1)
                    .ok_or_else(|| format!("`{spec}`: unbalanced `)`"))?;
            }
            ',' if depth == 0 => {
                out.extend(pair(&spec[start..i])?);
                start = i + 1;
            }
            _ => {}
        }
    }
    if depth != 0 {
        return Err(format!("`{spec}`: unclosed `(`"));
    }
    out.extend(pair(&spec[start..])?);
    Ok(out)
}

/// The attributes of one pair: one, or one per name of a `feature` list.
fn pair(s: &str) -> Result<Vec<Attr>, String> {
    let s = s.trim();
    let (path, attr) = s
        .split_once('=')
        .ok_or_else(|| format!("`{s}`: expected `path=attr`"))?;
    let path: Vec<String> = path.trim().split('.').map(str::to_string).collect();
    if path.iter().any(|p| p.is_empty()) || path.len() > 3 {
        return Err(format!(
            "`{s}`: the path is `Owner`, `Owner.member`, `Owner.member.param`, `function` or `function.param`"
        ));
    }
    let attr = attr.trim();
    let (name, value) = match attr.split_once('(') {
        Some((name, rest)) => {
            let value = rest
                .strip_suffix(')')
                .ok_or_else(|| format!("`{s}`: `{name}(` must close at the end"))?
                .trim();
            if value.is_empty() {
                return Err(format!("`{s}`: `{name}()` is missing its value"));
            }
            (name.trim(), Some(value))
        }
        None => (attr, None),
    };
    let kind = match (name, value) {
        ("once", None) => AttrKind::Once,
        ("readonly", None) => AttrKind::Readonly,
        ("struct", None) => AttrKind::Struct,
        ("abi", Some(v)) => AttrKind::Abi(AbiScalar::parse(v).ok_or_else(|| {
            format!("`{s}`: `{v}` is not a scalar (i8, u8, i16, u16, i32, u32, i53, u53, i64, u64, f16, f32, f64)")
        })?),
        ("throws", Some(v)) => AttrKind::Throws(v.to_string()),
        ("slice", Some(v)) => {
            if SliceModeHint::parse(v).is_none() {
                return Err(format!(
                    "`{s}`: `{v}` is not a slice mode (view, mut view, array, copy)"
                ));
            }
            AttrKind::Slice(v.to_string())
        }
        ("retype", Some(v)) => AttrKind::Retype(v.to_string()),
        ("feature", Some(v)) => {
            let mut features = Vec::new();
            for name in v.split(',').map(str::trim) {
                if name.is_empty() {
                    return Err(format!("`{s}`: `feature({v})` is missing a name"));
                }
                if name.contains(char::is_whitespace) {
                    return Err(format!("`{s}`: `{name}` is not a feature name, one word"));
                }
                features.push(Attr {
                    path: path.clone(),
                    kind: AttrKind::Feature(name.to_string()),
                });
            }
            return Ok(features);
        }
        ("once" | "readonly" | "struct", Some(_)) => {
            return Err(format!("`{s}`: `{name}` takes no value"))
        }
        ("abi" | "throws" | "slice" | "retype" | "feature", None) => {
            return Err(format!("`{s}`: `{name}` takes a value, `{name}(…)`"))
        }
        _ => return Err(format!("`{s}`: unknown attribute `{name}` (one of {NAMES})")),
    };
    Ok(vec![Attr { path, kind }])
}

/// Every `--attr` value's pairs, in order.
pub fn parse_all(specs: &[String]) -> Result<Vec<Attr>, String> {
    let mut out = Vec::new();
    for s in specs {
        out.extend(parse(s)?);
    }
    Ok(out)
}

/// The parameters `once` marks, as `Owner.member.param` or
/// `function.param`.
pub fn once_paths(attrs: &[Attr]) -> Vec<String> {
    attrs
        .iter()
        .filter(|a| a.kind == AttrKind::Once)
        .map(|a| a.path.join("."))
        .collect()
}

/// Apply every attribute but `once` to `module`'s declarations as a side
/// file would, checking that each one's target exists and takes it.
/// Returns one message per attribute that can't apply.
pub fn apply(
    gctx: &mut GlobalContext,
    module: &Module,
    attrs: &[Attr],
    lib_name: Option<&str>,
) -> Vec<String> {
    let (src, errors) = side_source(gctx, module, attrs);
    if !errors.is_empty() || src.is_empty() {
        return errors;
    }
    let (side, sgctx) = match crate::parse_source(&src, lib_name) {
        Ok(parsed) => parsed,
        Err(e) => return vec![e.to_string()],
    };
    if sgctx.diagnostics.has_errors() {
        return vec![sgctx.diagnostics.render(false)];
    }
    annotate::apply(gctx, module, &side, &sgctx)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Kind {
    Method,
    StaticMethod,
    Property,
    StaticProperty,
    Constructor,
}

impl Kind {
    fn describe(self) -> &'static str {
        match self {
            Kind::Method => "method",
            Kind::StaticMethod => "static method",
            Kind::Property => "property",
            Kind::StaticProperty => "static property",
            Kind::Constructor => "constructor",
        }
    }
}

/// The attributes on one callable or property, and on its parameters.
#[derive(Default)]
struct Site {
    own: Vec<AttrKind>,
    params: IndexMap<String, Vec<AttrKind>>,
}

/// The side file `attrs` amount to, or what's wrong with them.
fn side_source(gctx: &GlobalContext, module: &Module, attrs: &[Attr]) -> (String, Vec<String>) {
    let mut errors = Vec::new();
    let mut functions: IndexMap<&str, Site> = IndexMap::new();
    let mut owners: IndexMap<&str, IndexMap<(Kind, &str), Site>> = IndexMap::new();
    // The tags of each declaration that isn't a function: `functions`
    // has those.
    let mut tags: IndexMap<(Space, &str), Vec<String>> = IndexMap::new();
    for a in attrs {
        let spec = format!("{}={}", a.path.join("."), a.kind.name());
        let mut err = |e: String| errors.push(format!("`{spec}`: {e}"));
        // A struct is the type of its name, of whatever kind: the lowering
        // says which it can't be.
        if a.kind == AttrKind::Struct {
            match a.path.as_slice() {
                [name] => match annotate::find_type(gctx, module, name) {
                    Ok(_) => tags
                        .entry((Space::Type, name))
                        .or_default()
                        .push(STRUCT_TAG.to_string()),
                    Err(e) => err(e),
                },
                _ => err("`struct` applies to a declaration, an interface or a type alias".into()),
            }
            continue;
        }
        // A feature is every declaration's of the name: a class and the
        // namespace merged with it.
        if let (AttrKind::Feature(feature), [name]) = (&a.kind, a.path.as_slice()) {
            match annotate::find_named(gctx, module, name) {
                Ok(ids) => {
                    for id in ids {
                        match annotate::space(&gctx.get_type(id).kind) {
                            Space::Function => {
                                functions.entry(name).or_default().own.push(a.kind.clone())
                            }
                            space => tags
                                .entry((space, name))
                                .or_default()
                                .push(format!("@tw-feature {feature}")),
                        }
                    }
                }
                Err(e) => err(e),
            }
            continue;
        }
        let id = match annotate::find_decl(gctx, module, &a.path[0]) {
            Ok(id) => id,
            Err(e) => {
                err(e);
                continue;
            }
        };
        let (site, params, at) = match (&gctx.get_type(id).kind, a.path.as_slice()) {
            (TypeKind::Function(_), [name]) => {
                (functions.entry(name).or_default(), None, Target::Function)
            }
            (TypeKind::Function(f), [name, _]) => {
                let params = std::iter::once(&f.params)
                    .chain(f.overloads.iter().map(|o| &o.params))
                    .flat_map(|ps| ps.iter().map(js_name))
                    .collect();
                (
                    functions.entry(name).or_default(),
                    Some(params),
                    Target::Function,
                )
            }
            (TypeKind::Function(_), _) => {
                err("a function's path is `function` or `function.param`".into());
                continue;
            }
            (TypeKind::Class(_) | TypeKind::Interface(_), [_]) => {
                err(format!(
                    "`{}` doesn't apply to a declaration",
                    a.kind.name()
                ));
                continue;
            }
            (TypeKind::Class(_) | TypeKind::Interface(_), [owner, member, ..]) => {
                let (kind, params) = match input_member(gctx, id, owner, member) {
                    Ok(found) => found,
                    Err(e) => {
                        err(e);
                        continue;
                    }
                };
                let site = owners
                    .entry(owner)
                    .or_default()
                    .entry((kind, member))
                    .or_default();
                (
                    site,
                    (a.path.len() == 3).then_some(params),
                    Target::Member(kind),
                )
            }
            _ => {
                err("only classes, interfaces and functions can be annotated".into());
                continue;
            }
        };
        match params {
            Some(params) => {
                let param = a.path.last().unwrap();
                if !params.iter().any(|p| p == param) {
                    err(format!(
                        "`{}` has no parameter `{param}`",
                        a.path[..a.path.len() - 1].join(".")
                    ));
                    continue;
                }
                if !matches!(
                    a.kind,
                    AttrKind::Once | AttrKind::Abi(_) | AttrKind::Slice(_)
                ) {
                    err(format!("`{}` doesn't apply to a parameter", a.kind.name()));
                    continue;
                }
                if a.kind != AttrKind::Once {
                    site.params
                        .entry(param.clone())
                        .or_default()
                        .push(a.kind.clone());
                }
            }
            None => {
                let fits = match (&a.kind, at) {
                    (AttrKind::Once | AttrKind::Slice(_), _) => false,
                    (AttrKind::Readonly, Target::Member(k)) => {
                        matches!(k, Kind::Property | Kind::StaticProperty)
                    }
                    (AttrKind::Readonly, Target::Function) => false,
                    (AttrKind::Abi(_) | AttrKind::Retype(_), Target::Member(k)) => {
                        k != Kind::Constructor
                    }
                    _ => true,
                };
                if !fits {
                    let what = match at {
                        Target::Function => "function",
                        Target::Member(k) => k.describe(),
                    };
                    err(format!("`{}` doesn't apply to a {what}", a.kind.name()));
                    continue;
                }
                site.own.push(a.kind.clone());
            }
        }
    }
    let mut src = String::new();
    for ((space, name), tags) in &tags {
        let decl = match space {
            Space::Variable => format!("declare const {name}: any;"),
            Space::Namespace => format!("declare namespace {name} {{}}"),
            // An interface names a type of any kind.
            _ => format!("interface {name} {{}}"),
        };
        src.push_str(&format!("/**\n * {}\n */\n{decl}\n", tags.join("\n * ")));
    }
    for (name, site) in &functions {
        if site.own.is_empty() && site.params.is_empty() {
            continue;
        }
        src.push_str(&doc(site, ""));
        src.push_str(&format!(
            "declare function {name}({}): {};\n",
            params(site),
            own_type(site)
        ));
    }
    for (owner, members) in &owners {
        let members: Vec<_> = members
            .iter()
            .filter(|(_, s)| !s.own.is_empty() || !s.params.is_empty())
            .collect();
        if members.is_empty() {
            continue;
        }
        src.push_str(&format!("declare class {owner} {{\n"));
        for ((kind, name), site) in members {
            src.push_str(&doc(site, "  "));
            let key = key(name);
            let line = match kind {
                Kind::Method => format!("{key}({}): {}", params(site), own_type(site)),
                Kind::StaticMethod => format!("static {key}({}): {}", params(site), own_type(site)),
                Kind::Constructor => format!("constructor({})", params(site)),
                Kind::Property | Kind::StaticProperty => format!(
                    "{}{}{key}: {}",
                    if *kind == Kind::StaticProperty {
                        "static "
                    } else {
                        ""
                    },
                    if site.own.contains(&AttrKind::Readonly) {
                        "readonly "
                    } else {
                        ""
                    },
                    own_type(site)
                ),
            };
            src.push_str(&format!("  {line};\n"));
        }
        src.push_str("}\n");
    }
    (src, errors)
}

#[derive(Clone, Copy)]
enum Target {
    Function,
    Member(Kind),
}

fn js_name(p: &Param) -> String {
    p.js_name.clone().unwrap_or_else(|| p.name.clone())
}

/// The kind of `owner`'s member `name` and its parameters' JS names, over
/// every overload. `constructor` names the constructor. A name that is
/// more than one kind (an instance method and a static one) is
/// ambiguous: a path can't say which, where a side file's `static` can.
fn input_member(
    gctx: &GlobalContext,
    owner: TypeId,
    owner_name: &str,
    name: &str,
) -> Result<(Kind, Vec<String>), String> {
    let members = match &gctx.get_type(owner).kind {
        TypeKind::Class(c) => &c.members,
        TypeKind::Interface(i) => &i.members,
        _ => &Vec::new(),
    };
    let mut kinds: Vec<Kind> = Vec::new();
    let mut params = Vec::new();
    for (k, ps) in members.iter().filter_map(|m| member_of(m, name)) {
        if !kinds.contains(&k) {
            kinds.push(k);
        }
        params.extend(ps.iter().map(js_name));
    }
    kinds.sort();
    match kinds.as_slice() {
        [] => Err(format!("`{owner_name}` has no member `{name}`")),
        [kind] => Ok((*kind, params)),
        [a, b, ..] => Err(format!(
            "`{owner_name}.{name}` is both a {} and a {}; annotate it with a side file, where `static` says which",
            a.describe(),
            b.describe()
        )),
    }
}

fn member_of<'m>(m: &'m Member, name: &str) -> Option<(Kind, &'m [Param])> {
    match m {
        Member::Method(m) if m.js_name == name => Some((Kind::Method, &m.params)),
        Member::StaticMethod(m) if m.js_name == name => Some((Kind::StaticMethod, &m.params)),
        Member::Getter(g) if g.js_name == name => Some((Kind::Property, &[])),
        Member::StaticGetter(g) if g.js_name == name => Some((Kind::StaticProperty, &[])),
        Member::Constructor(c) if name == "constructor" => Some((Kind::Constructor, &c.params)),
        _ => None,
    }
}

fn doc(site: &Site, indent: &str) -> String {
    let mut tags = Vec::new();
    for k in &site.own {
        match k {
            AttrKind::Abi(s) => tags.push(format!("@tw-abi {}", s.as_str())),
            AttrKind::Throws(t) => tags.push(format!("@throws {{{t}}}")),
            AttrKind::Retype(_) => tags.push("@retype".into()),
            AttrKind::Feature(f) => tags.push(format!("@tw-feature {f}")),
            _ => {}
        }
    }
    for (p, kinds) in &site.params {
        for k in kinds {
            match k {
                AttrKind::Abi(s) => tags.push(format!("@tw-abi {p}: {}", s.as_str())),
                AttrKind::Slice(m) => tags.push(format!("@param {p} {{@slice {m}}}")),
                _ => {}
            }
        }
    }
    if tags.is_empty() {
        return String::new();
    }
    let mut out = format!("{indent}/**\n");
    for t in tags {
        out.push_str(&format!("{indent} * {t}\n"));
    }
    out.push_str(&format!("{indent} */\n"));
    out
}

fn scalar_type(kinds: &[AttrKind]) -> &'static str {
    match kinds.iter().find_map(|k| match k {
        AttrKind::Abi(s) => Some(s),
        _ => None,
    }) {
        Some(s) if s.is_bigint() => "bigint",
        Some(_) => "number",
        None => "any",
    }
}

/// The type the side member declares: a `retype`'s, else one an `abi`
/// scalar can tag.
fn own_type(site: &Site) -> String {
    site.own
        .iter()
        .find_map(|k| match k {
            AttrKind::Retype(t) => Some(t.clone()),
            _ => None,
        })
        .unwrap_or_else(|| scalar_type(&site.own).to_string())
}

fn params(site: &Site) -> String {
    site.params
        .iter()
        .map(|(p, kinds)| format!("{p}: {}", scalar_type(kinds)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn key(name: &str) -> String {
    let ident = name
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$');
    if ident {
        name.to_string()
    } else {
        format!("{name:?}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn errors(input: &str, specs: &[&str]) -> Vec<String> {
        let (module, mut gctx) = crate::parse_source(input, None).unwrap();
        let attrs: Vec<Attr> = specs.iter().flat_map(|s| parse(s).unwrap()).collect();
        apply(&mut gctx, &module, &attrs, None)
    }

    const INPUT: &str = "
        interface Thing {
            readonly size: number;
            big: bigint;
            get(key: string, ttl: number): number;
            write(data: Uint8Array): void;
        }
        declare var Thing: { new (n: number): Thing; make(): Thing };
        declare function later(callback: () => void): void;
        type Alias = string;
    ";

    #[test]
    fn splits_on_commas_outside_parentheses() {
        let attrs = parse("f=retype(Map<string, number>),f.cb=once, Thing.size=abi(u16)").unwrap();
        assert_eq!(
            attrs,
            vec![
                Attr {
                    path: vec!["f".into()],
                    kind: AttrKind::Retype("Map<string, number>".into())
                },
                Attr {
                    path: vec!["f".into(), "cb".into()],
                    kind: AttrKind::Once
                },
                Attr {
                    path: vec!["Thing".into(), "size".into()],
                    kind: AttrKind::Abi(AbiScalar::U16)
                },
            ]
        );
        assert_eq!(
            parse("Thing.get=throws(TypeError | RangeError)").unwrap()[0].kind,
            AttrKind::Throws("TypeError | RangeError".into())
        );
        assert_eq!(
            parse("Thing.write.data=slice(mut view)").unwrap()[0].kind,
            AttrKind::Slice("mut view".into())
        );
        assert_eq!(
            parse("Thing.size=readonly").unwrap()[0].kind,
            AttrKind::Readonly
        );
    }

    #[test]
    fn malformed_specs_are_errors() {
        for (spec, want) in [
            ("Thing.size", "expected `path=attr`"),
            ("Thing..size=once", "the path is"),
            ("a.b.c.d=once", "the path is"),
            ("Thing.size=frozen", "unknown attribute `frozen`"),
            ("Thing.size=abi(u33)", "not a scalar"),
            ("Thing.size=abi", "takes a value"),
            ("Thing.size=abi()", "missing its value"),
            ("Thing.size=once(x)", "takes no value"),
            ("Thing.write.data=slice(borrowed)", "not a slice mode"),
            ("f=retype(Map<string, number>", "unclosed `(`"),
            ("f=retype(x))", "unbalanced `)`"),
            ("f=retype(x)y", "must close at the end"),
        ] {
            let e = parse(spec).unwrap_err();
            assert!(e.contains(want), "{spec}: {e}");
        }
    }

    #[test]
    fn every_kind_applies() {
        let errs = errors(
            INPUT,
            &[
                "Thing.size=abi(u16),Thing.size=readonly",
                "Thing.get=abi(u32),Thing.get.ttl=abi(u32),Thing.get=throws(TypeError)",
                "Thing.write.data=slice(view)",
                "Thing.make=retype(Thing | null)",
                "Thing.constructor.n=abi(u8)",
                "later.callback=once",
            ],
        );
        assert!(errs.is_empty(), "{errs:?}");
    }

    #[test]
    fn targets_must_exist_and_take_the_attribute() {
        for (spec, want) in [
            ("Nope.size=readonly", "no declaration named `Nope`"),
            ("Thing.nope=readonly", "`Thing` has no member `nope`"),
            (
                "Thing.get.nope=abi(u8)",
                "`Thing.get` has no parameter `nope`",
            ),
            ("later.nope=once", "`later` has no parameter `nope`"),
            ("Thing.get=readonly", "`readonly` doesn't apply to a method"),
            ("Thing.get=once", "`once` doesn't apply to a method"),
            (
                "Thing.write=slice(view)",
                "`slice` doesn't apply to a method",
            ),
            (
                "Thing.get.ttl=throws(TypeError)",
                "`throws` doesn't apply to a parameter",
            ),
            (
                "Thing.constructor=abi(u8)",
                "`abi` doesn't apply to a constructor",
            ),
            ("later=readonly", "`readonly` doesn't apply to a function"),
            ("later.callback.x=once", "a function's path is"),
            ("Thing=readonly", "doesn't apply to a declaration"),
            ("Alias=readonly", "only classes, interfaces and functions"),
            ("Thing.big=abi(u8)", "cannot cross as `@tw-abi u8`"),
        ] {
            let errs = errors(INPUT, &[spec]);
            assert!(
                errs.len() == 1 && errs[0].contains(want),
                "{spec}: {errs:?}"
            );
        }
    }

    #[test]
    fn an_abi_states_the_width_of_a_literal_it_holds() {
        let input = "declare class Shape { static readonly SIDES: 4; static readonly BELOW: -1; }";
        let errs = errors(input, &["Shape.SIDES=abi(u8),Shape.BELOW=abi(i8)"]);
        assert!(errs.is_empty(), "{errs:?}");
        let errs = errors(input, &["Shape.BELOW=abi(u16)"]);
        assert!(
            errs.len() == 1
                && errs[0].contains("`-1` cannot cross as `@tw-abi u16`")
                && errs[0].contains("holds its value exactly"),
            "{errs:?}"
        );
    }

    #[test]
    fn a_name_both_instance_and_static_is_an_error() {
        let input = "
            interface Thing { make(): Thing; }
            declare var Thing: { new (): Thing; make(): Thing };
        ";
        let errs = errors(input, &["Thing.make=throws(TypeError)"]);
        assert!(
            errs.len() == 1 && errs[0].contains("both a method and a static method"),
            "{errs:?}"
        );
    }

    #[test]
    fn a_feature_is_a_declarations_or_a_members() {
        let input = "
            interface Thing { size: number; get(key: string): number; }
            declare var Thing: { new (n: number): Thing; make(): Thing };
            declare function later(callback: () => void): void;
            declare function later(): void;
            type Alias = string;
            declare enum Level { Low = 1 }
            declare const version: string;
            declare class Db {}
            declare namespace Db { function open(): Db; }
        ";
        let (module, mut gctx) = crate::parse_source(input, None).unwrap();
        let specs = [
            "Thing=feature(things),Thing=feature(more),Thing=feature(things)",
            "Thing.size=feature(sized),Thing.get=feature(read)",
            "Thing.constructor=feature(made),Thing.make=feature(made)",
            "later=feature(timers),Alias=feature(names),Level=feature(levels)",
            "version=feature(meta),Db=feature(d1)",
        ];
        let attrs: Vec<Attr> = specs.iter().flat_map(|s| parse(s).unwrap()).collect();
        assert_eq!(apply(&mut gctx, &module, &attrs, None), [""; 0]);
        let out = ts_gen_abi::text::print(&crate::lower::lower(&module, &gctx).ir);
        for stated in [
            "@feature(\"things\", \"more\")\nclass Thing {",
            "  @feature(\"made\")\n  new(n: f64) throws;",
            "  @feature(\"made\")\n  static make(): Thing throws;",
            "  @feature(\"sized\")\n  get size(): f64;\n  @feature(\"sized\")\n  set size(value: f64);",
            "  @feature(\"read\")\n  get(key: str): f64 throws;",
            "@feature(\"timers\")\nlater(callback: fn()) throws;\n@feature(\"timers\")\nlater() throws;",
            "@feature(\"names\")\ntype Alias = str;",
            "@feature(\"levels\")\nenum Level: i32 {",
            "@feature(\"meta\")\nget version(): str;",
            "@feature(\"d1\")\nclass Db {\n  @feature(\"d1\")\n  static open(): Db throws;",
        ] {
            assert!(out.contains(stated), "no\n{stated}\nin\n{out}");
        }

        for (spec, want) in [
            ("Nope=feature(a)", "no declaration named `Nope`"),
            ("Thing.nope=feature(a)", "`Thing` has no member `nope`"),
            (
                "Thing.get.key=feature(a)",
                "`feature` doesn't apply to a parameter",
            ),
            (
                "later.callback=feature(a)",
                "`feature` doesn't apply to a parameter",
            ),
        ] {
            let errs = errors(input, &[spec]);
            assert!(
                errs.len() == 1 && errs[0].contains(want),
                "{spec}: {errs:?}"
            );
        }
        for (spec, want) in [
            ("Thing=feature", "takes a value"),
            ("Thing=feature()", "missing its value"),
            ("Thing=feature(a b)", "`a b` is not a feature name"),
            ("Thing=feature(a,)", "`feature(a,)` is missing a name"),
            ("Thing=feature(,a)", "`feature(,a)` is missing a name"),
            ("Thing=feature(a,,b)", "`feature(a,,b)` is missing a name"),
            ("Thing=feature(a, b c)", "`b c` is not a feature name"),
        ] {
            let e = parse(spec).unwrap_err();
            assert!(e.contains(want), "{spec}: {e}");
        }
    }

    #[test]
    fn a_struct_is_a_type_s() {
        let input = "
            interface Point { x: number; y: number; }
            type Size = { width: number; };
            interface Thing { size: number; get(key: string): number; }
            declare function draw(p: Point, s: Size): void;
        ";
        assert_eq!(
            parse("Point=struct, Size=struct").unwrap(),
            ["Point", "Size"].map(|name| Attr {
                path: vec![name.into()],
                kind: AttrKind::Struct,
            })
        );
        let (module, mut gctx) = crate::parse_source(input, None).unwrap();
        let attrs = parse("Point=struct,Size=struct,Size=feature(sizes),Thing=struct").unwrap();
        assert_eq!(apply(&mut gctx, &module, &attrs, None), [""; 0]);
        let lowered = crate::lower::lower(&module, &gctx);
        let out = ts_gen_abi::text::print(&lowered.ir);
        for stated in [
            "struct Point {\n  x: f64;\n  y: f64;\n}",
            "@feature(\"sizes\")\nstruct Size {\n  width: f64;\n}",
            "interface Thing {",
            "draw(p: Point, s: Size) throws;",
        ] {
            assert!(out.contains(stated), "no\n{stated}\nin\n{out}");
        }
        // The lowering says what a struct can't be.
        assert_eq!(
            lowered.diagnostics,
            [
                "`Thing`: `@tw-struct` leaves it an interface, as its `get` is a method, and a \
              struct has properties alone"
            ]
        );

        for (spec, want) in [
            ("Nope=struct", "no declaration named `Nope`"),
            ("draw=struct", "no declaration named `draw`"),
            (
                "Thing.size=struct",
                "`struct` applies to a declaration, an interface or a type alias",
            ),
            (
                "draw.p=struct",
                "`struct` applies to a declaration, an interface or a type alias",
            ),
        ] {
            let errs = errors(input, &[spec]);
            assert!(
                errs.len() == 1 && errs[0].contains(want),
                "{spec}: {errs:?}"
            );
        }
        let e = parse("Point=struct(x)").unwrap_err();
        assert!(e.contains("`struct` takes no value"), "{e}");
    }

    #[test]
    fn a_feature_list_is_a_feature_of_each_name() {
        let feature = |path: &str, name: &str| Attr {
            path: vec![path.into()],
            kind: AttrKind::Feature(name.into()),
        };
        assert_eq!(
            parse("Thing=feature(a,b), later=feature( c , d ),Thing=feature(e)").unwrap(),
            [
                feature("Thing", "a"),
                feature("Thing", "b"),
                feature("later", "c"),
                feature("later", "d"),
                feature("Thing", "e"),
            ]
        );
        let input = "
            interface Thing { size: number; }
            declare function later(): void;
        ";
        let (module, mut gctx) = crate::parse_source(input, None).unwrap();
        let attrs = parse("Thing=feature(a,b),Thing.size=feature(b, c),later=feature(a,a,d)");
        assert_eq!(apply(&mut gctx, &module, &attrs.unwrap(), None), [""; 0]);
        let out = ts_gen_abi::text::print(&crate::lower::lower(&module, &gctx).ir);
        for stated in [
            "@feature(\"a\", \"b\")\ninterface Thing {",
            "  @feature(\"b\", \"c\")\n  get size(): f64;",
            "@feature(\"a\", \"d\")\nlater() throws;",
        ] {
            assert!(out.contains(stated), "no\n{stated}\nin\n{out}");
        }
    }

    #[test]
    fn once_is_the_lowerings() {
        let attrs = parse("later.callback=once,Thing.get.ttl=abi(u32)").unwrap();
        assert_eq!(once_paths(&attrs), vec!["later.callback".to_string()]);
    }
}
