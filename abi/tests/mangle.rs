//! Mangled names (IR.md §19): a symbol is a C identifier, names one import
//! or export, and reads back.

use std::collections::HashMap;
use std::path::Path;

use ts_gen_abi::json::{self, Json};
use ts_gen_abi::mangle::{escape, export, export_of, import, import_of, unescape, EXPORT, IMPORT};
use ts_gen_abi::profile::Profile;
use ts_gen_abi::{text, STD_IR};

/// `[A-Za-z_][A-Za-z0-9_]*`.
fn identifier(s: &str) -> bool {
    let mut bytes = s.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

const NAMES: &[&str] = &[
    "",
    "_",
    "__",
    "___",
    "_5f",
    "__5f",
    "0",
    "0abc",
    "9_",
    "a_b",
    "a__b",
    "twi__a__b",
    "twx__a",
    "env",
    "%",
    "a b",
    "a\0b",
    "\n",
    "naïve",
    "日本語",
    "🦀",
    "\u{7f}\u{80}\u{7ff}\u{800}\u{ffff}\u{10000}\u{10ffff}",
    "tw:js/global",
    "cloudflare:workers",
    "Request#get:url()",
    "get<Response,FetchError>",
    "\"a\\\"b\"#[\"c\"](str?,*mut u8[])->fn(u8)!",
];

#[test]
fn an_escape_reads_back() {
    for name in NAMES {
        let e = escape(name);
        assert!(
            e.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "{e}"
        );
        assert!(!e.contains("__"), "{e}");
        assert_eq!(unescape(&e).as_deref(), Some(*name), "{e}");
    }
    assert_eq!(escape("a_b:é"), "a_5fb_3a_c3_a9");
}

#[test]
fn a_symbol_is_an_identifier_that_reads_back() {
    let mut seen = HashMap::new();
    for module in NAMES {
        for name in NAMES {
            let s = import(module, name);
            assert!(identifier(&s), "{s}");
            assert_eq!(
                import_of(&s),
                Some((module.to_string(), name.to_string())),
                "{s}"
            );
            assert_eq!(export_of(&s), None, "{s}");
            assert_eq!(seen.insert(s.clone(), (*module, *name)), None, "{s}");
        }
    }
    for name in NAMES {
        let s = export(name);
        assert!(identifier(&s), "{s}");
        assert_eq!(export_of(&s).as_deref(), Some(*name), "{s}");
        assert_eq!(import_of(&s), None, "{s}");
        assert_eq!(seen.insert(s.clone(), ("", *name)), None, "{s}");
    }
    assert_eq!(
        import("tw:future", "get<Response>"),
        "twi__tw_3afuture__get_3cResponse_3e"
    );
    assert_eq!(
        export("tw:call:fn(Event)"),
        "twx__tw_3acall_3afn_28Event_29"
    );
}

/// What reads back is only what the escape writes, so a name has one symbol.
#[test]
fn only_a_symbol_reads_back() {
    for s in [
        "_", "_5", "_5F", "_5g", "_61", "_30", "_c3", "_ff", "a-b", "a b", "é", "a__b", "__",
    ] {
        assert_eq!(unescape(s), None, "{s}");
    }
    for s in [
        "",
        "a",
        "tw_3afuture__state",
        "twi__",
        "twi__a",
        "twi__a_b",
        "twi__a__b__c",
        "twi__a__b_",
        "twx__a__b",
        "TWI__a__b",
    ] {
        assert_eq!(import_of(s), None, "{s}");
    }
    for s in ["", "a", "twx_a", "twx__a__b", "twx__a_", "twx__a-b"] {
        assert_eq!(export_of(s), None, "{s}");
    }
    assert_eq!(import_of("twi____"), Some((String::new(), String::new())));
    assert_eq!(export_of("twx__"), Some(String::new()));
}

#[test]
fn a_profile_mangles_what_it_does_not_rename() {
    let p =
        Profile::parse("rename.tw:box = my:box, rename.tw:free = __free, mangle = env").unwrap();
    assert_eq!(p.mangle.as_deref(), Some("env"));
    assert_eq!(Profile::parse(&p.to_string()).unwrap(), p);
    let i = p.import(p.name("tw:box"), "u8");
    assert_eq!((&*i.module, &*i.name), ("env", "twi__my_3abox__u8"));
    // An export a `rename` gives is the toolchain's name, as written.
    assert_eq!(p.export("tw:free"), "__free");
    assert_eq!(p.export("tw:realloc"), "twx__tw_3arealloc");
    assert_eq!(p.export_of("__free").as_deref(), Some("tw:free"));
    assert_eq!(
        p.export_of("twx__tw_3arealloc").as_deref(),
        Some("tw:realloc")
    );
    assert_eq!(p.export_of("tw:realloc"), None);
    assert_eq!(p.export_of("__data_end"), None);
    // The toolchain's are never symbols.
    for name in ["memory", "__stack_pointer"] {
        assert_eq!(p.export(name), name);
        assert_eq!(p.export_of(name).as_deref(), Some(name));
    }

    let plain = Profile::default();
    assert_eq!(plain.mangle, None);
    assert!(!plain.to_string().contains("mangle"));
    let i = plain.import("tw:box", "u8");
    assert_eq!((&*i.module, &*i.name), ("tw:box", "u8"));
    assert_eq!(plain.export("tw:free"), "tw:free");
    assert_eq!(plain.export_of("tw:free").as_deref(), Some("tw:free"));

    assert_eq!(Profile::parse("mangle = env, mangle = off").unwrap(), plain);

    let e = Profile::parse("mangle =").unwrap_err();
    assert!(e.message.contains("mangle = <module>"), "{e}");
}

/// The rows of IR.md §19's table.
#[test]
fn the_specs_symbols_are_the_symbols() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let spec = std::fs::read_to_string(root.join("IR.md")).unwrap();
    let section = spec.split("### Mangled names").nth(1).unwrap();
    let section = section.split("\n## ").next().unwrap();
    let cells = |row: &str| -> Vec<String> {
        let cells = row
            .split('|')
            .map(|c| c.trim().trim_matches('`').to_string());
        cells.collect()
    };
    let pair = |cell: &str| -> (String, String) {
        let inner = cell.trim_start_matches("(\"").trim_end_matches("\")");
        let (m, n) = inner.split_once("\", \"").unwrap();
        (m.into(), n.into())
    };
    let p = Profile::parse("mangle = env").unwrap();
    let mut rows = 0;
    for row in section.lines() {
        match &cells(row)[..] {
            [_, kind, name, symbol, _] if kind == "import" => {
                let ((module, name), (to, symbol)) = (pair(name), pair(symbol));
                let i = p.import(&module, &name);
                assert_eq!((i.module, i.name), (to, symbol), "{row}");
                rows += 1;
            }
            [_, kind, name, symbol, _] if kind == "export" && symbol != "as written" => {
                assert_eq!(&p.export(name), symbol, "{row}");
                rows += 1;
            }
            _ => {}
        }
    }
    assert_eq!(rows, 6);
}

/// Every import and export the lowered JSON names, by the paths of `plain`
/// that `mangled` has a symbol at.
fn symbols(plain: &Json, mangled: &Json, out: &mut Vec<(String, Option<String>, String)>) {
    let field = |j: &Json, key: &str| match j {
        Json::Obj(fs) => fs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()),
        _ => None,
    };
    let str_ = |j: &Json, key: &str| match field(j, key) {
        Some(Json::Str(s)) => Some(s),
        _ => None,
    };
    match (plain, mangled) {
        (Json::Obj(a), Json::Obj(b)) => {
            assert_eq!(a.len(), b.len());
            // A member, by its role, and an operation's import: a
            // `{"module", "name"}`, with its `"status"`. Any other name is a
            // declaration's, which isn't mangled.
            let member = str_(plain, "role").is_some();
            let op = a
                .iter()
                .all(|(k, _)| ["module", "name", "status"].contains(&&**k));
            let name = match member {
                true => "symbol",
                false => "name",
            };
            match (str_(plain, name), str_(mangled, name)) {
                (Some(name), Some(symbol)) if member || op => {
                    let module = str_(plain, "module");
                    let one = module.as_ref().map(|_| "env".to_string());
                    assert_eq!(str_(mangled, "module"), one, "{symbol}");
                    out.push((name, module, symbol))
                }
                (name, symbol) => {
                    assert_eq!(name, symbol);
                    assert_eq!(field(plain, "module"), field(mangled, "module"));
                }
            }
            if let (Some(name), Some(symbol)) =
                (str_(plain, "trampoline"), str_(mangled, "trampoline"))
            {
                out.push((name, None, symbol));
            }
            for ((ka, va), (kb, vb)) in a.iter().zip(b) {
                assert_eq!(ka, kb);
                if !["profile", "module", "name", "symbol", "trampoline"].contains(&&**ka) {
                    symbols(va, vb, out);
                }
            }
        }
        (Json::Arr(a), Json::Arr(b)) => {
            assert_eq!(a.len(), b.len());
            for (a, b) in a.iter().zip(b) {
                symbols(a, b, out);
            }
        }
        // Nothing else differs.
        (a, b) => assert!(a == b, "{} is {} mangled", a.pretty(), b.pretty()),
    }
}

/// `@cloudflare/workers-types`, whole: every key and every protocol name of
/// its types.
#[test]
fn every_name_of_workers_types_reads_back() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let src = std::fs::read_to_string(root.join("tests/fixtures/workers-types.tw")).unwrap();
    let ir = text::parse(&src).unwrap();
    let std = text::parse(STD_IR).unwrap();
    let plain = Profile::all_host();
    let mut profile = plain.clone();
    profile.mangle = Some("env".into());
    let lower = |p: &Profile| json::lower_with(&ir, &[&std], p);
    let mut found = Vec::new();
    symbols(&lower(&plain), &lower(&profile), &mut found);
    let (mut imports, mut exports) = (0, 0);
    let mut seen = HashMap::new();
    for (name, module, symbol) in &found {
        assert!(identifier(symbol), "{symbol}");
        match module {
            Some(module) => {
                assert!(symbol.starts_with(IMPORT), "{symbol}");
                let read = import_of(symbol);
                assert_eq!(read, Some((module.clone(), name.clone())), "{symbol}");
                imports += 1;
            }
            None => {
                assert!(symbol.starts_with(EXPORT), "{symbol}");
                assert_eq!(export_of(symbol).as_ref(), Some(name), "{symbol}");
                exports += 1;
            }
        }
        let named = seen.entry(symbol).or_insert((module, name));
        assert_eq!(*named, (module, name), "{symbol}");
    }
    assert!(
        imports > 5000 && exports > 20,
        "{imports} imports, {exports} exports"
    );
}
