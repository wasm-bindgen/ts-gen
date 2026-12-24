//! Every declaration fact of the IR is in the lowered JSON, and nothing of
//! a `@js` attribute. Each struct of the model is taken apart field by
//! field, so a field added to it doesn't compile here until its place in
//! the JSON is stated.

use std::path::{Path, PathBuf};

use ts_gen_abi::ir::*;
use ts_gen_abi::json::{self, Json};
use ts_gen_abi::key::Declared;
use ts_gen_abi::layout::Layouts;
use ts_gen_abi::profile::Profile;
use ts_gen_abi::{text, validate, STD_IR};

fn get<'j>(j: &'j Json, key: &str) -> &'j Json {
    find(j, key).unwrap_or_else(|| panic!("no `{key}` in {}", j.pretty()))
}

fn find<'j>(j: &'j Json, key: &str) -> Option<&'j Json> {
    match j {
        Json::Obj(fs) => fs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => panic!("`{key}` of what is no object: {}", j.pretty()),
    }
}

fn arr(j: &Json) -> &[Json] {
    match j {
        Json::Arr(xs) => xs,
        _ => panic!("no array: {}", j.pretty()),
    }
}

fn str_of(j: &Json) -> &str {
    match j {
        Json::Str(s) => s,
        _ => panic!("no string: {}", j.pretty()),
    }
}

fn opt(s: &Option<String>) -> Json {
    s.clone().map_or(Json::Null, Json::Str)
}

/// What is stated of no ABI: `"features"` and `"deprecated"`, each only
/// where the declaration has it.
fn stated(feature: &[String], deprecated: &Option<Deprecated>, j: &Json) {
    let features = feature.iter().cloned().map(Json::Str).collect();
    let features = (!feature.is_empty()).then_some(Json::Arr(features));
    assert_eq!(find(j, "features"), features.as_ref(), "{}", j.pretty());
    let note = deprecated.as_ref().map(|Deprecated { note }| opt(note));
    let said = find(j, "deprecated").map(|d| get(d, "note"));
    assert_eq!(said, note.as_ref(), "{}", j.pretty());
}

fn eq(j: &Json, key: &str, want: Json) {
    assert_eq!(*get(j, key), want, "`{key}` of {}", j.pretty());
}

/// A declaration's doc. `@fallback` is an arm's and `@once` a parameter's,
/// and the `@js` entries are the bridge's.
fn meta(m: &Meta, j: &Json) {
    let Meta {
        doc,
        attrs,
        span: _,
    } = m;
    eq(j, "doc", opt(doc));
    let Attrs {
        js: _,
        fallback,
        once,
        feature,
        deprecated,
    } = attrs;
    assert!(!fallback && !once, "{}", j.pretty());
    stated(feature, deprecated, j);
}

fn tparams(ps: &[TypeParam], j: &Json) {
    let js = arr(get(j, "tparams"));
    assert_eq!(ps.len(), js.len(), "tparams of {}", j.pretty());
    for (p, j) in ps.iter().zip(js) {
        let TypeParam {
            name,
            bound,
            default,
        } = p;
        eq(j, "name", Json::Str(name.clone()));
        let b = get(j, "bound");
        match bound {
            None => assert_eq!(*b, Json::Null),
            Some(Bound::Subtype(_)) => {
                str_of(get(b, "subtype"));
            }
            Some(Bound::In(ts)) => assert_eq!(arr(get(b, "in")).len(), ts.len()),
            Some(Bound::KeyOf(_)) => {
                str_of(get(b, "keyof"));
            }
        }
        assert_eq!(*get(j, "default") == Json::Null, default.is_none());
    }
}

struct Walk<'a, 'j> {
    decls: std::slice::Iter<'j, Json>,
    members: Vec<&'a Member>,
}

impl<'a, 'j> Walk<'a, 'j> {
    fn next(&mut self, kind: &str) -> &'j Json {
        let j = self.decls.next().expect("a declaration the JSON lacks");
        eq(j, "kind", Json::Str(kind.into()));
        j
    }

    fn items(&mut self, items: &'a [Decl], exported: bool) {
        for d in items {
            match d {
                Decl::Namespace(n) => {
                    let Namespace {
                        meta: m,
                        export,
                        name,
                        items,
                    } = n;
                    let j = self.next("namespace");
                    meta(m, j);
                    eq(j, "name", Json::Str(name.clone()));
                    eq(j, "export", Json::Bool(exported || *export));
                    self.items(items, exported || *export);
                }
                Decl::Module(module) => {
                    let Module {
                        meta: m,
                        spec,
                        items,
                        exports,
                    } = module;
                    let j = self.next("module");
                    meta(m, j);
                    eq(j, "spec", Json::Str(spec.clone()));
                    match exports {
                        None => eq(j, "exports", Json::Null),
                        Some(es) => {
                            let js = arr(get(j, "exports"));
                            assert_eq!(es.len(), js.len());
                            for (e, j) in es.iter().zip(js) {
                                let ExportName { name, alias } = e;
                                eq(j, "name", Json::Str(name.clone()));
                                eq(j, "alias", opt(alias));
                            }
                        }
                    }
                    self.items(items, false);
                }
                Decl::Class(c) => {
                    let Class {
                        meta: m,
                        kind,
                        type_level,
                        export,
                        name,
                        tparams: ps,
                        extends,
                        implements,
                        assoc,
                        members,
                    } = c;
                    let j = self.next(match kind {
                        ClassKind::Class => "class",
                        ClassKind::Interface => "interface",
                    });
                    meta(m, j);
                    eq(j, "name", Json::Str(name.clone()));
                    eq(j, "export", Json::Bool(exported || *export));
                    eq(j, "type_level", Json::Bool(*type_level));
                    tparams(ps, j);
                    assert_eq!(arr(get(j, "extends")).len(), extends.len());
                    assert_eq!(arr(get(j, "implements")).len(), implements.len());
                    let js = arr(get(j, "assoc"));
                    assert_eq!(assoc.len(), js.len());
                    for (a, j) in assoc.iter().zip(js) {
                        let Assoc {
                            meta: m,
                            name,
                            param,
                            rows,
                        } = a;
                        meta(m, j);
                        eq(j, "name", Json::Str(name.clone()));
                        eq(j, "param", Json::Str(param.clone()));
                        assert_eq!(arr(get(j, "rows")).len(), rows.len());
                    }
                    // Nothing of a `type interface` binds: its
                    // properties are its declaration's.
                    match type_level {
                        true => assert_eq!(arr(get(j, "props")).len(), members.len()),
                        false => self.members.extend(members),
                    }
                }
                Decl::Enum(e) => {
                    let j = self.next("enum");
                    enum_(e, j);
                    self.members.extend(&e.members);
                }
                Decl::Alias(a) => {
                    let Alias {
                        meta: m,
                        name,
                        tparams: ps,
                        ty: _,
                    } = a;
                    let j = self.next("alias");
                    meta(m, j);
                    eq(j, "name", Json::Str(name.clone()));
                    tparams(ps, j);
                    str_of(get(j, "type"));
                }
                Decl::Struct(s) => {
                    let Struct {
                        meta: m,
                        name,
                        fields,
                    } = s;
                    let j = self.next("struct");
                    meta(m, j);
                    eq(j, "name", Json::Str(name.clone()));
                    let js = arr(get(j, "fields"));
                    assert_eq!(fields.len(), js.len(), "{}", j.pretty());
                    for (f, j) in fields.iter().zip(js) {
                        let Field {
                            meta: m,
                            name,
                            ty: _,
                        } = f;
                        meta(m, j);
                        eq(j, "name", Json::Str(name.clone()));
                        str_of(get(j, "type"));
                    }
                    // A struct that has no layout under the profile still
                    // has its fields.
                    let repr = get(j, "repr");
                    if *repr != Json::Null {
                        let names = fields.iter().map(|f| Json::Str(f.name.clone()));
                        eq(repr, "kind", Json::Str("tuple".into()));
                        eq(repr, "fields", Json::Arr(names.collect()));
                        assert_eq!(arr(get(repr, "elems")).len(), fields.len());
                    }
                }
                Decl::Member(m) => self.members.push(m),
            }
        }
    }
}

fn enum_(e: &Enum, j: &Json) {
    let Enum {
        meta: m,
        name,
        carrier,
        extends,
        arms,
        members: _,
    } = e;
    meta(m, j);
    eq(j, "name", Json::Str(name.clone()));
    let bases = arr(get(j, "extends"));
    assert_eq!(bases.len(), extends.len(), "{}", j.pretty());
    for (p, b) in extends.iter().zip(bases) {
        let last = p.segments.last().unwrap();
        assert!(str_of(get(b, "path")).ends_with(last.as_str()));
        let of = if p.is_err() { ERR } else { "enum" };
        eq(b, "of", Json::Str(of.into()));
    }
    // An enum that has no layout under the profile still has its arms.
    let layout = find(j, "layout");
    if let Some(l) = layout {
        let shape = get(l, "shape");
        match carrier {
            Some(s) => {
                eq(shape, "kind", Json::Str("carrier".into()));
                eq(shape, "scalar", Json::Str(s.name().into()));
            }
            None => assert_ne!(*get(shape, "kind"), Json::Str("carrier".into())),
        }
    }
    let laid = |name: &str| -> Option<Vec<&Json>> {
        let named = |a: &&Json| *get(a, "name") == Json::Str(name.into());
        Some(arr(get(layout?, "arms")).iter().filter(named).collect())
    };
    let js = arr(get(j, "arms"));
    assert_eq!(arms.len(), js.len(), "{}", j.pretty());
    for (a, j) in arms.iter().zip(js) {
        let Arm {
            meta: m,
            name,
            payload,
            value,
        } = a;
        let Meta {
            doc,
            attrs,
            span: _,
        } = m;
        let Attrs {
            js: _,
            fallback,
            once,
            feature,
            deprecated,
        } = attrs;
        assert!(!once);
        stated(feature, deprecated, j);
        eq(j, "name", Json::Str(name.clone()));
        eq(j, "doc", opt(doc));
        let Some(laid) = laid(name) else { continue };
        if let Some(ArmValue::Alias(of)) = value {
            eq(j, "alias", Json::Str(of.clone()));
            assert!(laid.is_empty(), "an alias has no layout");
            continue;
        }
        eq(j, "alias", Json::Null);
        let l = *laid.first().expect("an arm the layout lacks");
        eq(l, "fallback", Json::Bool(*fallback));
        assert_eq!(arr(get(l, "payload")).len(), payload.len());
        match (value, carrier) {
            (Some(ArmValue::Int(v)), Some(_)) => eq(l, "value", Json::Int(*v)),
            (Some(ArmValue::Int(v)), None) => eq(l, "index", Json::Int(*v)),
            (None, _) => assert!(find(l, "index").is_some()),
            (Some(ArmValue::Alias(_)), _) => unreachable!(),
        }
    }
}

fn member(m: &Member, j: &Json) {
    let Member {
        meta: mm,
        export,
        is_static,
        kind,
        tparams: ps,
        params,
        result,
        throws,
    } = m;
    let Meta {
        doc,
        attrs,
        span: _,
    } = mm;
    let Attrs {
        js: _,
        fallback,
        once: all_once,
        feature,
        deprecated,
    } = attrs;
    assert!(!fallback);
    stated(feature, deprecated, j);
    eq(j, "doc", opt(doc));
    if *export {
        eq(j, "role", Json::Str("export".into()));
    }
    eq(j, "static", Json::Bool(*is_static));
    let (kind, name) = match kind {
        MemberKind::Method(n) => ("method", Some(n.clone())),
        MemberKind::Get(n) => ("get", Some(n.clone())),
        MemberKind::Set(n) => ("set", Some(n.clone())),
        MemberKind::New(n) => ("new", n.clone()),
        MemberKind::Const(n, value) => {
            assert!(!export && ps.is_empty() && params.is_empty() && throws.is_none());
            eq(j, "kind", Json::Str("const".into()));
            eq(j, "name", Json::Str(n.clone()));
            let Type::Scalar(s) = result else {
                panic!("a constant of no scalar: {}", j.pretty())
            };
            eq(j, "type", Json::Str(s.name().into()));
            let value = match value {
                Literal::Int(n) => Json::Int(*n),
                Literal::Float(n) => Json::Float(*n),
                _ => panic!("a constant of no number: {}", j.pretty()),
            };
            eq(j, "value", value);
            // It is no call.
            for field in ["key", "role", "module", "tparams", "params", "sig", "error"] {
                assert!(find(j, field).is_none(), "`{field}` of {}", j.pretty());
            }
            return;
        }
    };
    eq(j, "kind", Json::Str(kind.into()));
    eq(j, "name", opt(&name));
    tparams(ps, j);
    let js = arr(get(j, "params"));
    assert_eq!(params.len(), js.len(), "{}", j.pretty());
    for (p, j) in params.iter().zip(js) {
        let Param {
            name,
            ty: _,
            once,
            // `@js(unshared)`, the bridge's.
            unshared: _,
            rest,
            span: _,
        } = p;
        assert!(str_of(get(j, "name")).trim_matches('"') == name);
        eq(j, "once", Json::Bool(*once || *all_once));
        eq(j, "rest", Json::Bool(*rest));
    }
    // A member that has no layout under the profile has its key alone.
    let Some(sig) = find(j, "sig") else { return };
    let role = |ps: &Json, role: &str| {
        let of = |p: &&Json| *get(p, "role") == Json::Str(role.into());
        arr(ps).iter().filter(of).count()
    };
    assert_eq!(role(get(sig, "params"), "param"), params.len());
    // A constructor's result is its class.
    let unit = *result == Type::Unit && kind != "new";
    let results = role(get(sig, "results"), "result");
    assert_eq!(results == 0, unit, "{}", j.pretty());
    assert_eq!(
        *get(sig, "throws") == Json::Null,
        throws.is_none(),
        "{}",
        j.pretty()
    );
}

fn parity(file: &str, src: &str, libs: &[&Ir]) {
    let ir = text::parse(src).unwrap_or_else(|e| panic!("{file}: {e}"));
    let profile = Profile::all_host();
    let out = json::lower_with(&ir, libs, &profile);
    let Ir { lib, with, items } = &ir;
    eq(&out, "lib", opt(lib));
    let with = with.iter().cloned().map(Json::Str).collect();
    eq(&out, "with", Json::Arr(with));
    let mut walk = Walk {
        decls: arr(get(&out, "decls")).iter(),
        members: Vec::new(),
    };
    walk.items(items, false);
    assert!(
        walk.decls.next().is_none(),
        "{file}: a declaration too many"
    );
    let layouts = Layouts::with_libs(&ir, libs, &profile);
    let declared = layouts.keys.declared();
    let js = arr(get(&out, "members"));
    assert_eq!(declared.len(), js.len(), "{file}");
    assert_eq!(
        declared.len(),
        walk.members.len(),
        "{file}: a member undeclared"
    );
    for ((d, m), j) in declared.iter().zip(walk.members).zip(js) {
        let (of, key) = match d {
            Declared::Call(k) => (k.member, Some(&k.key)),
            Declared::Const(c) => (c.member, None),
        };
        let name = of.kind.name().unwrap_or("new");
        assert!(std::ptr::eq(of, m), "{file}: `{name}` out of order");
        // A constant has no key.
        assert_eq!(find(j, "key"), key.cloned().map(Json::Str).as_ref());
        member(m, j);
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

#[test]
fn every_declared_fact_is_in_the_json() {
    let src = std::fs::read_to_string(root().join("abi/tests/json/parity.tw")).unwrap();
    let ir = text::parse(&src).unwrap();
    validate::validate(&ir).unwrap();
    parity("parity.tw", &src, &[]);
    // Each kind of member the model has is one the file declares.
    let out = json::lower(&ir, &Profile::all_host());
    let kinds: Vec<&str> = (arr(get(&out, "members")).iter())
        .map(|m| str_of(get(m, "kind")))
        .collect();
    for kind in ["method", "get", "set", "new", "const"] {
        assert!(kinds.contains(&kind), "no `{kind}` in parity.tw");
    }
    // And each kind of declaration.
    let kinds: Vec<&str> = (arr(get(&out, "decls")).iter())
        .map(|d| str_of(get(d, "kind")))
        .collect();
    let declared = [
        "namespace",
        "module",
        "class",
        "interface",
        "enum",
        "alias",
        "struct",
    ];
    for kind in declared {
        assert!(kinds.contains(&kind), "no `{kind}` in parity.tw");
    }
    let src = std::fs::read_to_string(root().join("abi/tests/json/sample.tw")).unwrap();
    parity("sample.tw", &src, &[]);
}

#[test]
fn every_declared_fact_of_std_is_in_the_json() {
    parity("std.tw", STD_IR, &[]);
}

#[test]
fn every_declared_fact_of_the_fixtures_is_in_the_json() {
    let std = text::parse(STD_IR).unwrap();
    let mut count = 0;
    for dir in ["tests/fixtures", "tests/lower"] {
        for entry in std::fs::read_dir(root().join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "tw") {
                let src = std::fs::read_to_string(&path).unwrap();
                parity(&path.display().to_string(), &src, &[&std]);
                count += 1;
            }
        }
    }
    assert!(count > 100, "{count} fixtures");
}
