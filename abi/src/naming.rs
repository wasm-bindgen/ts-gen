//! Conflict renaming (IR.md §7).
//!
//! The constant-expansion convention (CONVENTIONS.md: Variant names, the
//! `_with_<type>` vocabulary and literal-keyed overloads), recased to
//! camelCase. The producer applies it to overloads whose keys collide once
//! hidden constants are moved out (`getText`, `setSignalWithNull`);
//! generators without overloading apply it to their own conflicts.
//!
//! A variant is named for what it adds beyond the primary: the positions
//! where it departs, by parameter name where the primary lacks the
//! parameter, by type where a sibling has the same parameter with another
//! type, except that a parameter's only dictionary type is named by the
//! parameter. A hidden string constant names the variant itself
//! (`getJson`), and a hidden `null` names its position (`withNull`, or
//! `withANull` when several positions take one).

use std::collections::{HashMap, HashSet};

use crate::ir::{JsEntries, Literal, MemberKind, Type};
use crate::resolve::{Context, Symbols, TypeDecl};

/// One position of a variant's JS argument list, before constants are
/// hidden.
#[derive(Clone, Copy, Debug)]
pub enum Slot<'a> {
    Param {
        name: &'a str,
        ty: &'a Type,
        /// A trailing rest parameter (`...rest`).
        rest: bool,
        /// `ty` is a dictionary (see [`is_dictionary`]).
        dictionary: bool,
    },
    /// A constant moved into `@js(args)`; `name` is the source parameter's.
    Const { name: &'a str, value: &'a Literal },
}

/// Names for a group of variants of one member, `variants[0]` being the
/// primary: it keeps `base` unless it has a constant of its own. Names are
/// unique within the group. Types are named by [`type_word`].
pub fn variant_names(base: &str, variants: &[Vec<Slot<'_>>]) -> Vec<String> {
    variant_names_with(base, variants, &type_word)
}

/// [`variant_names`] with a generator's own type vocabulary, so a generator
/// names a type the way its signatures spell it (Rust: `slice`, `js_value`).
/// `type_word` returns a PascalCase chunk.
pub fn variant_names_with(
    base: &str,
    variants: &[Vec<Slot<'_>>],
    type_word: &dyn Fn(&Type) -> String,
) -> Vec<String> {
    let parsed: Vec<Variant<'_>> = variants.iter().map(|v| Variant::new(base, v)).collect();
    if parsed.len() == 1 {
        return vec![parsed[0].stem.clone()];
    }
    let sigs: Vec<&[Pos<'_>]> = parsed.iter().map(|v| v.positions.as_slice()).collect();
    let (trim_start, trim_end) = trim(&sigs);
    let null_positions: HashSet<usize> = sigs
        .iter()
        .flat_map(|s| s.iter().enumerate().filter(|(_, p)| p.is_null()))
        .map(|(i, _)| i)
        .collect();

    let mut used = Used::default();
    let mut names = vec![parsed[0].stem.clone()];
    used.claim(&parsed[0].stem);

    let primary = sigs[0];
    // A parameter's only dictionary type is the parameter spelled out; two
    // are told apart by type.
    let sole_dictionary = |abs: usize, p: &Pos<'_>| {
        p.dictionary
            && sigs
                .iter()
                .filter_map(|s| s.get(abs))
                .filter(|o| o.name == p.name && o.dictionary)
                .all(|o| o.kind == p.kind)
    };
    let plan = |idx: usize| -> (Vec<Part>, Vec<Part>) {
        let sig = sigs[idx];
        let end = if sig.len() >= trim_end {
            sig.len() - trim_end
        } else {
            sig.len()
        };
        let start = trim_start.min(end);
        let mut parts = Vec::new();
        let mut added = Vec::new();
        for (abs, p) in sig.iter().enumerate().take(end).skip(start) {
            let mut different = false;
            let mut retyped = false;
            for (other_idx, other) in sigs.iter().enumerate() {
                if other_idx == idx {
                    continue;
                }
                match other.get(abs) {
                    // A `null` position names itself, not the ones beside it.
                    Some(o) if o.is_null() && !p.is_null() => {}
                    Some(o) if o.name == p.name && o.kind != p.kind => {
                        retyped = true;
                        different = true;
                    }
                    Some(o) if o.name != p.name => different = true,
                    Some(_) => {}
                    None => different = true,
                }
            }
            if !different {
                continue;
            }
            let param = pascal(p.name);
            let (text, from_type) = match p.kind {
                Kind::Null if null_positions.len() > 1 => (format!("{param}Null"), false),
                Kind::Null => ("Null".to_string(), false),
                Kind::Ty(..) if retyped && sole_dictionary(abs, p) => (param.clone(), false),
                Kind::Ty(ty, _) if retyped => (type_word(ty), true),
                Kind::Ty(..) => (param.clone(), false),
            };
            let part = Part {
                text,
                from_type,
                param,
            };
            match primary.get(abs) {
                // A position the primary lacks is named by its parameter, so
                // a type word never names different parameters in sibling
                // names.
                None if part.from_type => added.push(Part {
                    text: part.param.clone(),
                    from_type: false,
                    param: part.param.clone(),
                }),
                None => added.push(part.clone()),
                Some(q) if q != p => added.push(part.clone()),
                Some(_) => {}
            }
            parts.push(part);
        }
        (added, parts)
    };
    let plans: Vec<(Vec<Part>, Vec<Part>)> = (1..sigs.len()).map(plan).collect();

    // A name for what a variant adds is kept only where no sibling adds the
    // same: `compareWithAAndB` and `compareWithBAndA`, never a lone
    // `compareWithB`.
    let mut added_names: HashMap<String, usize> = HashMap::new();
    for (v, (added, _)) in parsed[1..].iter().zip(&plans) {
        if !added.is_empty() {
            *added_names
                .entry(compose(&v.stem, added, Strategy::Greedy))
                .or_default() += 1;
        }
    }
    for (v, (added, parts)) in parsed[1..].iter().zip(plans) {
        let mut name = compose(&v.stem, &added, Strategy::Greedy);
        let bare = added.is_empty() && v.stem != base;
        if !bare && (added.is_empty() || added_names[&name] > 1 || used.contains(&name)) {
            name = compose(&v.stem, &parts, Strategy::Greedy);
        }
        if used.contains(&name) {
            name = compose(&v.stem, &parts, Strategy::ParamAndType);
        }
        names.push(used.declare(&name));
    }
    names
}

/// Whether `t` is a dictionary: an interface the bridge builds as a
/// plain object, with an `@js(object)` constructor.
pub fn is_dictionary(symbols: &Symbols<'_>, t: &Type, cx: &Context<'_>) -> bool {
    let t = match t {
        Type::Nullable(t, _) => t,
        t => t,
    };
    let Type::Named(r) = t else {
        return false;
    };
    match symbols.resolve_decl(&r.path, cx) {
        Some((_, TypeDecl::Class(c))) => c
            .members
            .iter()
            .any(|m| matches!(m.kind, MemberKind::New(_)) && m.meta.attrs.js.object().is_some()),
        _ => false,
    }
}

/// The default type vocabulary: the IR spelling as one PascalCase chunk
/// (`Str`, `F64`, `ArrayBuffer`, `Array`), a part of the name it is in
/// ([`pascal`]: `Url`). Nullability doesn't name.
pub fn type_word(t: &Type) -> String {
    match t {
        Type::Unit => "Unit".into(),
        Type::UnitBox => "Unit".into(),
        Type::Never => "Never".into(),
        Type::Scalar(s) | Type::ScalarBox(s) => pascal(s.name()),
        Type::Str | Type::StrBox => "Str".into(),
        Type::BigInt | Type::BigIntBox => "BigInt".into(),
        Type::Buffer => "Buffer".into(),
        Type::Any => "Any".into(),
        Type::Vec(_) | Type::VecBox(_) => "Vec".into(),
        Type::Array(_) | Type::ArrBox(_) => "Array".into(),
        Type::Tuple(_) | Type::TupleBox(_) => "Tuple".into(),
        Type::Future(..) => "Future".into(),
        Type::Fn(_) => "Fn".into(),
        Type::View { .. } => "View".into(),
        Type::Nullable(t, _) => type_word(t),
        Type::Lit(l) => literal_word(l),
        Type::Index(m, ..) => type_word(m),
        Type::Union(arms) => union_name(arms.iter().map(type_word)),
        Type::Named(r) => {
            let spec = match &r.path.base {
                crate::ir::Base::Module(spec) | crate::ir::Base::Lib(_, Some(spec)) => Some(spec),
                _ => None,
            };
            spec.into_iter()
                .chain(&r.path.segments)
                .map(|s| pascal(s))
                .collect()
        }
    }
}

/// The word of a lone digit: `0` is `Zero`.
fn digit_word(s: &str) -> Option<&'static str> {
    const WORDS: [&str; 10] = [
        "Zero", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine",
    ];
    match s.as_bytes() {
        [d @ b'0'..=b'9'] => Some(WORDS[usize::from(d - b'0')]),
        _ => None,
    }
}

/// `words` as the name of a declaration or an arm, which is an
/// identifier: a lone digit is its word (`0` is `Zero`), any other that
/// starts with a digit takes `N` (`2d` is `N2d`, `404` is `N404`), and
/// none at all is `Empty`.
pub fn identifier(words: String) -> String {
    match (digit_word(&words), words.chars().next()) {
        (Some(word), _) => word.into(),
        (None, None) => "Empty".into(),
        (None, Some(c)) if c.is_ascii_digit() => format!("N{words}"),
        (None, Some(_)) => words,
    }
}

/// The name of the arm a union has for a type (§8), as the producer names
/// a declared enum's: a number literal by the number as it is written
/// (`404`, `-1`, `0.5`), a string literal or a path that is one word by
/// the word as it is written (`BGRA`, `URL`: [`lone`]), and any other
/// type by its [`arm_word`]. [`crate::union::decl`] tells apart two of
/// one [`key`], the later by a number.
pub fn arm_name(t: &Type) -> String {
    match t {
        Type::Lit(l @ (Literal::Int(_) | Literal::Float(_))) => crate::text::print_literal(l),
        Type::Lit(Literal::Str(s)) => match lone(s) {
            name if name.is_empty() => symbols(s),
            name => identifier(name),
        },
        Type::Nullable(t, _) => arm_name(t),
        Type::Named(r) => identifier(lone(last_name(r))),
        t => arm_word(t),
    }
}

fn last_name(r: &crate::ir::TypeRef) -> &str {
    r.path.segments.last().map_or("Named", |s| s.as_str())
}

/// The word an arm for a type adds to a name that is an identifier, its
/// enum's among them, as a part of it ([`pascal`]: `Bgra`, `Url`): a
/// literal by its words (`UntilFound`), a number by
/// [`identifier`] (`N404`, `Zero`) with `Neg` before a negative one's
/// magnitude (`NegOne`, `Neg16`), a literal with no word by its symbols
/// (`LtEq`), a path by its last name (`Blob`, an alias's `ZonedLike`), a
/// union by its arms' ([`union_name`]), and any other type by its word
/// (`Str`, `F64Array`).
pub fn arm_word(t: &Type) -> String {
    match t {
        Type::Vec(e) | Type::VecBox(e) => format!("{}Vec", arm_word(e)),
        Type::Array(e) | Type::ArrBox(e) => format!("{}Array", arm_word(e)),
        Type::Nullable(t, _) => arm_word(t),
        Type::Named(r) => identifier(pascal(last_name(r))),
        Type::Lit(Literal::Int(n)) if *n < 0 => {
            let magnitude = n.unsigned_abs().to_string();
            format!("Neg{}", digit_word(&magnitude).unwrap_or(&magnitude))
        }
        Type::Lit(_) => identifier(type_word(t)),
        Type::Union(arms) => union_name(arms.iter().map(arm_word)),
        t => type_word(t),
    }
}

/// The name of a union whose arms have `names`: `StrOrBlob`.
pub fn union_name<S: AsRef<str>>(names: impl IntoIterator<Item = S>) -> String {
    let names: Vec<S> = names.into_iter().collect();
    let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    names.join("Or")
}

/// The name of a union's type, of its arms' names: `StrOrBlob`. The arm
/// for every other string or number, named for its type and marked
/// `true`, doesn't name (`FastOrSlow`), unless one arm alone would, a
/// type's name being none of its arms': `MinuteOrStr`, `N200OrF64`.
pub fn enum_name<'a>(arms: impl IntoIterator<Item = (&'a str, bool)>) -> String {
    let (other, named): (Vec<_>, Vec<_>) = arms.into_iter().partition(|(_, fallback)| *fallback);
    match (&named[..], &other[..]) {
        ([(one, _)], [(other, _), ..]) => union_name([one, other]),
        _ => union_name(named.iter().map(|(name, _)| name)),
    }
}

/// The parts of `s` that the characters no identifier holds separate.
fn chunks(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

/// The words of a name, as a generator reads them to recase it (IR.md
/// §4). A character that is no letter or digit separates two; a word ends
/// after a lowercase letter that a capital follows (`foo|Bar`), and before
/// the last capital of a run that a lowercase letter follows
/// (`XML|Http`); a digit is of the word it follows (`x1|Y`, `X1Y`).
pub fn words(name: &str) -> Vec<&str> {
    #[derive(Clone, Copy, PartialEq)]
    enum Last {
        None,
        Lower,
        Upper,
    }
    let mut out = Vec::new();
    for chunk in chunks(name) {
        let mut chars = chunk.char_indices().peekable();
        let (mut start, mut last) = (0, Last::None);
        while let Some((i, c)) = chars.next() {
            let Some(&(next_i, next)) = chars.peek() else {
                out.push(&chunk[start..]);
                break;
            };
            let now = match c {
                c if c.is_lowercase() => Last::Lower,
                c if c.is_uppercase() => Last::Upper,
                _ => last,
            };
            if now == Last::Lower && next.is_uppercase() {
                out.push(&chunk[start..next_i]);
                (start, last) = (next_i, Last::None);
            } else if last == Last::Upper && c.is_uppercase() && next.is_lowercase() {
                out.push(&chunk[start..i]);
                (start, last) = (i, Last::None);
            } else {
                last = now;
            }
        }
    }
    out
}

/// What tells a name from another in its scope once a generator has
/// recased both (IR.md §4): its words in lowercase, joined, which every
/// casing of the name has. `GET`, `Get` and `get` are one name, as
/// `innerHTML` and `InnerHtml` are. The name of a number's arm (`404`,
/// `-1`) is the number, which nothing recases.
pub fn key(name: &str) -> String {
    let number = name.starts_with(|c: char| c == '-' || c.is_ascii_digit());
    if number && crate::text::is_number(name) {
        return name.to_string();
    }
    chunks(name)
        .flat_map(str::chars)
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether `a` and `b` are one name to a generator: of one [`key`].
pub fn same(a: &str, b: &str) -> bool {
    key(a) == key(b)
}

/// One word in upper camel case. A word with no lowercase letter is one
/// of a name in capitals (`ELEMENT_NODE`, `UTF-8`) and has none past its
/// first, so the word after it starts where it ends; any other is a JS
/// name's, whose capitals are its own boundaries (`HTMLElement`).
fn push_word(out: &mut String, word: &str) {
    let capitals = !word.chars().any(char::is_lowercase);
    let mut chars = word.chars();
    if let Some(c) = chars.next() {
        out.extend(c.to_uppercase());
        match capitals {
            true => out.extend(chars.flat_map(char::to_lowercase)),
            false => out.push_str(chars.as_str()),
        }
    }
}

/// `s` as a part of a name that is made up (IR.md §4), its words each in
/// upper camel case: `flagKey` → `FlagKey`, `deflate-raw` → `DeflateRaw`,
/// `node:buffer` → `NodeBuffer`, `ELEMENT_NODE` → `ElementNode`, `MAX` →
/// `Max`, `UTF-8` → `Utf8`. A JS name with a lowercase letter is joined
/// as it is written: `HTMLElement`, `innerHTML` → `InnerHTML`.
pub fn pascal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for word in chunks(s) {
        push_word(&mut out, word);
    }
    out
}

/// `s` as the whole of a name that is made up: [`pascal`], but for one
/// word alone, which is kept as it is written past its first letter,
/// there being no boundary beside it: `BGRA`, `URL`, `text` → `Text`.
pub fn lone(s: &str) -> String {
    let mut all = chunks(s);
    match (all.next(), all.next()) {
        (Some(word), None) => {
            let mut chars = word.chars();
            let first = chars.next().into_iter().flat_map(char::to_uppercase);
            first.chain(chars).collect()
        }
        _ => pascal(s),
    }
}

/// The name of a string with no letter or digit: its symbols spelled out
/// (`<=` → `LtEq`), or `Empty` where it has none with a name.
fn symbols(s: &str) -> String {
    let word = |c| {
        Some(match c {
            '$' => "Dollar",
            '_' => "Underscore",
            '@' => "At",
            '#' => "Hash",
            '%' => "Percent",
            '&' => "Amp",
            '*' => "Star",
            '+' => "Plus",
            '-' => "Minus",
            '.' => "Dot",
            '/' => "Slash",
            ':' => "Colon",
            '<' => "Lt",
            '=' => "Eq",
            '>' => "Gt",
            '?' => "Question",
            '!' => "Bang",
            '^' => "Caret",
            '|' => "Pipe",
            '~' => "Tilde",
            _ => return None,
        })
    };
    match s.chars().filter_map(word).collect::<String>() {
        words if words.is_empty() => "Empty".into(),
        words => words,
    }
}

/// The name a hidden constant adds to its variant, a part of it
/// ([`pascal`]): `"TEXTURE_2D"` adds `Texture2d`.
fn literal_word(l: &Literal) -> String {
    match l {
        Literal::Str(s) if pascal(s).is_empty() => symbols(s),
        Literal::Str(s) => pascal(s),
        Literal::Int(n) if *n < 0 => format!("Neg{}", n.unsigned_abs()),
        Literal::Int(n) => n.to_string(),
        // `-0.5` is `Neg0Dot5`, `1e-7` is `1ENeg7`.
        Literal::Float(n) => n
            .to_string()
            .replace('e', "E")
            .replace('-', "Neg")
            .replace('.', "Dot"),
        Literal::Bool(true) => "True".into(),
        Literal::Bool(false) => "False".into(),
        Literal::Null => "Null".into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind<'a> {
    Ty(&'a Type, bool),
    Null,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pos<'a> {
    name: &'a str,
    kind: Kind<'a>,
    dictionary: bool,
}

impl Pos<'_> {
    fn is_null(&self) -> bool {
        self.kind == Kind::Null
    }
}

struct Variant<'a> {
    /// The base, plus each hidden non-null constant.
    stem: String,
    /// Parameters and hidden `null`s; other constants named the stem.
    positions: Vec<Pos<'a>>,
}

impl<'a> Variant<'a> {
    fn new(base: &str, slots: &[Slot<'a>]) -> Variant<'a> {
        let mut stem = base.to_string();
        let mut positions = Vec::new();
        for s in slots {
            match *s {
                Slot::Param {
                    name,
                    ty,
                    rest,
                    dictionary,
                } => positions.push(Pos {
                    name,
                    kind: Kind::Ty(ty, rest),
                    dictionary,
                }),
                Slot::Const {
                    name,
                    value: Literal::Null,
                } => positions.push(Pos {
                    name,
                    kind: Kind::Null,
                    dictionary: false,
                }),
                Slot::Const { value, .. } => stem.push_str(&literal_word(value)),
            }
        }
        Variant { stem, positions }
    }
}

/// Positions identical across every variant at the same offset from the
/// start or the end don't disambiguate, so they're left out of names.
fn trim(sigs: &[&[Pos<'_>]]) -> (usize, usize) {
    let min = sigs.iter().map(|s| s.len()).min().unwrap_or(0);
    let start = (0..min)
        .take_while(|&i| sigs[1..].iter().all(|s| s[i] == sigs[0][i]))
        .count();
    let end = (0..min)
        .take_while(|&i| {
            let first = sigs[0][sigs[0].len() - 1 - i];
            sigs[1..].iter().all(|s| s[s.len() - 1 - i] == first)
        })
        .count();
    (start, end.min(min - start))
}

#[derive(Clone)]
struct Part {
    text: String,
    /// `text` is a type word, which can collide between siblings.
    from_type: bool,
    param: String,
}

enum Strategy {
    Greedy,
    /// Every type word is prefixed with its parameter name:
    /// `withContextMap`.
    ParamAndType,
}

fn compose(stem: &str, parts: &[Part], strategy: Strategy) -> String {
    let mut name = stem.to_string();
    // A base that already reads `with` continues with `And`.
    let mut joiner = if ends_with_word(stem, "with") {
        "And"
    } else {
        "With"
    };
    for p in parts {
        name.push_str(joiner);
        joiner = "And";
        match strategy {
            Strategy::ParamAndType if p.from_type => {
                name.push_str(&p.param);
                name.push_str(&p.text);
            }
            _ => name.push_str(&p.text),
        }
    }
    name
}

/// `with`, `setWith`, `set_with`.
fn ends_with_word(name: &str, word: &str) -> bool {
    let n = name.len();
    if n < word.len() || !name[n - word.len()..].eq_ignore_ascii_case(word) {
        return false;
    }
    let head = &name[..n - word.len()];
    let first = name[n - word.len()..].chars().next().unwrap();
    head.is_empty()
        || (first.is_uppercase() && head.chars().last().is_some_and(char::is_lowercase))
        || head.ends_with('_')
}

/// The names of one scope, kept apart as a generator reads them: by
/// [`key`], so one is taken where another of its words is, however that
/// is spelled.
#[derive(Clone, Debug, Default)]
pub struct Used(HashSet<String>);

impl Used {
    /// Takes `name`, and says whether it was free.
    pub fn claim(&mut self, name: &str) -> bool {
        self.0.insert(key(name))
    }

    pub fn contains(&self, name: &str) -> bool {
        self.0.contains(&key(name))
    }

    /// Gives `name` back, for what was named and then not declared.
    pub fn release(&mut self, name: &str) {
        self.0.remove(&key(name));
    }

    /// `name`, or `name2`, `name3`, … : the first that is free, which is
    /// taken. A number is free by its words too, so `Get2` is passed over
    /// beside a `get2`.
    pub fn declare(&mut self, name: &str) -> String {
        if self.claim(name) {
            return name.to_string();
        }
        (2..)
            .map(|n| format!("{name}{n}"))
            .find(|numbered| self.claim(numbered))
            .unwrap()
    }
}

impl<S: AsRef<str>> Extend<S> for Used {
    fn extend<I: IntoIterator<Item = S>>(&mut self, names: I) {
        self.0.extend(names.into_iter().map(|n| key(n.as_ref())));
    }
}

impl<S: AsRef<str>> FromIterator<S> for Used {
    fn from_iter<I: IntoIterator<Item = S>>(names: I) -> Used {
        let mut used = Used::default();
        used.extend(names);
        used
    }
}
