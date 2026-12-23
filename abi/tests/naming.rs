//! Conflict renaming: CONVENTIONS.md's variant names, recased to camelCase.

use ts_gen_abi::ir::*;
use ts_gen_abi::naming::{self, Slot};
use ts_gen_abi::text;

/// A variant from `name: type` parameters, `...name: type` rest parameters
/// and `name = "lit"` / `name = null` hidden constants, comma separated.
fn sig(src: &str) -> Vec<Slot<'static>> {
    if src.is_empty() {
        return Vec::new();
    }
    src.split(", ")
        .map(|p| {
            if let Some((name, value)) = p.split_once(" = ") {
                let value = match value {
                    "null" => Literal::Null,
                    v if v.starts_with('"') => Literal::Str(v.trim_matches('"').into()),
                    v => Literal::Int(v.parse().unwrap()),
                };
                return Slot::Const {
                    name: leak(name),
                    value: Box::leak(Box::new(value)),
                };
            }
            let (name, ty) = p.split_once(": ").unwrap();
            let (name, rest) = match name.strip_prefix("...") {
                Some(n) => (n, true),
                None => (name, false),
            };
            let ir = text::parse(&format!("ir 1;\nf(x: {ty});\n")).unwrap();
            let Decl::Member(m) = &ir.items[0] else {
                unreachable!()
            };
            // A type ending in `Options` or `Init` stands for a dictionary.
            let dictionary = ty.ends_with("Options") || ty.ends_with("Init");
            Slot::Param {
                name: leak(name),
                ty: Box::leak(Box::new(m.params[0].ty.clone())),
                rest,
                dictionary,
            }
        })
        .collect()
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

fn names(base: &str, variants: &[&str]) -> Vec<String> {
    let sigs: Vec<_> = variants.iter().map(|v| sig(v)).collect();
    naming::variant_names(base, &sigs)
}

#[test]
fn a_lone_variant_keeps_its_name() {
    assert_eq!(names("send", &["body: str"]), ["send"]);
    assert_eq!(names("get", &["key: str, type = \"json\""]), ["getJson"]);
}

#[test]
fn optional_truncation() {
    assert_eq!(
        names(
            "f",
            &["a: str", "a: str, b: f64", "a: str, b: f64?, c: bool"]
        ),
        ["f", "fWithB", "fWithBAndC"]
    );
}

#[test]
fn union_parameters_name_by_type() {
    assert_eq!(
        names("send", &["body: str", "body: ArrayBuffer"]),
        ["send", "sendWithArrayBuffer"]
    );
}

#[test]
fn a_lone_dictionary_is_named_by_its_parameter() {
    assert_eq!(
        names(
            "decrypt",
            &[
                "algorithm: str, data: str",
                "algorithm: EncryptOptions, data: str"
            ]
        ),
        ["decrypt", "decryptWithAlgorithm"]
    );
    assert_eq!(
        names(
            "listen",
            &[
                "type: str",
                "type: str, options: ListenOptions",
                "type: str, options: bool"
            ]
        ),
        ["listen", "listenWithOptions", "listenWithBool"]
    );
    // Two dictionaries at one position are told apart by type.
    assert_eq!(
        names(
            "get",
            &[
                "key: str, options: str",
                "key: str, options: GetOptions",
                "key: str, options: RangeOptions"
            ]
        ),
        ["get", "getWithGetOptions", "getWithRangeOptions"]
    );
}

#[test]
fn variants_name_what_they_add() {
    assert_eq!(
        names(
            "until",
            &[
                "other: PlainDate",
                "other: str",
                "other: PlainDate, options: DifferenceOptions",
                "other: str, options: DifferenceOptions",
            ]
        ),
        [
            "until",
            "untilWithStr",
            "untilWithOptions",
            "untilWithStrAndOptions"
        ]
    );
}

#[test]
fn the_same_addition_twice_is_named_in_full() {
    assert_eq!(
        names(
            "compare",
            &[
                "one: A, two: A",
                "one: A, two: B",
                "one: B, two: A",
                "one: B, two: B"
            ]
        ),
        [
            "compare",
            "compareWithAAndB",
            "compareWithBAndA",
            "compareWithBAndB"
        ]
    );
}

#[test]
fn overloads_with_other_parameter_names() {
    assert_eq!(
        names(
            "put",
            &[
                "key: str, value: str",
                "key: str, value: str, options: PutOptions",
                "entries: Record",
                "entries: Record, options: PutOptions",
            ]
        ),
        [
            "put",
            "putWithOptions",
            "putWithEntries",
            "putWithEntriesAndOptions"
        ]
    );
}

#[test]
fn mixed_overload_optional_and_union() {
    assert_eq!(
        names(
            "show",
            &[
                "",
                "value: str",
                "value: f64",
                "value: str, opts: ShowOpts",
                "value: f64, opts: ShowOpts",
            ]
        ),
        [
            "show",
            "showWithStr",
            "showWithF64",
            "showWithStrAndOpts",
            "showWithF64AndOpts"
        ]
    );
}

#[test]
fn a_base_reading_with_continues_with_and() {
    assert_eq!(
        names(
            "with",
            &["fields: Fields", "fields: Fields, options: Options"]
        ),
        ["with", "withAndOptions"]
    );
    assert_eq!(
        names("setWith", &["a: str", "a: str, b: str"]),
        ["setWith", "setWithAndB"]
    );
    assert_eq!(
        names("width", &["a: str", "a: str, b: str"]),
        ["width", "widthWithB"]
    );
}

#[test]
fn null_constants_name_their_position() {
    // `set signal(value: AbortSignal)` beside `@js(args = (null))`.
    assert_eq!(
        names("signal", &["value: AbortSignal", "value = null"]),
        ["signal", "signalWithNull"]
    );
    assert_eq!(
        names("f", &["a: A, b: B", "a = null, b = null"]),
        ["f", "fWithANullAndBNull"]
    );
    // `f(a?: T, b?: U | null, c?: V)`.
    assert_eq!(
        names(
            "f",
            &[
                "",
                "a: T",
                "a: T?, b: U",
                "a: T?, b = null",
                "a: T?, b: U?, c: V",
                "a: T?, b = null, c: V",
            ]
        ),
        [
            "f",
            "fWithA",
            "fWithAAndB",
            "fWithAAndNull",
            "fWithAAndBAndC",
            "fWithAAndNullAndC"
        ]
    );
}

/// workers-types' `KVNamespace.get`: string constants name their arms, and
/// no arm takes the bare name from the literal-free overload.
#[test]
fn kv_get_literal_cohort() {
    assert_eq!(
        names(
            "get",
            &[
                "key: str",
                "key: str, type = \"text\"",
                "key: str, type = \"json\"",
                "key: str, type = \"arrayBuffer\"",
                "key: str, type = \"stream\"",
                "key: arr<str>, type = \"text\"",
                "key: arr<str>, type = \"json\"",
            ]
        ),
        [
            "get",
            "getText",
            "getJson",
            "getArrayBuffer",
            "getStream",
            "getTextWithArray",
            "getJsonWithArray"
        ]
    );
}

/// The Rust generator names a type as its signatures spell it.
#[test]
fn a_generator_vocabulary() {
    let rust_word = |t: &Type| match t {
        Type::Array(_) => "Slice".to_string(),
        Type::Any => "JsValue".to_string(),
        t => naming::type_word(t),
    };
    let sigs: Vec<_> = [
        "key: str, type = \"text\"",
        "key: arr<str>, type = \"text\"",
    ]
    .iter()
    .map(|v| sig(v))
    .collect();
    assert_eq!(
        naming::variant_names_with("get", &sigs, &rust_word),
        ["getText", "getTextWithSlice"]
    );
}

/// workers-types' `CompressionStream` constructor over
/// `"gzip" | "deflate" | "deflate-raw"`.
#[test]
fn constructor_literals() {
    assert_eq!(
        names(
            "new",
            &[
                "format = \"gzip\"",
                "format = \"deflate\"",
                "format = \"deflate-raw\""
            ]
        ),
        ["newGzip", "newDeflate", "newDeflateRaw"]
    );
}

/// Temporal's `getTimeZoneTransition(direction: "next" | "previous")`
/// beside `(direction: TransitionOptions)`.
#[test]
fn literal_arms_beside_a_typed_overload() {
    assert_eq!(
        names(
            "getTimeZoneTransition",
            &[
                "direction: TransitionOptions",
                "direction = \"next\"",
                "direction = \"previous\"",
            ]
        ),
        [
            "getTimeZoneTransition",
            "getTimeZoneTransitionNext",
            "getTimeZoneTransitionPrevious"
        ]
    );
}

#[test]
fn colliding_type_words_take_the_parameter_name() {
    assert_eq!(
        names(
            "f",
            &["a: str", "a: Map<str,u8>", "a: \"node:buffer\".Map, b: u8"]
        ),
        ["f", "fWithMap", "fWithNodeBufferMapAndB"]
    );
    // Two siblings that differ only in type arguments: the second takes
    // its parameter name, then a number.
    assert_eq!(
        names("f", &["a: str", "a: Map<str,u8>", "a: Map<str,f64>"]),
        ["f", "fWithMap", "fWithAMap"]
    );
    assert_eq!(
        names(
            "f",
            &[
                "a: str",
                "a: Map<str,u8>",
                "a: Map<str,f64>",
                "a: Map<str,i8>"
            ]
        ),
        ["f", "fWithMap", "fWithAMap", "fWithAMap2"]
    );
}

#[test]
fn rest_parameters_trail() {
    assert_eq!(
        names(
            "log",
            &["...data: arr<Any>", "label: str, ...data: arr<Any>"]
        ),
        ["log", "logWithLabel"]
    );
}

#[test]
fn pascal_words() {
    assert_eq!(naming::pascal("flagKey"), "FlagKey");
    assert_eq!(naming::pascal("deflate-raw"), "DeflateRaw");
    assert_eq!(naming::pascal("Set-Cookie"), "SetCookie");
    assert_eq!(naming::pascal("node:buffer"), "NodeBuffer");
    assert_eq!(naming::pascal("x_y"), "XY");
    assert_eq!(
        names(
            "f",
            &["a = \"\"", "a = -1", "a = 2", "a = \"*\"", "a = \"-\""]
        ),
        ["fEmpty", "fNeg1", "f2", "fStar", "fMinus"]
    );
}

#[test]
fn a_buffer_names_itself() {
    assert_eq!(
        names("put", &["v: str", "v: buffer", "v: *buffer"]),
        ["put", "putWithBuffer", "putWithView"]
    );
}

/// A part's words are each in upper camel case, so the boundary between
/// two is there to read wherever the part is joined.
#[test]
fn a_parts_words_keep_their_boundaries() {
    let cases = [
        ("ELEMENT_NODE", "ElementNode"),
        ("MAX_COMBINED_UNIFORM_BLOCKS", "MaxCombinedUniformBlocks"),
        ("TEXTURE_2D", "Texture2d"),
        ("MAX", "Max"),
        ("BGRA", "Bgra"),
        ("URL", "Url"),
        ("I420A", "I420a"),
        ("UTF-8", "Utf8"),
        ("x-UA-compatible", "XUaCompatible"),
        ("text/plain", "TextPlain"),
        // A word with a lowercase letter is a JS name's, kept.
        ("HTMLElement", "HTMLElement"),
        ("URLSearchParams", "URLSearchParams"),
        ("getText", "GetText"),
        ("innerHTML", "InnerHTML"),
        ("f64", "F64"),
        ("X", "X"),
    ];
    for (part, want) in cases {
        assert_eq!(naming::pascal(part), want, "for {part}");
        assert_eq!(naming::pascal(want), want, "for {want}, again");
    }
}

/// One word alone hides no boundary, so it is kept as written.
#[test]
fn a_word_alone_is_kept() {
    let cases = [
        ("BGRA", "BGRA"),
        ("URL", "URL"),
        ("I420A", "I420A"),
        ("bgra", "Bgra"),
        ("HTMLElement", "HTMLElement"),
        ("NOT_FOUND", "NotFound"),
        ("UTF-8", "Utf8"),
        ("x-UA-compatible", "XUaCompatible"),
        ("deflate-raw", "DeflateRaw"),
        ("", ""),
    ];
    for (name, want) in cases {
        assert_eq!(naming::lone(name), want, "for {name}");
    }
}

/// A constant an overload hides is a part of its name.
#[test]
fn a_hidden_constant_is_a_part() {
    assert_eq!(
        names(
            "get",
            &[
                "x = \"TEXTURE_2D\"",
                "x = \"MAX\"",
                "x = \"UTF-8\"",
                "x: URL",
                "x: HTMLElement"
            ]
        ),
        [
            "getTexture2d",
            "getMax",
            "getUtf8",
            "getWithUrl",
            "getWithHTMLElement"
        ]
    );
}

/// A name's words read as `heck` splits them, which the Rust generator
/// recases with.
#[test]
fn a_names_words() {
    let cases: [(&str, &[&str]); 14] = [
        ("fooBar", &["foo", "Bar"]),
        ("XMLHttpRequest", &["XML", "Http", "Request"]),
        ("NodeElementNode", &["Node", "Element", "Node"]),
        ("WebGLMax", &["Web", "GL", "Max"]),
        (
            "WebGL2RenderingContext",
            &["Web", "GL2", "Rendering", "Context"],
        ),
        ("x1Y", &["x1", "Y"]),
        ("X1Y", &["X1Y"]),
        ("Float32Array", &["Float32", "Array"]),
        ("Texture2d", &["Texture2d"]),
        ("N2d", &["N2d"]),
        ("WEBGL_draw_buffers", &["WEBGL", "draw", "buffers"]),
        ("deflate-raw", &["deflate", "raw"]),
        ("URL", &["URL"]),
        ("", &[]),
    ];
    for (name, want) in cases {
        assert_eq!(naming::words(name), want, "for {name}");
    }
}

/// The boundary between two parts is one their name's words have, but
/// for those no name can show (IR.md §4): before a word that starts with
/// a digit, and after one that ends in a capital before a word whose
/// first letter no lowercase letter follows.
#[test]
fn joined_parts_keep_their_boundary() {
    let owners = ["Node", "WebGL", "WebGL2", "URL", "EXT_sRGB", "getX"];
    let parts = [
        "ELEMENT_NODE",
        "MAX",
        "MAX_COMBINED_UNIFORM_BLOCKS",
        "RGB5_A1",
        "UTF-8",
        "deflate-raw",
        "innerHTML",
        "kind",
    ];
    for owner in owners {
        for part in parts {
            let (a, b) = (naming::pascal(owner), naming::pascal(part));
            let name = format!("{a}{b}");
            let mut want = naming::words(&a);
            want.extend(naming::words(&b));
            assert_eq!(naming::words(&name), want, "for {owner} and {part}");
        }
    }
    let name = |a: &str, b: &str| naming::pascal(a) + &naming::pascal(b);
    assert_eq!(
        naming::words(&name("Node", "x-UA-compatible")),
        ["Node", "X", "Ua", "Compatible"]
    );
    assert_eq!(
        naming::words(&name("WebGL", "x-UA-compatible")),
        ["Web", "GLX", "Ua", "Compatible"]
    );
    assert_eq!(
        naming::words(&name("Node", "TEXTURE_2D")),
        ["Node", "Texture2d"]
    );
    let lost: [(&[&str], &str, &[&str]); 12] = [
        // A word that starts with a digit, or a letter of no case.
        (&["is-2d"], "Is2d", &["Is2d"]),
        (&["Node", "日本"], "Node日本", &["Node日本"]),
        (&["日本", "Node"], "日本Node", &["日本Node"]),
        // After a capital: a word of one letter, one that starts with two
        // capitals, and one that starts with a letter and a digit.
        (&["WebGL", "x"], "WebGLX", &["Web", "GLX"]),
        (&["WebGL2", "x"], "WebGL2X", &["Web", "GL2X"]),
        (&["a-b-c"], "ABC", &["ABC"]),
        (
            &["WebGL", "CSSRule"],
            "WebGLCSSRule",
            &["Web", "GLCSS", "Rule"],
        ),
        (&["X-B3-TraceId"], "XB3TraceId", &["XB3", "Trace", "Id"]),
        // A first word of one lowercase letter is one of these as a capital.
        (&["sRGB"], "SRGB", &["SRGB"]),
        (&["WebGL", "sRGB"], "WebGLSRGB", &["Web", "GLSRGB"]),
        (&["iOS"], "IOS", &["IOS"]),
        // But for one before a capital that a lowercase letter follows.
        (&["eTag"], "ETag", &["E", "Tag"]),
    ];
    for (parts, want, words) in lost {
        let name: String = parts.iter().map(|p| naming::pascal(p)).collect();
        assert_eq!(name, want, "for {parts:?}");
        assert_eq!(naming::words(&name), words, "for {name}");
    }
}

/// A name's key is what every recasing of it keeps, its words in
/// lowercase and joined, so names of one key are one name to a generator.
/// A number's arm is its number, which nothing recases.
#[test]
fn a_names_key_is_its_words_in_lowercase() {
    let alike: [&[&str]; 6] = [
        &["GET", "Get", "get", "G_E_T"],
        &["Utf8", "UTF8", "utf-8", "UTF_8"],
        &["innerHTML", "InnerHtml", "inner_html", "INNER_HTML"],
        &["TLSClientAuth", "TlsClientAuth", "tlsClientAuth"],
        &["Get2", "Get_2", "GET2"],
        &["DatAView", "DataView"],
    ];
    for names in alike {
        for name in names {
            assert!(naming::same(names[0], name), "{} and {name}", names[0]);
            let words = naming::words(name).concat().to_lowercase();
            assert_eq!(naming::key(name), words, "for {name}");
        }
    }
    for (a, b) in [("Get", "Get2"), ("Url", "Uri"), ("N404", "404")] {
        assert!(!naming::same(a, b), "{a} and {b}");
    }
    for (a, b) in [("-1", "1"), ("0.5", "5"), ("0.5", "05"), ("1", "1.5")] {
        assert_eq!(naming::key(a), a);
        assert!(!naming::same(a, b), "{a} and {b}");
    }
}

/// The names of one scope are kept apart by their keys: the first keeps
/// its name, and a later one of its key takes the next number that is
/// free, by its key too.
#[test]
fn names_of_one_key_are_numbered() {
    let declare = |names: &[&str]| -> Vec<String> {
        let mut used = naming::Used::default();
        names.iter().map(|n| used.declare(n)).collect()
    };
    assert_eq!(
        declare(&["GET", "Get", "Get", "GET"]),
        ["GET", "Get2", "Get3", "GET4"]
    );
    assert_eq!(
        declare(&["Utf8", "UTF8", "Utf8", "Utf8"]),
        ["Utf8", "UTF82", "Utf83", "Utf84"]
    );
    assert_eq!(declare(&["GET", "Get", "Get2"]), ["GET", "Get2", "Get22"]);
    assert_eq!(declare(&["Get2", "GET", "Get"]), ["Get2", "GET", "Get3"]);
    assert_eq!(
        declare(&["404", "N404", "-1", "1"]),
        ["404", "N404", "-1", "1"]
    );
    let mut used: naming::Used = ["URL", "Blob"].into_iter().collect();
    assert!(used.contains("Url") && !used.claim("url") && used.claim("Uri"));
    used.release("URL");
    assert!(!used.contains("Url") && used.contains("Blob"));
}

/// An overload's rename is kept apart from its siblings' by its words.
#[test]
fn variants_of_one_key_are_numbered() {
    assert_eq!(
        names("get", &["x: str", "x: innerHTML", "x: InnerHtml"]),
        ["get", "getWithInnerHTML", "getWithXInnerHtml"]
    );
}
