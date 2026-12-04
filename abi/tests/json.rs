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
                    ["true", "false", "null"].contains(&t) || t.parse::<i64>().is_ok(),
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

#[test]
fn variants() {
    let ir = text::parse(
        "ir 1;\n\ninterface Iterable<T> {}\n\nclass Bytes {\n  static from(elements: Iterable<F64>): Bytes;\n  static from<T>(elements: Iterable<T>): Bytes;\n  at(index: u32): f64?;\n  at(index: i32): f64?;\n  get size(): u32;\n}\n",
    )
    .unwrap();
    let out = json::lower(&ir, &Profile::all_host()).pretty();
    check(&out);
    let variant = |key: &str| {
        let at = out.find(&format!("\"key\": \"{key}\"")).unwrap();
        let rest = &out[at..];
        let v = &rest[rest.find("\"variant\": ").unwrap() + 11..];
        v[..v.find(['\n', ',']).unwrap()].to_string()
    };
    assert_eq!(variant("Bytes.from(Iterable<F64>)"), "\"from\"");
    assert_eq!(variant("Bytes.from(Iterable<T>)"), "\"fromWithIterableT\"");
    assert_eq!(variant("Bytes#at(u32)"), "\"at\"");
    assert_eq!(variant("Bytes#at(i32)"), "\"atWithI32\"");
    assert_eq!(variant("Bytes#get:size()"), "\"size\"");
}

/// A parameter `@js(args)` spreads is marked, for a generator with
/// variadic parameters.
#[test]
fn spread_params() {
    let ir = text::parse(
        "ir 1;\n\ninterface Console {\n  @js(args = (label, ...data))\n  log(label: str, data: arr<Any?>);\n}\n",
    )
    .unwrap();
    let out = json::lower(&ir, &Profile::all_host()).pretty();
    check(&out);
    let spread = |param: &str| {
        let at = out.find(&format!("\"name\": \"{param}\"")).unwrap();
        let rest = &out[at..];
        let v = &rest[rest.find("\"spread\": ").unwrap() + 10..];
        v[..v.find(['\n', ',']).unwrap()].to_string()
    };
    assert_eq!(spread("label"), "false");
    assert_eq!(spread("data"), "true");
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

/// A namespace keeps its JS name, as members do.
#[test]
fn namespace_js_name() {
    let ir = text::parse(
        "ir 1;\n\n@js(name = \"default\")\nexport namespace default_ {\n  fetch(): u32;\n}\n\nnamespace plain {\n  f(): u32;\n}\n",
    )
    .unwrap();
    let out = json::lower(&ir, &Profile::all_linear());
    check(&out.pretty());
    let field = |d: &Json, k: &str| match d {
        Json::Obj(fs) => fs.iter().find(|(f, _)| f == k).map(|(_, v)| v.clone()),
        _ => None,
    };
    let Some(Json::Arr(decls)) = field(&out, "decls") else {
        panic!("no decls");
    };
    let js_name = |name: &str| {
        let d = decls
            .iter()
            .find(|d| field(d, "name") == Some(Json::Str(name.into())))
            .unwrap_or_else(|| panic!("no `{name}`"));
        assert_eq!(field(d, "kind"), Some(Json::Str("namespace".into())));
        field(d, "jsName")
    };
    assert_eq!(js_name("default_"), Some(Json::Str("default".into())));
    assert_eq!(js_name("plain"), Some(Json::Null));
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
