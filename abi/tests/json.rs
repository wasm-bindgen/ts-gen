//! The lowered JSON: golden output of `tests/json/sample.tw` under the
//! Kotlin and GC profiles (`tests/json/sample.<profile>.json`, rewritten
//! with `BLESS=1`), and well-formedness.

use std::path::Path;

use ts_gen_abi::json::{self, Json};
use ts_gen_abi::profile::Profile;
use ts_gen_abi::{text, validate};

fn sample() -> ts_gen_abi::ir::Ir {
    let src = std::fs::read_to_string(dir().join("sample.tw")).unwrap();
    let ir = text::parse(&src).unwrap();
    validate::validate(&ir).unwrap();
    ir
}

fn dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/json")
}

/// A strict JSON reader, enough to check the output parses.
fn check(s: &str) {
    /// `-?int(.digits)?([eE][+-]?digits)?`, as JSON writes a number.
    fn number(t: &str) -> bool {
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let (mantissa, exp) = match t.split_once(['e', 'E']) {
            Some((m, e)) => (m, Some(e.strip_prefix(['+', '-']).unwrap_or(e))),
            None => (t, None),
        };
        let (int, fraction) = match mantissa.split_once('.') {
            Some((i, f)) => (i, Some(f)),
            None => (mantissa, None),
        };
        let int = int.strip_prefix('-').unwrap_or(int);
        digits(int)
            && (int == "0" || !int.starts_with('0'))
            && fraction.is_none_or(digits)
            && exp.is_none_or(digits)
    }
    fn ws(b: &[u8], i: &mut usize) {
        while *i < b.len() && b" \n\r\t".contains(&b[*i]) {
            *i += 1;
        }
    }
    fn value(b: &[u8], i: &mut usize) {
        ws(b, i);
        match b[*i] {
            b'{' | b'[' => {
                let close = if b[*i] == b'{' { b'}' } else { b']' };
                let obj = close == b'}';
                *i += 1;
                ws(b, i);
                if b[*i] == close {
                    *i += 1;
                    return;
                }
                loop {
                    if obj {
                        ws(b, i);
                        assert_eq!(b[*i], b'"', "key at {i}");
                        value(b, i);
                        ws(b, i);
                        assert_eq!(b[*i], b':', "colon at {i}");
                        *i += 1;
                    }
                    value(b, i);
                    ws(b, i);
                    match b[*i] {
                        b',' => *i += 1,
                        c if c == close => {
                            *i += 1;
                            return;
                        }
                        c => panic!("unexpected {:?} at {i}", c as char),
                    }
                }
            }
            b'"' => {
                *i += 1;
                while b[*i] != b'"' {
                    if b[*i] == b'\\' {
                        *i += 1;
                    }
                    assert!(b[*i] >= 0x20, "control character at {i}");
                    *i += 1;
                }
                *i += 1;
            }
            _ => {
                let start = *i;
                while *i < b.len() && !b",]} \n".contains(&b[*i]) {
                    *i += 1;
                }
                let t = std::str::from_utf8(&b[start..*i]).unwrap();
                assert!(
                    ["true", "false", "null"].contains(&t) || number(t),
                    "bad literal {t}"
                );
            }
        }
    }
    let b = s.as_bytes();
    let mut i = 0;
    value(b, &mut i);
    ws(b, &mut i);
    assert_eq!(i, b.len(), "trailing input");
}

#[test]
fn golden() {
    let ir = sample();
    for (name, profile) in [
        ("all-host", "all-host"),
        ("all-gc", "all-gc"),
        // Kotlin: `core.results` is slot 0, the rest in `core.spill`.
        ("kotlin", "all-host\nresults = single\nthrows = js"),
        // A reference is an `i32` table slot.
        ("index", "all-linear\nrefs = index"),
    ] {
        let p = Profile::parse(profile).unwrap();
        let out = json::lower(&ir, &p).pretty();
        check(&out);
        assert!(!out.contains("\"error\": \""), "a member failed to lay out");
        let file = dir().join(format!("sample.{name}.json"));
        if std::env::var_os("BLESS").is_some() {
            std::fs::write(&file, &out).unwrap();
        } else {
            let want = std::fs::read_to_string(&file).unwrap_or_default();
            assert!(
                out == want,
                "{} differs; rerun with BLESS=1",
                file.display()
            );
        }
    }
}

#[test]
fn escapes_and_layout_errors() {
    let s = Json::Arr(vec![
        Json::Str("a\"b\\c\n\u{1}".into()),
        Json::Int(-1),
        Json::Null,
    ])
    .pretty();
    assert_eq!(s, "[\"a\\\"b\\\\c\\n\\u0001\", -1, null]\n");
    check(&s);
    // A linear-only position under a profile without memory.
    let ir = text::parse("ir 1;\nf(s: str);").unwrap();
    let p = Profile::parse("all-gc, str = linear, memory = 32").unwrap();
    let out = json::lower(&ir, &p).pretty();
    check(&out);
    assert!(!out.contains("\"error\""));
    let mut p = Profile::all_host();
    p.str = ts_gen_abi::profile::StrCarrier::Linear(ts_gen_abi::profile::Encoding::Utf8);
    let out = json::lower(&ir, &p).pretty();
    assert!(out.contains("\"error\": \"a linear `str` needs a linear memory\""));
}

#[test]
fn libs() {
    let lib = text::parse(
        "ir 1;\nlib std;\n\nclass Date {\n  getTime(): f64;\n}\n\nenum Order {\n  Less;\n  More;\n}\n",
    )
    .unwrap();
    let ir = text::parse(
        "ir 1;\nwith std;\n\ninterface Event {\n  get timeStamp(): Date;\n  sort(o: Order);\n}\n",
    )
    .unwrap();
    let out = json::lower_with(&ir, &[&lib], &Profile::all_host()).pretty();
    check(&out);
    assert!(!out.contains("\"error\""), "{out}");
    assert!(out.contains("\"with\": [\"std\"]"));
    assert!(out.contains("\"name\": \"std\""));
    assert!(out.contains("\"path\": \"Date\""));
    // The lib's members are its own bindings', not this IR's.
    assert!(!out.contains("Date#getTime()"));
    assert!(out.contains("Event#get:timeStamp()"));
}

/// A member that reaches a lib's declaration has the lowering it has
/// without the IR's of the same name (§5): std's `Pick` carries std's
/// `enum Kind`, under an IR that declares a `class Kind`.
#[test]
fn a_libs_declarations_lower_as_the_libs() {
    let lib = text::parse(
        "ir 1;\nlib std;\n\nenum Kind { @js(\"a\") A; @js(\"b\") B; }\n\n\
         enum Pick { K(Kind); S(str); }\n\ntype Kinds = arr<Kind>;\n",
    )
    .unwrap();
    let lower = |own: &str| {
        let ir = text::parse(&format!("ir 1;\nwith std;\n\n{own}g(p: Pick): Kinds;\n")).unwrap();
        json::lower_with(&ir, &[&lib], &Profile::all_linear())
    };
    let (plain, shadowing) = (lower(""), lower("class Kind {}\n\n"));
    let g = member(&shadowing, "g(Pick)");
    assert_eq!(g, member(&plain, "g(Pick)"));
    let kind = at(g, "sig.params[0].repr.enum.arms[0].payload[0]");
    assert_eq!(at(kind, "kind"), &Json::Str("enum".into()));
    assert_eq!(at(kind, "wire"), &wire(&["i32"]));
    assert_eq!(at(&shadowing, "libs[0].decls"), at(&plain, "libs[0].decls"));
    // A reference says which IR declares what it names: the lib by its
    // name, and the IR itself by none.
    let std = Json::Str("std".into());
    assert_eq!(at(g, "sig.params[0].repr.enum.lib"), &std);
    assert_eq!(at(kind, "enum.lib"), &std);
    let lib = text::parse("ir 1;\nlib std;\n\nclass Kind {}\n\nclass List<T> {}\n").unwrap();
    let ir = text::parse(
        "ir 1;\nwith std;\n\nclass Kind {}\n\nenum Own { A(Kind); B(str); }\n\n\
         f(k: Kind, o: Own): List<Kind>;\n\ng(l: List<List<F64>>);\n",
    )
    .unwrap();
    let j = json::lower_with(&ir, &[&lib], &Profile::all_linear());
    let f = member(&j, "f(Kind,Own)");
    assert_eq!(at(f, "sig.params[0].repr.lib"), &Json::Null);
    assert_eq!(at(f, "sig.params[1].repr.enum.lib"), &Json::Null);
    assert_eq!(at(f, "sig.results[0].repr.lib"), &std);
    assert_eq!(at(f, "sig.results[0].repr.args[0].lib"), &Json::Null);
    let g = member(&j, "g(List<List<F64>>)");
    assert_eq!(at(g, "sig.params[0].repr.args[0].lib"), &std);
}

/// The JSON states nothing of a `@js` attribute, which is the bridge's:
/// no JS name, no literal of an arm, and no name of an overload or of an
/// alias that the declarations don't give.
#[test]
fn the_json_has_nothing_of_js_attributes() {
    let ir = text::parse(
        "ir 1;\n\ntype Name = str;\n\n@js(name = \"default\")\nexport namespace default_ {\n  fetch(): u32;\n}\n\nenum Mode {\n  @js(true) True;\n  @js(\"x\") X;\n  @js(0) Zero;\n}\n\nclass Bytes {\n  at(index: u32): f64?;\n  at(index: i32): f64?;\n  @js(name = \"size\")\n  get length(): u32;\n  name(n: Name): Mode;\n  @js(getter, name = \"list\")\n  getList(): Bytes;\n  @js(setter, name = \"list\")\n  setList(value: str);\n  spread(...items: arr<str>);\n}\n",
    )
    .unwrap();
    validate::validate(&ir).unwrap();
    let out = json::lower(&ir, &Profile::all_host()).pretty();
    check(&out);
    for field in ["jsName", "literal", "variant", "getter", "setter", "spread"] {
        assert!(!out.contains(&format!("\"{field}\":")), "{field}: {out}");
    }
    // An `"alias"` is an arm's or an export's, as declared.
    let j = json::lower(&ir, &Profile::all_host());
    let Json::Arr(ms) = at(&j, "members") else {
        panic!("no members")
    };
    for m in ms {
        let Json::Arr(ps) = at(m, "params") else {
            panic!("no params")
        };
        for p in ps {
            let Json::Obj(fs) = p else { panic!("{out}") };
            let keys: Vec<&str> = fs.iter().map(|(k, _)| k.as_str()).collect();
            assert_eq!(keys, ["name", "once", "rest"]);
        }
    }
    assert!(out.contains("\"kind\": \"index\""), "{out}");
}

/// A parameter states nothing of the variants its enum derives (§7), which
/// the IR has no flag for, and nothing of its `@js` attributes, which are
/// the bridge's.
#[test]
fn a_parameter_has_no_flag_of_its_enum_or_of_the_bridge() {
    let ir = text::parse(
        "ir 1;\nclass Blob {}\nenum Body { Str(str); Blob(Blob); }\n\
         send(body: Body?, all: arr<Body>);\n\
         fill(@js(unshared) buf: *mut u8[]);\n\
         export take(body: Body);\n",
    )
    .unwrap();
    let field = |j: &Json, name: &str| match j {
        Json::Obj(fields) => fields
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone()),
        _ => None,
    };
    let out = json::lower(&ir, &Profile::all_host());
    let Some(Json::Arr(members)) = field(&out, "members") else {
        panic!("no members");
    };
    let mut seen = 0;
    for m in &members {
        let Some(Json::Arr(params)) = field(m, "params") else {
            panic!("no params");
        };
        for p in &params {
            assert!(field(p, "name").is_some(), "{p:?}");
            assert_eq!(field(p, "union"), None, "{p:?}");
            assert_eq!(field(p, "unshared"), None, "{p:?}");
            seen += 1;
        }
    }
    assert_eq!(seen, 4);
}

/// A rest parameter is the declaration's, with or without a template
/// that spreads it, and in its member's key.
#[test]
fn a_rest_parameter_is_marked() {
    let ir = text::parse(
        "ir 1;\n\ninterface Console {\n  log(label: str, ...data: arr<Any?>);\n  @js(name = \"log\", args = (\"warn\", ...items))\n  warn(...items: arr<Any?>);\n  all(list: arr<Any?>);\n}\n",
    )
    .unwrap();
    let out = json::lower(&ir, &Profile::all_host()).pretty();
    check(&out);
    assert!(!out.contains("\"spread\""));
    let rest = |param: &str| {
        let at = out.find(&format!("\"name\": \"{param}\"")).unwrap();
        let rest = &out[at..];
        let v = &rest[rest.find("\"rest\": ").unwrap() + 8..];
        v[..v.find(['\n', ',']).unwrap()].to_string()
    };
    assert_eq!(rest("label"), "false");
    assert_eq!(rest("data"), "true");
    assert_eq!(rest("items"), "true");
    assert_eq!(rest("list"), "false");
    assert!(out.contains("\"key\": \"Console#log(str,...arr<Any?>)\""));
}

#[test]
fn box_nested_warns_under_box_none_null() {
    let ir = text::parse("ir 1;\nf(v: Str?!): Str?!;\ng(v: Str?);").unwrap();
    let out = json::lower(&ir, &Profile::default()).pretty();
    check(&out);
    let w = "a `Str?!` box is `Str?` under `box-none = null`: its two nones are one";
    assert_eq!(out.matches(w).count(), 1);
    let p = Profile::parse("box-none = unit").unwrap();
    assert!(!json::lower(&ir, &p).pretty().contains("\"warnings\""));
}

/// A type parameter erases to `Any`, which holds both empties: TS's `<T>`
/// can be `undefined`, as `transaction<T>(f: () => Promise<T>): Promise<T>`
/// is when `f` returns nothing. An empty written on it stays.
#[test]
fn type_param_erases_to_any() {
    let ir = text::parse(
        "ir 1;\n\nclass Box {}\n\nclass Result<T> {}\n\nclass S {\n  run<T>(f: fn() -> future<T>): future<T>;\n  \
         pick<T: Box?>(): future<(T, Result<T>)>;\n  opt<T>(): future<Result<T?>>;\n  \
         null<T>(): future<T!>;\n  both<T>(): future<T?!>;\n}\n",
    )
    .unwrap();
    let out = json::lower(&ir, &Profile::all_linear()).pretty();
    check(&out);
    for name in [
        "get<Any>",
        "get<(Any,Result<Any>)>",
        "get<Result<Any?>>",
        "get<Any!>",
        "get<Any?!>",
    ] {
        assert!(
            out.contains(&format!("\"name\": \"{name}\"")),
            "{name}:\n{out}"
        );
    }
    assert!(!out.contains("\"name\": \"get<Any?>\""), "{out}");
}

/// A future of a type parameter is read and resolved through the operations
/// on its erasure: a type parameter names nothing in a protocol key.
#[test]
fn erased_future_ops() {
    let ir = text::parse(
        "ir 1;\n\nclass Result<T> {}\n\nclass Kv<V> {\n  get<T>(key: str): future<T?>;\n  all<T>(): future<Result<T>>;\n  each(): future<arr<V>>;\n  text(): future<str>;\n  shadow<Box>(): future<Box?>;\n  run<T>(f: fn() -> future<T>): future<T>;\n  pick<T: Box>(): future<T>;\n}\n\nclass Box {}\n",
    )
    .unwrap();
    let out = json::lower(&ir, &Profile::all_linear()).pretty();
    check(&out);
    for name in [
        "get<Any?>",
        "resolve<Any?>",
        "get<Result<Any>>",
        "get<arr<Any>>",
        "get<str>",
        "get<Any>",
    ] {
        assert!(
            out.contains(&format!("\"name\": \"{name}\"")),
            "{name}:\n{out}"
        );
    }
    assert!(!out.contains("get<T"), "{out}");
    assert!(!out.contains("get<arr<V>>"), "{out}");
    // A type parameter shadowing a declaration is erased too.
    assert!(!out.contains("get<Box?>"), "{out}");
    // A function type's and a nested optional's type parameters are
    // erased too.
    let ir2 = text::parse(
        "ir 1;\n\nclass Kv {\n  call<T>(): future<fn(T) -> T>;\n  nested<T>(): future<T?!>;\n}\n",
    )
    .unwrap();
    let out2 = json::lower(&ir2, &Profile::all_linear()).pretty();
    check(&out2);
    for name in ["get<fn(Any)->Any>", "get<Any?!>"] {
        assert!(
            out2.contains(&format!("\"name\": \"{name}\"")),
            "{name}:\n{out2}"
        );
    }
    // Under GC handles the erased value is `anyref`, and its operations
    // keep the erasure's name and `externref` wire (§16).
    let gc = json::lower(&ir, &Profile::parse("handles = gc").unwrap()).pretty();
    check(&gc);
    assert!(gc.contains("\"name\": \"get<Any?>\""), "{gc}");
    assert!(gc.contains("\"anyref\""), "{gc}");
}

/// A future that never rejects is a `future<T>` to the bridge (§16): the
/// same operations, under the same names, and `err` for its rejection,
/// however the profile reports what an import throws.
#[test]
fn a_future_that_never_rejects_is_a_plain_future() {
    for profile in [
        "all-linear",
        "all-linear\nthrows = js",
        "all-host\nthrows = status",
    ] {
        let lowered = |src: &str| {
            let ir = text::parse(src).unwrap();
            validate::validate(&ir).unwrap();
            let out = json::lower(&ir, &Profile::parse(profile).unwrap()).pretty();
            check(&out);
            out
        };
        let never = lowered("ir 1;\n\nready(): future<bool, never>;\n");
        let plain = lowered("ir 1;\n\nready(): future<bool>;\n");
        assert!(never.contains("\"ty\": \"future<bool,never>\""), "{never}");
        assert_eq!(never.replace("future<bool,never>", "future<bool>"), plain);
        for name in ["get<bool>", "error<err>", "reject<err>"] {
            assert!(
                never.contains(&format!("\"name\": \"{name}\"")),
                "{name}:\n{never}"
            );
        }
    }
}

/// An export entry names the type and the namespace it exports by their
/// paths, and a type export has no member.
#[test]
fn an_export_names_its_type() {
    let src = r#"ir 1;
module "m" {
  interface _Foo {}
  interface Item {}
  @js(name = "Item") get item(): Item;
  namespace Types { interface Inner {} }
  class K {}
  export { _Foo as Foo, _Foo as default, Item, Types, K };
}
"#;
    let ir = text::parse(src).unwrap();
    validate::validate(&ir).unwrap();
    let out = json::lower(&ir, &Profile::all_linear());
    check(&out.pretty());
    let entry = |i: usize, name: &str, alias: Option<&str>, ty: Option<&str>, ns: Option<&str>| {
        let e = at(&out, &format!("decls[0].exports[{i}]"));
        let opt = |s: Option<&str>| s.map_or(Json::Null, |s| Json::Str(s.into()));
        let want = Json::Obj(vec![
            ("name".into(), Json::Str(name.into())),
            ("alias".into(), opt(alias)),
            ("type".into(), opt(ty)),
            ("namespace".into(), opt(ns)),
        ]);
        assert_eq!(*e, want);
    };
    entry(0, "_Foo", Some("Foo"), Some("\"m\"._Foo"), None);
    entry(1, "_Foo", Some("default"), Some("\"m\"._Foo"), None);
    entry(2, "Item", None, Some("\"m\".Item"), None);
    entry(3, "Types", None, None, Some("\"m\".Types"));
    entry(4, "K", None, Some("\"m\".K"), None);
    assert_eq!(
        *at(decl(&out, "\"m\"._Foo"), "kind"),
        Json::Str("interface".into())
    );
    let Json::Arr(members) = at(&out, "members") else {
        panic!("no members")
    };
    let keys = Vec::from_iter(members.iter().map(|m| at(m, "key").clone()));
    assert_eq!(keys, [Json::Str("get:item()".into())]);
}

/// A function type's operations are named for the type, without the
/// empties of where it stands, and with a result's own kept.
#[test]
fn fn_ops_are_named_for_the_fn_type() {
    let ir = text::parse(
        "ir 1;\n\nclass Probe {\n  a(cb: fn() -> u8?);\n  b(cb: (fn() -> u8?)?);\n  c(cb: (fn(u8))!);\n  \
         d(): (fn(str))?;\n}\n",
    )
    .unwrap();
    let out = json::lower(&ir, &Profile::all_linear()).pretty();
    check(&out);
    for has in [
        "\"trampoline\": \"tw:call:fn()->u8?\"",
        "\"trampoline\": \"tw:call:fn(u8)\"",
        "\"name\": \"fn()->u8?\"",
        "\"name\": \"fn(u8)\"",
        "\"name\": \"fn(str)\"",
        "\"fn\": \"fn()->u8?\"",
    ] {
        assert!(out.contains(has), "{has}:\n{out}");
    }
    for not in [
        "\"name\": \"fn()->u8\"",
        "\"name\": \"(fn()->u8?)\"",
        "\"name\": \"fn(str)?\"",
        "tw:call:fn(u8)!",
        "tw:call:(fn",
    ] {
        assert!(!out.contains(not), "{not}:\n{out}");
    }
}

/// Under `throws = status` an import's core leads with its status, and an
/// export's doesn't (§15).
#[test]
fn status_leads_import_cores() {
    let ir =
        text::parse("ir 1;\nclass C { f(): Str; }\nexport namespace app { g(): u32; }").unwrap();
    let p = Profile::parse("all-host\nthrows = status").unwrap();
    let out = json::lower(&ir, &p);
    check(&out.pretty());
    let get = |j: &Json, k: &str| match j {
        Json::Obj(fs) => fs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()),
        _ => None,
    };
    let Some(Json::Arr(members)) = get(&out, "members") else {
        panic!("no members");
    };
    let results = |key: &str| {
        let m = members
            .iter()
            .find(|m| get(m, "key") == Some(Json::Str(key.into())))
            .unwrap();
        let core = get(&get(m, "sig").unwrap(), "core").unwrap();
        get(&core, "results").unwrap()
    };
    let strs = |vs: &[&str]| Json::Arr(vs.iter().map(|v| Json::Str(v.to_string())).collect());
    assert_eq!(results("C#f()"), strs(&["i32", "externref"]));
    assert_eq!(results("app.g()"), strs(&["i32"]));
    // Which operations report one, for a generator to read.
    let status = get(&out, "status").unwrap();
    let Some(Json::Arr(groups)) = get(&status, "groups") else {
        panic!("no groups");
    };
    assert!(groups.contains(&Json::Str("tw:arr".into())));
    assert!(!groups.contains(&Json::Str("tw:box".into())));
}

/// Under `results = single` the status is slot 0, so a member whose own
/// slot 0 is a GC reference would spill it: it has no layout (§12).
#[test]
fn status_spills_slot_zero_under_single() {
    let ir = text::parse("ir 1;\nclass C { f(): str; n(): u32; }").unwrap();
    let p = Profile::parse("all-gc\nresults = single\nthrows = status").unwrap();
    let out = json::lower(&ir, &p);
    let get = |j: &Json, k: &str| match j {
        Json::Obj(fs) => fs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()),
        _ => None,
    };
    let Some(Json::Arr(members)) = get(&out, "members") else {
        panic!("no members");
    };
    let member = |key: &str| {
        members
            .iter()
            .find(|m| get(m, "key") == Some(Json::Str(key.into())))
            .unwrap()
            .clone()
    };
    let error = get(&member("C#f()"), "error").expect("an error");
    assert!(format!("{error:?}").contains("can't spill"), "{error:?}");
    let core = get(&get(&member("C#n()"), "sig").unwrap(), "core").unwrap();
    let strs = |vs: &[&str]| Json::Arr(vs.iter().map(|v| Json::Str(v.to_string())).collect());
    assert_eq!(get(&core, "results").unwrap(), strs(&["i32"]));
    assert_eq!(get(&core, "spill").unwrap(), strs(&["i32"]));
}

/// The value at `path` (`members[0].sig.params[1].repr`).
fn at<'j>(j: &'j Json, path: &str) -> &'j Json {
    let mut j = j;
    for seg in path.split('.') {
        let (key, index) = match seg.split_once('[') {
            Some((key, i)) => (key, Some(i.trim_end_matches(']').parse::<usize>().unwrap())),
            None => (seg, None),
        };
        j = match j {
            Json::Obj(fs) => fs
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v)
                .unwrap_or_else(|| panic!("no `{key}` of `{path}` in {}", j.pretty())),
            _ => panic!("`{key}` of `{path}` isn't in an object"),
        };
        if let Some(i) = index {
            let Json::Arr(xs) = j else {
                panic!("`{key}` of `{path}` isn't an array")
            };
            j = &xs[i];
        }
    }
    j
}

/// The member keyed `key`.
fn member<'j>(j: &'j Json, key: &str) -> &'j Json {
    let Json::Arr(ms) = at(j, "members") else {
        panic!("no members")
    };
    ms.iter()
        .find(|m| *at(m, "key") == Json::Str(key.into()))
        .unwrap_or_else(|| panic!("no member `{key}`"))
}

/// The declaration at `path`.
fn decl<'j>(j: &'j Json, path: &str) -> &'j Json {
    let Json::Arr(ds) = at(j, "decls") else {
        panic!("no decls")
    };
    ds.iter()
        .find(
            |d| matches!(d, Json::Obj(fs) if fs.contains(&("path".into(), Json::Str(path.into())))),
        )
        .unwrap_or_else(|| panic!("no declaration `{path}`"))
}

fn import(module: &str, name: &str) -> Json {
    Json::Obj(vec![
        ("module".into(), Json::Str(module.into())),
        ("name".into(), Json::Str(name.into())),
    ])
}

fn wire(vs: &[&str]) -> Json {
    Json::Arr(vs.iter().map(|v| Json::Str((*v).into())).collect())
}

/// A type parameter names nothing outside its member, so the operations of
/// a function type or a box over one are its erasure's (§13, §18), in name
/// and in layout: `blockConcurrencyWhile<T>(callback: () => Promise<T>)`,
/// `QueuingStrategy<T>`'s `size?: (chunk: T) => number` and
/// `NodeListOf<TNode>`'s `forEach`.
#[test]
fn ops_over_a_type_parameter_are_the_erasures() {
    let ir = text::parse(
        "ir 1;\n\nclass DurableObjectState {\n  blockConcurrencyWhile<T>(callback: fn() -> future<T>): future<T>;\n}\n\n\
         interface QueuingStrategy<T> {\n  get size(): (fn(T) -> f64)?;\n}\n\n\
         interface NodeListOf<TNode> {\n  forEach(callbackfn: fn(TNode, f64, NodeListOf<TNode>));\n  keys(): Arr<TNode>;\n}\n",
    )
    .unwrap();
    validate::validate(&ir).unwrap();
    for profile in ["all-linear", "all-gc", "all-host"] {
        let out = json::lower(&ir, &Profile::parse(profile).unwrap());
        check(&out.pretty());
        let handle = match profile {
            "all-linear" => "i32",
            "all-gc" => "anyref",
            _ => "externref",
        };

        // A function the language provides: its trampoline and its box.
        let m = member(
            &out,
            "DurableObjectState#blockConcurrencyWhile(fn()->future<T>)",
        );
        let cb = at(m, "sig.params[1].repr");
        assert_eq!(*at(cb, "ty"), Json::Str("fn()->future<T>".into()));
        assert_eq!(*at(cb, "fn"), Json::Str("fn()->future<Any>".into()));
        assert_eq!(
            *at(cb, "trampoline"),
            Json::Str("tw:call:fn()->future<Any>".into())
        );
        assert_eq!(*at(cb, "box.import"), import("tw:box", "fn()->future<Any>"));
        assert_eq!(
            *at(cb, "unbox.import"),
            import("tw:unbox", "fn()->future<Any>")
        );
        assert_eq!(*at(cb, "result.get"), import("tw:future", "get<Any>"));
        assert_eq!(
            *at(cb, "result.resolve"),
            import("tw:future", "resolve<Any>")
        );

        // A function JS provides: its call, typed as the erasure's.
        let m = member(&out, "QueuingStrategy#get:size()");
        let size = at(m, "sig.results[0].repr");
        assert_eq!(*at(size, "ty"), Json::Str("(fn(T)->f64)?".into()));
        assert_eq!(*at(size, "call"), import("tw:call", "fn(Any)->f64"));
        assert_eq!(
            *at(size, "op.core.params"),
            wire(&["externref", "externref"])
        );
        assert_eq!(*at(size, "op.params[1].repr.ty"), Json::Str("Any".into()));
        // The type as it's written keeps the parameter, for a surface.
        assert_eq!(*at(size, "params[0].kind"), Json::Str("erased".into()));

        let m = member(&out, "NodeListOf#forEach(fn(TNode,f64,NodeListOf<TNode>))");
        let cb = at(m, "sig.params[1].repr");
        assert_eq!(
            *at(cb, "trampoline"),
            Json::Str("tw:call:fn(Any,f64,NodeListOf<Any>)".into())
        );
        assert_eq!(
            *at(cb, "op.core.params"),
            wire(&[handle, "externref", "f64", "externref"])
        );

        // A box over a type parameter.
        let m = member(&out, "NodeListOf#keys()");
        let keys = at(m, "sig.results[0].repr");
        assert_eq!(*at(keys, "box"), import("tw:box", "arr<Any>"));
        assert_eq!(*at(keys, "unbox"), import("tw:unbox", "arr<Any>"));
    }
}

/// An enum's `box` takes the enum as the language gives it, a function
/// arm as its handle, and its `unbox` gives it as JS does (§13, §18):
/// `type TimerHandler = string | Function` and
/// `type ExportValue = Function | Global | Memory | Table`.
#[test]
fn an_enums_box_takes_the_languages_layout() {
    let ir = text::parse(
        "ir 1;\n\nenum TimerHandler {\n  Str(str);\n  Fn(fn() -> Any);\n}\n\n\
         namespace WebAssembly {\n  class Global {}\n  class Memory {}\n  class Table {}\n\n  \
         enum ExportValue {\n    Fn(fn() -> Any);\n    Global(Global);\n    Memory(Memory);\n    Table(Table);\n  }\n}\n",
    )
    .unwrap();
    validate::validate(&ir).unwrap();

    let out = json::lower(&ir, &Profile::all_linear());
    check(&out.pretty());
    let e = decl(&out, "TimerHandler");
    assert_eq!(*at(e, "box.import"), import("tw:box", "TimerHandler"));
    assert_eq!(*at(e, "box.params"), wire(&["i32", "i32", "i32"]));
    assert_eq!(*at(e, "box.results"), wire(&["externref"]));
    assert_eq!(
        *at(e, "unbox.results"),
        wire(&["i32", "i32", "i32", "externref"])
    );
    // As JS gives it, a function to call; as the language does, its handle,
    // with the trampoline the bridge calls.
    assert_eq!(*at(e, "layout.arms[1].payload[0].provided"), Json::Null);
    assert_eq!(
        *at(e, "layout.arms[1].payload[0].call"),
        import("tw:call", "fn()->Any")
    );
    assert_eq!(
        *at(e, "boxed.arms[1].payload[0].provided"),
        Json::Str("linear".into())
    );
    assert_eq!(
        *at(e, "boxed.arms[1].payload[0].trampoline"),
        Json::Str("tw:call:fn()->Any".into())
    );

    let gc = json::lower(&ir, &Profile::all_gc());
    let e = decl(&gc, "WebAssembly.ExportValue");
    assert_eq!(*at(e, "box.params"), wire(&["i32", "anyref", "externref"]));
    assert_eq!(*at(e, "unbox.results"), wire(&["i32", "externref"]));

    let host = json::lower(
        &ir,
        &Profile::parse("all-host\nresults = single\nthrows = js").unwrap(),
    );
    let e = decl(&host, "WebAssembly.ExportValue");
    assert_eq!(
        *at(e, "boxed.arms[0].payload[0].trampoline"),
        Json::Str("tw:call:fn()->Any".into())
    );

    // An enum the two ways lay out alike has the one layout.
    let plain = text::parse("ir 1;\n\nenum Body {\n  Text(str);\n  Size(f64);\n}\n").unwrap();
    let out = json::lower(&plain, &Profile::all_linear()).pretty();
    assert!(!out.contains("\"boxed\""), "{out}");
}

/// A box and a resolved future take what they hold as the language gives
/// it, so a function there is the language's, with its trampoline (§18):
/// `tailStream?(event): TailEventHandlerType | Promise<TailEventHandlerType>`.
#[test]
fn a_box_and_a_resolve_take_the_languages_function() {
    let ir = text::parse(
        "ir 1;\n\nnamespace TailStream {\n  class Onset {}\n  class Outcome {}\n\n  interface TailEvent<Event> {\n    get event(): Event;\n  }\n\n  \
         interface TailEventHandlerObject {}\n\n  enum EventType {\n    Onset(Onset);\n    Outcome(Outcome);\n  }\n\n  \
         type TailEventHandler<Event = EventType> = fn(TailEvent<Event>) -> future<unit>?;\n\n  \
         enum TailEventHandlerType {\n    TailEventHandler(TailEventHandler);\n    TailEventHandlerObject(TailEventHandlerObject);\n  }\n}\n\n\
         enum TailEventHandlerTypeOrFuture {\n  TailEventHandlerType(TailStream.TailEventHandlerType);\n  Future(future<TailStream.TailEventHandlerType>);\n}\n\n\
         class WorkerEntrypoint {\n  tailStream(event: TailStream.TailEvent<TailStream.Onset>): TailEventHandlerTypeOrFuture;\n}\n\n\
         listeners(p: Arr<fn()>);\n",
    )
    .unwrap();
    validate::validate(&ir).unwrap();
    let handler = "fn(TailStream.TailEvent<TailStream.EventType>)->future<unit>?";
    for profile in ["all-linear", "all-gc", "all-host"] {
        let out = json::lower(&ir, &Profile::parse(profile).unwrap());
        check(&out.pretty());
        let m = member(
            &out,
            "WorkerEntrypoint#tailStream(TailStream.TailEvent<TailStream.Onset>)",
        );
        let future = at(m, "sig.results[0].repr.enum.arms[1].payload[0]");
        assert_eq!(
            *at(future, "resolve"),
            import("tw:future", "resolve<TailStream.TailEventHandlerType>")
        );
        // JS gives the future, so the function it holds is JS's.
        assert_eq!(
            *at(future, "value.enum.arms[0].payload[0].call"),
            import("tw:call", handler)
        );
        // `resolve` takes the language's.
        assert_eq!(
            *at(future, "resolved.enum.arms[0].payload[0].trampoline"),
            Json::Str(format!("tw:call:{handler}"))
        );

        let m = member(&out, "listeners(Arr<fn()>)");
        let p = at(m, "sig.params[0].repr");
        assert_eq!(*at(p, "box"), import("tw:box", "arr<fn()>"));
        assert_eq!(*at(p, "inner.elem.call"), import("tw:call", "fn()"));
        assert_eq!(
            *at(p, "boxed.elem.trampoline"),
            Json::Str("tw:call:fn()".into())
        );
    }
    // A box and a future that hold no function are the same both ways.
    let plain = text::parse("ir 1;\n\nf(p: Arr<str>): future<arr<str>>;\n").unwrap();
    let out = json::lower(&plain, &Profile::all_linear()).pretty();
    assert!(!out.contains("\"boxed\""), "{out}");
    assert!(!out.contains("\"resolved\""), "{out}");
}

/// A function type over a type parameter named like a declaration isn't
/// the function type over that declaration: `ExportedHandler<Env>`'s
/// `fetch?: ExportedHandlerFetchHandler<Env>` beside `interface Env`.
#[test]
fn a_type_parameter_named_like_a_declaration_is_erased() {
    let ir = text::parse(
        "ir 1;\n\nclass Request {}\n\ninterface Env {}\n\n\
         type ExportedHandlerFetchHandler<Env = Any> = fn(Request, Env) -> f64;\n\n\
         interface ExportedHandler<Env = Any> {\n  get fetch(): ExportedHandlerFetchHandler<Env>?;\n  \
         set fetch(value: ExportedHandlerFetchHandler<Env>);\n}\n\n\
         serve(handler: fn(Request, Env) -> f64);\n",
    )
    .unwrap();
    validate::validate(&ir).unwrap();
    for profile in ["all-linear", "all-gc", "all-host"] {
        let out = json::lower(&ir, &Profile::parse(profile).unwrap());
        check(&out.pretty());
        let handle = match profile {
            "all-linear" => "i32",
            "all-gc" => "anyref",
            _ => "externref",
        };
        let get = at(
            member(&out, "ExportedHandler#get:fetch()"),
            "sig.results[0].repr",
        );
        assert_eq!(*at(get, "call"), import("tw:call", "fn(Request,Any)->f64"));
        assert_eq!(
            *at(get, "op.core.params"),
            wire(&["externref", "externref", "externref"])
        );
        let set = at(
            member(&out, "ExportedHandler#set:fetch(fn(Request,Env)->f64)"),
            "sig.params[1].repr",
        );
        assert_eq!(
            *at(set, "trampoline"),
            Json::Str("tw:call:fn(Request,Any)->f64".into())
        );
        assert_eq!(
            *at(set, "op.core.params"),
            wire(&[handle, "externref", "externref"])
        );
        assert_eq!(*at(set, "op.params[2].repr.kind"), Json::Str("host".into()));
        assert_eq!(*at(set, "op.params[2].repr.of"), Json::Str("any".into()));
        // The declaration's own.
        let serve = at(
            member(&out, "serve(fn(Request,Env)->f64)"),
            "sig.params[0].repr",
        );
        assert_eq!(
            *at(serve, "trampoline"),
            Json::Str("tw:call:fn(Request,Env)->f64".into())
        );
        assert_eq!(
            *at(serve, "op.params[2].repr.of"),
            Json::Str("interface".into())
        );
    }
}

/// A future's operations and the callback it holds are named by the one
/// erasure, wherever the type parameter stands in the value.
#[test]
fn a_future_and_its_callback_share_the_erasure() {
    let ir = text::parse(
        "ir 1;\n\nclass Box<T> {}\n\nclass C<T> {\n  m(p: future<fn(T)>);\n}\n\n\
         a<T>(): future<Box<fn(T) -> T>>;\nd<U>(): future<Box<fn(U) -> U>>;\n",
    )
    .unwrap();
    validate::validate(&ir).unwrap();
    let out = json::lower(&ir, &Profile::all_linear());
    check(&out.pretty());
    let p = at(member(&out, "C#m(future<fn(T)>)"), "sig.params[1].repr");
    assert_eq!(*at(p, "resolve"), import("tw:future", "resolve<fn(Any)>"));
    assert_eq!(
        *at(p, "value.trampoline"),
        Json::Str("tw:call:fn(Any)".into())
    );
    for key in ["a()", "d()"] {
        let r = at(member(&out, key), "sig.results[0].repr");
        assert_eq!(*at(r, "get"), import("tw:future", "get<Box<fn(Any)->Any>>"));
        assert_eq!(
            *at(r, "resolve"),
            import("tw:future", "resolve<Box<fn(Any)->Any>>")
        );
    }
}

/// A recursive function alias reaches a box or a future of itself: its
/// layouts, each way, are under `recs`, and what a box of it takes is
/// written once.
#[test]
fn a_recursive_alias_in_a_box_or_a_future_ends() {
    let ir = text::parse(
        "ir 1;\n\ntype A = fn(future<A>);\n\ntype F = fn(Arr<fn(F)>);\n\nexport x(p: A, q: F);\n\ny(p: A, q: F);\n",
    )
    .unwrap();
    validate::validate(&ir).unwrap();
    for profile in ["all-linear", "all-gc", "all-host"] {
        let out = json::lower(&ir, &Profile::parse(profile).unwrap());
        check(&out.pretty());
        let m = member(&out, "x(fn(future<A>),fn(Arr<fn(F)>))");
        let future = at(m, "sig.params[0].repr.params[0]");
        assert_eq!(*at(future, "value.kind"), Json::Str("rec".into()));
        assert!(!future.pretty().contains("\"resolved\""));
        // `q` is JS's function, so its argument is the language's box:
        // `tw:box` takes the language's functions, where `inner` has JS's.
        let arr = at(m, "sig.params[1].repr.params[0]");
        assert_eq!(*at(arr, "inner.elem.provided"), Json::Null);
        assert_ne!(*at(arr, "boxed.elem.provided"), Json::Null);
        assert!(
            matches!(at(arr, "boxed.elem.trampoline"), Json::Str(t) if t.starts_with("tw:call:fn("))
        );
    }
}

/// The back-edge of an alias whose recursion grows (§13) is its erased
/// reading: one function type under `recs`, whatever the arguments of
/// the references that reach it, and the declaration says it `"grows"`.
#[test]
fn a_growing_alias_is_laid_out_once() {
    let src = "ir 1;\n\ntype Grow<T> = fn(Grow<arr<T>>);\n\ntype Feed<T> = fn(T, Feed<arr<T>>);\n\ntype Next<T> = fn(Next<T>, T);\n\ngrow(g: Grow<f64>, f: Feed<str>, n: Next<f64>);\n";
    // The layouts of a growing alias's instantiations have no end.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let ir = text::parse(src).unwrap();
        validate::validate(&ir).unwrap();
        let _ = tx.send(json::lower(&ir, &Profile::parse("all-gc").unwrap()));
    });
    let out = rx
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("the lowered JSON has no end");
    check(&out.pretty());
    let Json::Arr(recs) = at(&out, "recs") else {
        panic!("no recs")
    };
    let mut tys: Vec<&Json> = recs.iter().map(|r| at(r, "ty")).collect();
    tys.sort_by_key(|t| t.pretty());
    let fns = ["fn(Any,Feed<Any>)", "fn(Grow<Any>)", "fn(Next<f64>,f64)"];
    assert_eq!(
        tys,
        fns.map(|f| Json::Str(f.into())).iter().collect::<Vec<_>>()
    );
    for (alias, grows) in [("Grow", true), ("Feed", true), ("Next", false)] {
        assert_eq!(
            *at(decl(&out, alias), "grows"),
            Json::Bool(grows),
            "{alias}"
        );
        assert_eq!(*at(decl(&out, alias), "recursive"), Json::Bool(true));
    }
    let m = member(
        &out,
        "grow(fn(Grow<arr<f64>>),fn(str,Feed<arr<str>>),fn(Next<f64>,f64))",
    );
    let g = at(m, "sig.params[0].repr");
    assert_eq!(*at(g, "fn"), Json::Str("fn(Grow<Any>)".into()));
    assert_eq!(
        *at(g, "trampoline"),
        Json::Str("tw:call:fn(Grow<Any>)".into())
    );
    assert_eq!(*at(g, "params[0].kind"), Json::Str("rec".into()));
    assert_eq!(*at(g, "params[0].fn"), Json::Str("fn(Grow<Any>)".into()));
    let f = at(m, "sig.params[1].repr");
    assert_eq!(
        *at(f, "trampoline"),
        Json::Str("tw:call:fn(str,Feed<Any>)".into())
    );
    assert_eq!(*at(f, "params[0].kind"), Json::Str("str".into()));
    assert_eq!(
        *at(f, "params[1].fn"),
        Json::Str("fn(Any,Feed<Any>)".into())
    );
    let n = at(m, "sig.params[2].repr");
    assert_eq!(
        *at(n, "trampoline"),
        Json::Str("tw:call:fn(Next<f64>,f64)".into())
    );
}

/// A profile's `rename.*` names the protocol for the bridge and for a
/// generator alike (§12, §19), so the JSON gives each name as renamed.
#[test]
fn protocol_names_are_the_profiles() {
    let ir = text::parse("ir 1;\n\nf(cb: fn(u8));\n").unwrap();
    let p = Profile::parse("all-linear, rename.tw:box = my:box, rename.tw:call:fn(u8) = cb_u8")
        .unwrap();
    let out = json::lower(&ir, &p);
    let cb = at(member(&out, "f(fn(u8))"), "sig.params[0].repr");
    assert_eq!(*at(cb, "trampoline"), Json::Str("cb_u8".into()));
    assert_eq!(*at(cb, "box.import"), import("my:box", "fn(u8)"));
    // A name the profile leaves is the default.
    assert_eq!(*at(cb, "unbox.import"), import("tw:unbox", "fn(u8)"));
    assert_eq!(
        *at(member(&out, "f(fn(u8))"), "module"),
        Json::Str("tw:js/global".into())
    );
}

/// Every string of `j` but a doc comment, with where it is.
fn strings(j: &Json, at: &str, out: &mut Vec<(String, String)>) {
    match j {
        Json::Str(s) => out.push((at.into(), s.clone())),
        Json::Arr(xs) => {
            for (i, x) in xs.iter().enumerate() {
                strings(x, &format!("{at}[{i}]"), out);
            }
        }
        Json::Obj(fs) => {
            for (k, v) in fs.iter().filter(|(k, _)| k != "doc") {
                strings(v, &format!("{at}.{k}"), out);
            }
        }
        _ => {}
    }
}

/// With every group and the callback's export renamed, no default is left
/// anywhere the JSON names the protocol: a member's module, a box's, a
/// future's and a function type's operations, a `throws`' tag or its
/// `read` and `set`, and the status operations and their groups.
#[test]
fn no_protocol_name_is_left_at_its_default() {
    use ts_gen_abi::protocol::*;
    let ir = text::parse(
        "ir 1;\n\nenum E { @js(instance = TypeError) A(Str); @fallback B(Str); }\n\nexport class C {\n  new();\n}\n\n\
         f(cb: fn(u8) -> u8 throws E): fn(str);\n\ng(b: U8?): future<Str, E>;\n\n\
         h(c: C?) throws E;\n\nexport x(e: E): fn(u8) -> u8 throws E;\n",
    )
    .unwrap();
    validate::validate(&ir).unwrap();
    let groups = [
        GLOBAL,
        INSTANCEOF,
        DESTROY,
        CALL,
        BOX,
        UNBOX,
        UNBOX_UNCHECKED,
        TRY_UNBOX,
        NEW,
        ARR,
        IS,
        CONST,
        TAG,
        FUTURE,
        LOOP,
        RET,
        ERR,
    ];
    let trampoline = call_export("fn(u8)->u8|throws:E");
    for throws in ["tag", "js", "status"] {
        let mut profile = format!("all-linear\nthrows = {throws}\n");
        for name in groups.iter().copied().chain([trampoline.as_str()]) {
            let to = name.trim_start_matches(PREFIX);
            profile.push_str(&format!("rename.{name} = x:{to}\n"));
        }
        let p = Profile::parse(&profile).unwrap();
        let out = json::lower(&ir, &p);
        check(&out.pretty());
        let Json::Obj(fields) = &out else {
            panic!("not an object")
        };
        let mut found = Vec::new();
        for (k, v) in fields.iter().filter(|(k, _)| k != "profile") {
            strings(v, k, &mut found);
        }
        let left: Vec<_> = found
            .iter()
            .filter(|(_, s)| s.starts_with(PREFIX))
            .collect();
        assert!(left.is_empty(), "{throws}: {left:?}");
        let has = |s: &str| found.iter().any(|(_, f)| f == s);
        for name in ["x:js/global", "x:box", "x:unbox", "x:call", "x:future"] {
            assert!(has(name), "{throws}: no `{name}`");
        }
        assert!(has("x:call:fn(u8)->u8|throws:E"), "{throws}");
        assert_eq!(has("x:tag"), throws == "tag", "{throws}");
        assert_eq!(has("x:err"), throws != "tag", "{throws}");
        // The status of an operation is its default group's (§15).
        if throws == "status" {
            let b = at(member(&out, "g(U8?)"), "sig.params[0].repr");
            assert_eq!(*at(b, "box.status"), Json::Bool(false));
            assert_eq!(*at(b, "unbox.status"), Json::Bool(true));
            assert_eq!(*at(&out, "status.take"), import("x:err", ERR_GET));
            let Json::Arr(groups) = at(&out, "status.groups") else {
                panic!("no groups")
            };
            assert!(groups.contains(&Json::Str("x:arr".into())));
            assert!(!groups.contains(&Json::Str("x:box".into())));
        }
    }
}

/// An enum's static member is the enum's, as a class's is the class's: by
/// its owner.
#[test]
fn an_enums_static_member_names_its_owner() {
    let ir = text::parse(
        "ir 1;\n\nenum Color {\n  @js(\"r\") Red;\n  static parse(s: str): Color throws;\n  static get fallback(): Color;\n}\n\nenum Shade {\n  @js(\"d\") Dark;\n  static parse(n: f64): Shade throws;\n}\n\nclass Paint {\n  static parse(s: str): Paint throws;\n}\n\nnamespace ns {\n  enum Hue {\n    @js(\"w\") Warm;\n    static parse(s: str): Hue throws;\n  }\n  class Tint {\n    static parse(s: str): Tint throws;\n  }\n}\n\nmodule \"m\" {\n  enum Tone {\n    @js(\"l\") Low;\n    static parse(s: str): Tone throws;\n  }\n  class Cast {\n    static parse(s: str): Cast throws;\n  }\n  export { Tone, Cast };\n}\n",
    )
    .unwrap();
    let out = json::lower(&ir, &Profile::all_linear());
    check(&out.pretty());
    let str = |s: &str| Json::Str(s.into());
    for (key, owner) in [
        ("Color.parse(str)", "Color"),
        ("Color.get:fallback()", "Color"),
        ("Shade.parse(f64)", "Shade"),
        ("Paint.parse(str)", "Paint"),
        ("ns.Hue.parse(str)", "ns.Hue"),
        ("ns.Tint.parse(str)", "ns.Tint"),
        ("Tone.parse(str)", "\"m\".Tone"),
        ("Cast.parse(str)", "\"m\".Cast"),
    ] {
        let m = member(&out, key);
        assert_eq!(*at(m, "owner"), str(owner), "{key}");
        assert_eq!(*at(m, "static"), Json::Bool(true), "{key}");
    }
    for (of_enum, of_class) in [
        ("ns.Hue.parse(str)", "ns.Tint.parse(str)"),
        ("Tone.parse(str)", "Cast.parse(str)"),
    ] {
        for field in ["scope", "namespace"] {
            assert_eq!(
                at(member(&out, of_enum), field),
                at(member(&out, of_class), field),
                "{of_enum} {field}"
            );
        }
    }
}

/// A constant states its features and its deprecation as a member does:
/// each only where it has one.
#[test]
fn a_constant_states_its_features_and_its_deprecation() {
    let ir = text::parse(
        "ir 1;\n@feature(\"dom\")\nclass Node {\n  /// An element.\n  @feature(\"nodes\", \"a b\")\n  @deprecated(\"Use `nodeType`.\")\n  static const ELEMENT_NODE: u16 = 1;\n  static const TEXT_NODE: u16 = 3;\n}\nnamespace ns {\n  @deprecated\n  const HALF: f32 = 0.5;\n}\n",
    )
    .unwrap();
    validate::validate(&ir).unwrap();
    let str = |s: &str| Json::Str(s.into());
    let fields = |fs: &[(&str, Json)]| {
        Json::Obj(fs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
    };
    let out = json::lower(&ir, &Profile::all_host());
    check(&out.pretty());
    let Json::Arr(ms) = at(&out, "members") else {
        panic!("no members")
    };
    // The class's feature is the class's alone.
    assert_eq!(
        ms[0],
        fields(&[
            ("owner", str("Node")),
            ("scope", Json::Null),
            ("namespace", Json::Arr(Vec::new())),
            ("kind", str("const")),
            ("name", str("ELEMENT_NODE")),
            ("static", Json::Bool(true)),
            ("type", str("u16")),
            ("value", Json::Int(1)),
            ("doc", str("An element.")),
            ("features", Json::Arr(vec![str("nodes"), str("a b")])),
            ("deprecated", fields(&[("note", str("Use `nodeType`."))])),
        ])
    );
    let stated = |m: &Json| {
        let Json::Obj(fs) = m else { panic!() };
        let of = |k: &str| fs.iter().find(|(f, _)| f == k).map(|(_, v)| v.clone());
        (of("features"), of("deprecated"))
    };
    assert_eq!(stated(&ms[1]), (None, None));
    assert_eq!(
        stated(&ms[2]),
        (None, Some(fields(&[("note", Json::Null)])))
    );
}

/// A constant is a member with its name, its type and its value, where it
/// is declared among the others, and nothing of a call.
#[test]
fn a_constant_is_a_member_without_a_key() {
    let ir = text::parse(
        "ir 1;\n\nclass Node {\n  get nodeType(): u16;\n  /// An element.\n  static const ELEMENT_NODE: u16 = 1;\n  static make(): Node;\n}\n\nnamespace ns {\n  const HALF: f32 = 0.5;\n  const HUGE: f64 = 1e21;\n  const LEAST: i64 = -9223372036854775808;\n}\n\nenum Filter {\n  @js(\"a\") Accept;\n  static const \"filter-accept\": f64 = 1;\n}\n\nmodule \"m\" {\n  namespace n {\n    const LEVEL: i8 = -3;\n  }\n  export { n };\n}\n",
    )
    .unwrap();
    validate::validate(&ir).unwrap();
    let str = |s: &str| Json::Str(s.into());
    let fields = |fs: &[(&str, Json)]| {
        Json::Obj(fs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
    };
    let float = |n: f64| Json::Float(ts_gen_abi::ir::Float::new(n).unwrap());
    for profile in [
        Profile::all_host(),
        Profile::all_linear(),
        Profile::all_gc(),
    ] {
        let out = json::lower(&ir, &profile);
        check(&out.pretty());
        let Json::Arr(ms) = at(&out, "members") else {
            panic!("no members")
        };
        let kinds: Vec<&Json> = ms.iter().map(|m| at(m, "kind")).collect();
        let kind = [
            "get", "const", "method", "const", "const", "const", "const", "const",
        ];
        assert_eq!(
            kinds,
            kind.iter()
                .map(|k| str(k))
                .collect::<Vec<_>>()
                .iter()
                .collect::<Vec<_>>()
        );
        assert_eq!(
            ms[1],
            fields(&[
                ("owner", str("Node")),
                ("scope", Json::Null),
                ("namespace", Json::Arr(Vec::new())),
                ("kind", str("const")),
                ("name", str("ELEMENT_NODE")),
                ("static", Json::Bool(true)),
                ("type", str("u16")),
                ("value", Json::Int(1)),
                ("doc", str("An element.")),
            ])
        );
        let rest = [
            (
                Json::Null,
                None,
                vec!["ns"],
                "HALF",
                false,
                "f32",
                float(0.5),
            ),
            (
                Json::Null,
                None,
                vec!["ns"],
                "HUGE",
                false,
                "f64",
                float(1e21),
            ),
            (
                Json::Null,
                None,
                vec!["ns"],
                "LEAST",
                false,
                "i64",
                Json::Int(i64::MIN),
            ),
            (
                str("Filter"),
                None,
                vec![],
                "filter-accept",
                true,
                "f64",
                Json::Int(1),
            ),
            (
                Json::Null,
                Some("m"),
                vec!["n"],
                "LEVEL",
                false,
                "i8",
                Json::Int(-3),
            ),
        ];
        for (m, (owner, scope, ns, name, is_static, ty, value)) in ms[3..].iter().zip(rest) {
            assert_eq!(
                *m,
                fields(&[
                    ("owner", owner),
                    ("scope", scope.map_or(Json::Null, str)),
                    ("namespace", Json::Arr(ns.into_iter().map(str).collect())),
                    ("kind", str("const")),
                    ("name", str(name)),
                    ("static", Json::Bool(is_static)),
                    ("type", str(ty)),
                    ("value", value),
                    ("doc", Json::Null),
                ])
            );
        }
    }
    let out = json::lower(&ir, &Profile::all_host()).pretty();
    for line in [
        "\"value\": 0.5,",
        "\"value\": 1e21,",
        "\"value\": -9223372036854775808,",
    ] {
        assert!(out.contains(line), "{line}: {out}");
    }
}

/// A base is a reference to its declaration, as a type argument naming a
/// class is: its path, an alias followed to what it names, the IR that
/// declares it and its own arguments.
#[test]
fn a_base_is_a_reference_to_its_declaration() {
    let ir = text::parse(
        "ir 1;\n\nnamespace ns {\n  interface Base<K> {\n    get k(): K;\n  }\n  interface Kid extends Base<f64> {}\n}\n\ninterface Plain {}\n\ninterface Top<T> extends ns.Base<T>, Plain {}\n\ntype Listed<T> = ns.Base<Plain>;\n\ninterface Via extends Listed<str> {}\n\ninterface Far extends \"m<n\".MBase<f64> {}\n\nmodule \"m<n\" {\n  class MBase<K> {\n    get k(): K;\n  }\n  class MKid extends MBase<str> {}\n  export { MBase, MKid };\n}\n",
    )
    .unwrap();
    let out = json::lower(&ir, &Profile::all_linear());
    check(&out.pretty());
    let paths = |d: &str| -> Vec<String> {
        let Json::Arr(bases) = at(decl(&out, d), "extends") else {
            panic!("no bases")
        };
        let path = |b: &Json| match at(b, "path") {
            Json::Str(p) => p.clone(),
            _ => panic!("no path"),
        };
        bases.iter().map(path).collect()
    };
    assert_eq!(paths("ns.Kid"), ["ns.Base"]);
    assert_eq!(paths("Top"), ["ns.Base", "Plain"]);
    assert_eq!(paths("Via"), ["ns.Base"]);
    assert_eq!(paths("\"m<n\".MKid"), ["\"m<n\".MBase"]);
    assert_eq!(paths("Far"), ["\"m<n\".MBase"]);
    for d in ["ns.Kid", "Top", "Via", "Far", "\"m<n\".MKid"] {
        for b in paths(d) {
            decl(&out, &b);
        }
    }
    assert!(!out.pretty().contains("extendsArgs"));
    let arg = |d: &str, base: usize| match at(decl(&out, d), &format!("extends[{base}]")) {
        Json::Obj(fs) => fs.iter().find_map(|(k, args)| match args {
            Json::Arr(args) if k == "args" => Some(at(&args[0], "of").clone()),
            _ => None,
        }),
        _ => panic!("no base"),
    };
    let of = |s: &str| Some(Json::Str(s.into()));
    assert_eq!(arg("ns.Kid", 0), of("box"));
    assert_eq!(arg("Top", 0), of("param"));
    assert_eq!(arg("Top", 1), None);
    assert_eq!(arg("Via", 0), of("interface"));
    assert_eq!(
        *at(decl(&out, "Top"), "extends[1].of"),
        Json::Str("interface".into())
    );
    assert_eq!(
        *at(decl(&out, "\"m<n\".MKid"), "extends[0].of"),
        Json::Str("class".into())
    );
}

/// A base says which IR declares it: a lib and the IR can each declare a
/// type at one path.
#[test]
fn a_base_names_the_ir_that_declares_it() {
    let lib =
        text::parse("ir 1;\nlib std;\n\ninterface Disposable {}\n\nclass Error {}\n").unwrap();
    let ir = text::parse(
        "ir 1;\nwith std;\n\ninterface Disposable {}\n\ninterface Stub extends Disposable {}\n\nclass Failure extends Error {}\n",
    )
    .unwrap();
    let out = json::lower_with(&ir, &[&lib], &Profile::all_linear());
    assert_eq!(
        *at(decl(&out, "Stub"), "extends[0].path"),
        Json::Str("Disposable".into())
    );
    assert_eq!(*at(decl(&out, "Stub"), "extends[0].lib"), Json::Null);
    assert_eq!(
        *at(decl(&out, "Failure"), "extends[0].path"),
        Json::Str("Error".into())
    );
    assert_eq!(
        *at(decl(&out, "Failure"), "extends[0].lib"),
        Json::Str("std".into())
    );
}

/// A struct is a declaration of its fields, and is laid out wherever it is
/// named as the tuple of their types that names each element's property
/// (§4). It is boxed under its path, as an enum is.
#[test]
fn a_struct_is_its_fields_and_a_tuple_that_names_them() {
    let src = r#"ir 1;
/// A point.
@feature("geometry")
struct Point {
  /// Across.
  x: f64;
  @deprecated("Unused.")
  "the-label": str?;
}
struct Handler {
  on: fn(Point) -> u8;
  at: Point;
}
namespace geo {
  struct Line { from: .Point; to: Mark; }
  struct Mark { n: u32; }
}
class Promise<T> {}
class Canvas {
  draw(p: Point, all: arr<Point>?): Point?;
  wait(): Promise<Point>;
  pair(t: (f64, str?));
}
module "m" {
  struct Size { w: u32; }
  resize(s: Size): Size;
  export { Size, Size as default, resize };
}
"#;
    let ir = text::parse(src).unwrap();
    validate::validate(&ir).unwrap();
    let out = json::lower(&ir, &Profile::all_linear());
    check(&out.pretty());
    let s = |v: &str| Json::Str(v.into());

    let point = decl(&out, "Point");
    assert_eq!(*at(point, "kind"), s("struct"));
    assert_eq!(*at(point, "name"), s("Point"));
    assert_eq!(*at(point, "module"), Json::Null);
    assert_eq!(*at(point, "doc"), s("A point."));
    assert_eq!(*at(point, "features"), Json::Arr(vec![s("geometry")]));
    let Json::Arr(fields) = at(point, "fields") else {
        panic!("no fields")
    };
    assert_eq!(
        fields[0],
        Json::Obj(vec![
            ("name".into(), s("x")),
            ("type".into(), s("f64")),
            ("doc".into(), s("Across.")),
        ])
    );
    assert_eq!(*at(&fields[1], "name"), s("the-label"));
    assert_eq!(*at(&fields[1], "type"), s("str?"));
    assert_eq!(*at(&fields[1], "deprecated.note"), s("Unused."));
    assert_eq!(fields.len(), 2);
    // The layout is the tuple's, under the struct's path.
    let names = Json::Arr(vec![s("x"), s("the-label")]);
    assert_eq!(*at(point, "repr.kind"), s("tuple"));
    assert_eq!(*at(point, "repr.ty"), s("Point"));
    assert_eq!(*at(point, "repr.fields"), names);
    assert_eq!(*at(point, "repr.wire"), wire(&["f64", "i32", "i32"]));
    assert_eq!(*at(point, "repr.elems[0].kind"), s("scalar"));
    assert_eq!(*at(point, "repr.elems[1].ty"), s("str?"));
    assert_eq!(*at(point, "box.import"), import("tw:box", "Point"));
    assert_eq!(*at(point, "box.params"), wire(&["f64", "i32", "i32"]));
    assert_eq!(*at(point, "box.results"), wire(&["externref"]));
    assert_eq!(*at(point, "unbox.import"), import("tw:unbox", "Point"));
    assert_eq!(*at(point, "unbox.params"), wire(&["externref"]));
    assert_eq!(*at(point, "unbox.results"), wire(&["f64", "i32", "i32"]));
    assert!(!point.pretty().contains("\"boxed\""));

    // Wherever it is named: a parameter, an element, a result, a field.
    let draw = member(&out, "Canvas#draw(Point,arr<Point>?)");
    let p = at(draw, "sig.params[1].repr");
    assert_eq!(p, at(point, "repr"));
    assert_eq!(*at(draw, "sig.params[2].repr.elem.fields"), names);
    let result = at(draw, "sig.results[0].repr");
    assert_eq!(*at(result, "ty"), s("Point?"));
    assert_eq!(*at(result, "fields"), names);
    assert_eq!(*at(result, "nullable"), Json::Bool(true));
    assert_eq!(*at(result, "wire"), wire(&["i32", "f64", "i32", "i32"]));
    let line = decl(&out, "geo.Line");
    assert_eq!(*at(line, "fields[0].type"), s("Point"));
    assert_eq!(*at(line, "fields[1].type"), s("geo.Mark"));
    assert_eq!(at(line, "repr.elems[0]"), at(point, "repr"));
    assert_eq!(*at(line, "repr.elems[1].fields"), Json::Arr(vec![s("n")]));
    assert_eq!(*at(line, "box.import"), import("tw:box", "geo.Line"));
    // A tuple's elements have no names.
    let pair = at(
        member(&out, "Canvas#pair((f64,str?))"),
        "sig.params[1].repr",
    );
    assert_eq!(*at(pair, "kind"), s("tuple"));
    assert!(matches!(pair, Json::Obj(fs) if fs.iter().all(|(k, _)| k != "fields")));
    // As a type argument it is itself: the position is the erased one.
    let wait = member(&out, "Canvas#wait()");
    assert_eq!(*at(wait, "sig.results[0].repr.wire"), wire(&["externref"]));
    assert_eq!(*at(wait, "sig.results[0].repr.ty"), s("Promise<Point>"));

    // JS gives a function to call and the language its handle, so the
    // layout a box takes is another.
    let handler = decl(&out, "Handler");
    assert_eq!(*at(handler, "repr.elems[0].provided"), Json::Null);
    assert_eq!(
        *at(handler, "repr.elems[0].call"),
        import("tw:call", "fn(Point)->u8")
    );
    assert_eq!(*at(handler, "boxed.elems[0].provided"), s("linear"));
    assert_eq!(
        *at(handler, "boxed.fields"),
        Json::Arr(vec![s("on"), s("at")])
    );

    // A module exports it as a type, with no member and no value.
    let size = decl(&out, "\"m\".Size");
    assert_eq!(*at(size, "module"), s("m"));
    let Json::Arr(decls) = at(&out, "decls") else {
        panic!("no decls")
    };
    let module = decls
        .iter()
        .find(|d| *at(d, "kind") == s("module"))
        .unwrap();
    let Json::Arr(exports) = at(module, "exports") else {
        panic!("no exports")
    };
    let entry = |name: &str, alias: Json, ty: Json| {
        Json::Obj(vec![
            ("name".into(), s(name)),
            ("alias".into(), alias),
            ("type".into(), ty),
            ("namespace".into(), Json::Null),
        ])
    };
    assert_eq!(
        *exports,
        [
            entry("Size", Json::Null, s("\"m\".Size")),
            entry("Size", s("default"), s("\"m\".Size")),
            entry("resize", Json::Null, Json::Null),
        ]
    );

    // Under each profile the struct's wire is its tuple's.
    for p in ["all-gc", "all-host", "all-linear\nmemory = 64"] {
        let out = json::lower(&ir, &Profile::parse(p).unwrap());
        check(&out.pretty());
        let point = decl(&out, "Point");
        let pair = at(
            member(&out, "Canvas#pair((f64,str?))"),
            "sig.params[1].repr",
        );
        assert_eq!(at(point, "repr.wire"), at(pair, "wire"), "{p}");
        assert_eq!(at(point, "repr.elems"), at(pair, "elems"), "{p}");
        assert_eq!(at(point, "box.params"), at(pair, "wire"), "{p}");
    }
}

/// A struct with no layout under the profile has a null `"repr"`, and its
/// fields all the same.
#[test]
fn a_struct_with_no_layout_keeps_its_fields() {
    let ir = text::parse("ir 1;\nstruct Odd { a: bool[]; b: u8; }\nf(o: Odd);\n").unwrap();
    let out = json::lower(&ir, &Profile::all_linear());
    check(&out.pretty());
    let odd = decl(&out, "Odd");
    assert_eq!(*at(odd, "repr"), Json::Null);
    assert_eq!(*at(odd, "fields[1].name"), Json::Str("b".into()));
    assert!(matches!(odd, Json::Obj(fs) if fs.iter().all(|(k, _)| k != "box" && k != "unbox")));
    assert!(matches!(at(member(&out, "f(Odd)"), "error"), Json::Str(_)));
}
