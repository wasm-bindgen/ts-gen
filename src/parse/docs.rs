//! Extract JSDoc comments from the oxc comment list.
//!
//! oxc stores all comments in a flat sorted `Vec<Comment>` on `Program`.
//! Each `Comment` has an `attached_to` field — the byte offset of the token
//! the comment is leading. We match JSDoc (`/** ... */`) comments to AST
//! nodes by comparing `comment.attached_to` with `node.span.start`.

use oxc_ast::ast::Comment;
use oxc_span::Span;

const DEPRECATED_TAG: &str = "@deprecated";
const FEATURE_TAG: &str = "@tw-feature";
pub(crate) const STRUCT_TAG: &str = "@tw-struct";

/// What a doc states of its declaration for the IR (IR.md §4): `@deprecated`,
/// each `@tw-feature`, and `@tw-struct`.
///
/// A rendered doc keeps each as a line of its own, `@deprecated <note>`,
/// `@tw-feature <name>` and `@tw-struct`, so every pass that carries a
/// declaration's doc carries what it states. The lowering takes the lines
/// out: the first two as attributes, the last as the declaration's kind.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stated {
    /// `@deprecated`, with its note when it has one.
    pub deprecated: Option<Option<String>>,
    /// In source order, each once.
    pub features: Vec<String>,
    /// `@tw-struct`: the declaration crosses by value, as a `struct`.
    pub record: bool,
}

impl Stated {
    /// What `doc` states, and the doc without it.
    pub(crate) fn split(doc: Option<&str>) -> (Option<String>, Stated) {
        let mut stated = Stated::default();
        let mut kept: Vec<&str> = Vec::new();
        // A tag between two blank lines leaves one.
        let mut gap = false;
        for line in doc.unwrap_or_default().lines() {
            if let Some(note) = tag_rest(line, DEPRECATED_TAG) {
                let note = Some(note.trim().to_string()).filter(|n| !n.is_empty());
                stated.deprecated.get_or_insert(note);
                gap = true;
            } else if let Some(name) = tag_rest(line, FEATURE_TAG) {
                stated.feature(name.trim());
                gap = true;
            } else if line.trim() == STRUCT_TAG {
                stated.record = true;
                gap = true;
            } else if line.trim().is_empty() {
                if !gap || kept.last().is_some_and(|l| !l.trim().is_empty()) {
                    kept.push(line);
                }
            } else {
                gap = false;
                kept.push(line);
            }
        }
        while kept.last().is_some_and(|l| l.trim().is_empty()) {
            kept.pop();
        }
        let text = kept.join("\n");
        ((!text.trim().is_empty()).then_some(text), stated)
    }

    /// What `doc` states.
    pub(crate) fn of(doc: &Option<String>) -> Stated {
        Stated::split(doc.as_deref()).1
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.deprecated.is_none() && self.features.is_empty() && !self.record
    }

    /// State the feature `name`, unless it's empty or stated.
    pub(crate) fn feature(&mut self, name: &str) {
        if !name.is_empty() && !self.features.iter().any(|f| f == name) {
            self.features.push(name.to_string());
        }
    }

    /// What a declaration states that this and a later block of it declare:
    /// it is deprecated when both are, as a TypeScript symbol is when each
    /// of its declarations is, has the features of either, and is a struct
    /// where either says so.
    pub(crate) fn merge(&mut self, later: &Stated) {
        self.record |= later.record;
        self.deprecated = match (self.deprecated.take(), &later.deprecated) {
            (Some(note), Some(other)) => Some(note.or_else(|| other.clone())),
            _ => None,
        };
        for f in &later.features {
            self.feature(f);
        }
    }

    /// `doc`, stating this in place of what it states.
    pub(crate) fn onto(&self, doc: &Option<String>) -> Option<String> {
        let (text, _) = Stated::split(doc.as_deref());
        let mut lines: Vec<String> = text.into_iter().collect();
        match &self.deprecated {
            Some(Some(note)) => lines.push(format!("{DEPRECATED_TAG} {note}")),
            Some(None) => lines.push(DEPRECATED_TAG.to_string()),
            None => {}
        }
        lines.extend(self.features.iter().map(|f| format!("{FEATURE_TAG} {f}")));
        if self.record {
            lines.push(STRUCT_TAG.to_string());
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

/// The doc of a declaration merged with a later block of it, whose doc is
/// `later`: its own, stating what the two state together.
pub(crate) fn merge_stated(doc: &mut Option<String>, later: &Option<String>) {
    let mut stated = Stated::of(doc);
    let other = Stated::of(later);
    if stated != other {
        stated.merge(&other);
        *doc = stated.onto(doc);
    }
}

/// Structured JSDoc data extracted alongside the rendered doc comment.
///
/// Currently carries `@throws` types for callable members; `for_span` keeps
/// returning a bare `Option<String>` so non-callable callers don't have to
/// touch this struct.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JsDocInfo {
    /// Type names mentioned across all `@throws {T}` lines, deduped while
    /// preserving source order. Each entry is the raw identifier as written
    /// in the JSDoc (e.g. `"TypeError"`, `"ImagesError"`).
    ///
    /// Use [`Self::throws`] to convert into the standard pipeline
    /// representation ([`crate::ir::Throws`]) that codegen consumes.
    ///
    /// Recognized forms:
    /// * `@throws {TypeError} when foo` — single type
    /// * `@throws {TypeError | RangeError} when bar` — union
    /// * `@throws {@link ImagesError} if upload fails` — JSDoc link form
    /// * `@throws {never}` — declares the callable never throws (sets
    ///   [`Self::nothrow`]; the name itself is *not* added to this list)
    ///
    /// Pure-prose `@throws Sentence describing condition.` entries with no
    /// `{T}` annotation are silently ignored.
    pub throws: Vec<String>,

    /// `true` when an `@throws {never}` annotation was seen. Combined with
    /// an empty `throws` list this maps to [`crate::ir::Throws::Never`];
    /// if other named types also appeared, the `never` is ignored and the
    /// other types win (see [`Self::throws`]).
    pub nothrow: bool,

    /// `(param name, mode name)` for each `{@slice <mode>}` inline tag found
    /// in a `@param` description, in source order. Mode names are kept raw;
    /// [`crate::ir::SliceModeHint::parse`] validates them at the attach
    /// point, where a diagnostic can name the declaration.
    pub param_slice_modes: Vec<(String, String)>,

    /// Mode name from a `{@slice <mode>}` inline tag in the description
    /// body (outside any `@param`) — the property-doc form, applied to the
    /// setter's value argument.
    pub slice_mode: Option<String>,

    /// `@tw-abi <type>` — the ABI scalar of the member's own type (a
    /// property's type, a callable's return). See
    /// [`crate::ir::AbiScalar`] for the accepted set.
    pub abi_type: Option<String>,

    /// `@tw-nullish`: the member treats `null` as `undefined`, so its
    /// `| null` reads and writes collapse to one absence.
    pub nullish: bool,

    /// `@tw-abi <param>: <type>` — the ABI scalar of one named
    /// parameter of the callable.
    pub abi_params: Vec<(String, String)>,
}

impl JsDocInfo {
    /// Convert the structured `@throws` info into a [`crate::ir::Throws`]
    /// for the IR.
    ///
    /// * No `@throws` info at all → [`Throws::None`]
    /// * `@throws {never}` alone → [`Throws::Never`]
    /// * Single named type → [`Throws::Type`] with `TypeRef::Named`
    /// * Multiple names → [`Throws::Type`] with a `TypeRef::Union`
    ///
    /// `@throws {never | OtherError}` resolves to `Throws::Type(OtherError)`
    /// — the `never` is dropped during parsing and only the residual
    /// type(s) drive codegen. This matches the principle that `T | never`
    /// is just `T` in the TypeScript type system.
    ///
    /// [`Throws::None`]: crate::ir::Throws::None
    /// [`Throws::Type`]: crate::ir::Throws::Type
    /// [`Throws::Never`]: crate::ir::Throws::Never
    pub fn throws(&self) -> crate::ir::Throws {
        use crate::ir::{Throws, TypeRef};
        match self.throws.len() {
            0 if self.nothrow => Throws::Never,
            0 => Throws::None,
            1 => Throws::Type(throws_ref(&self.throws[0])),
            _ => Throws::Type(TypeRef::union(self.throws.iter().map(|n| throws_ref(n)))),
        }
    }
}

/// `Ns.Fault` is a qualified reference, like the same name in a type position.
fn throws_ref(name: &str) -> crate::ir::TypeRef {
    crate::ir::TypeRef::Reference {
        segments: name.split('.').map(String::from).collect(),
        generic_args: Vec::new(),
    }
}

/// Provides JSDoc lookup by span position.
pub struct DocComments<'a> {
    comments: &'a [Comment],
    source: &'a str,
}

impl<'a> DocComments<'a> {
    pub fn new(comments: &'a [Comment], source: &'a str) -> Self {
        Self { comments, source }
    }

    /// Find the JSDoc comment attached to the node starting at `span_start`.
    ///
    /// Returns the cleaned doc text (leading `*` and whitespace stripped per line),
    /// or `None` if no JSDoc is attached.
    pub fn for_span(&self, span_start: u32) -> Option<String> {
        self.info_for_span(span_start).map(|(doc, _)| doc)
    }

    /// Like [`for_span`] but also returns structured JSDoc info (e.g. `@throws`
    /// types). Callable converters that build `MethodMember` / `FunctionDecl`
    /// / `ConstructorMember` use this to capture throws annotations.
    ///
    /// [`for_span`]: Self::for_span
    pub fn info_for_span(&self, span_start: u32) -> Option<(String, JsDocInfo)> {
        // Find the last JSDoc comment attached to this position.
        // (There could be multiple leading comments; we want the JSDoc one closest to the node.)
        let jsdoc = self
            .comments
            .iter()
            .rev()
            .find(|c| c.attached_to == span_start && c.is_jsdoc())?;

        let content_span = jsdoc.content_span();
        let raw = &self.source[content_span.start as usize..content_span.end as usize];

        Some(clean_jsdoc_with_info(raw))
    }

    /// Each `@tw-rejects` tag a JSDoc comment has, attached or not, by
    /// its span. The tag is gone, and its line with it.
    pub fn removed_tags(&self) -> Vec<Span> {
        self.lines()
            .filter(|(_, text)| is_removed_tag(text))
            .map(|(at, _)| Span::new(at, at + REMOVED_TAG.len() as u32))
            .collect()
    }

    /// Each `@tw-feature` tag that isn't one name alone, by the span of
    /// what isn't read, with what to say of it: the tag that names no
    /// feature, and what follows the name of one that does.
    pub fn unread_features(&self) -> Vec<(Span, String)> {
        let mut unread = Vec::new();
        for (at, text) in self.lines() {
            let Some(rest) = tag_rest(text, FEATURE_TAG) else {
                continue;
            };
            let Some(name) = rest.split_whitespace().next() else {
                let message = format!("`{FEATURE_TAG}` names no feature, so it states none");
                unread.push((Span::new(at, at + FEATURE_TAG.len() as u32), message));
                continue;
            };
            let after = rest.trim_start()[name.len()..].trim();
            if !after.is_empty() {
                let start = at + (after.as_ptr() as usize - text.as_ptr() as usize) as u32;
                let message = format!(
                    "`{FEATURE_TAG}` names one feature, `{name}`: `{after}` isn't read, \
                     and another feature takes a tag of its own"
                );
                unread.push((Span::new(start, start + after.len() as u32), message));
            }
        }
        unread
    }

    /// Each line of a JSDoc comment, attached or not, without its leading
    /// `*`, at its offset in the source.
    fn lines(&self) -> impl Iterator<Item = (u32, &'a str)> + '_ {
        let source = self.source;
        let comments = self.comments.iter().filter(|c| c.is_jsdoc());
        comments.flat_map(move |comment| {
            let content = comment.content_span();
            let raw = &source[content.start as usize..content.end as usize];
            raw.split_inclusive('\n').map(move |line| {
                let text = clean_line(line);
                let at = content.start + (text.as_ptr() as usize - raw.as_ptr() as usize) as u32;
                (at, text)
            })
        })
    }
}

const REMOVED_TAG: &str = "@tw-rejects";

fn is_removed_tag(line: &str) -> bool {
    tag_rest(line, REMOVED_TAG).is_some()
}

/// A line of a JSDoc comment without its leading `*`.
fn clean_line(line: &str) -> &str {
    let trimmed = line.trim();
    // `** @deprecated`: a doubled leading `*` can't open bold markdown,
    // since bold doesn't open before a space, so both stars are the
    // comment's.
    if let Some(rest) = trimmed.strip_prefix("** ") {
        if rest.trim_start().starts_with('@') {
            return rest.trim_start();
        }
    }
    if let Some(rest) = trimmed.strip_prefix("* ") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix('*') {
        rest
    } else {
        trimmed
    }
}

/// Clean raw JSDoc content (between `/**` and `*/`) and convert to Rust doc conventions.
///
/// - Strips leading `*` and whitespace per line
/// - Converts `@param name - desc` → `* \`name\` - desc`
/// - Converts `@returns desc` → `Returns: desc`
/// - Converts `@example` blocks into fenced ` ```js ` code blocks
/// - Removes empty leading/trailing lines
#[cfg(test)]
fn clean_jsdoc(raw: &str) -> String {
    clean_jsdoc_with_info(raw).0
}

/// The types the `@throws` tags of a JSDoc comment name, `raw` being its
/// content.
pub(crate) fn thrown(raw: &str) -> Vec<String> {
    clean_jsdoc_with_info(raw).1.throws
}

/// Like [`clean_jsdoc`] but also collects structured JSDoc info from the
/// content (currently `@throws` type names).
fn clean_jsdoc_with_info(raw: &str) -> (String, JsDocInfo) {
    let lines: Vec<&str> = raw.lines().collect();
    let mut cleaned: Vec<&str> = Vec::new();

    for line in &lines {
        cleaned.push(clean_line(line));
    }

    // Remove empty leading and trailing lines
    while cleaned.first().is_some_and(|l| l.is_empty()) {
        cleaned.remove(0);
    }
    while cleaned.last().is_some_and(|l| l.is_empty()) {
        cleaned.pop();
    }

    convert_jsdoc_tags(&cleaned)
}

/// Convert JSDoc tags in cleaned lines to Rust doc conventions.
///
/// Collects description lines, `@param` entries, `@returns`, `@throws`, and
/// `@example` blocks, then re-emits them in idiomatic Rust doc order. Returns
/// the rendered doc plus structured info pulled from `@throws`.
fn convert_jsdoc_tags(lines: &[&str]) -> (String, JsDocInfo) {
    let mut description: Vec<String> = Vec::new();
    let mut params: Vec<String> = Vec::new();
    let mut returns: Option<String> = None;
    let mut throws_lines: Vec<String> = Vec::new();
    // Each example's lines, and whether it began on the tag's own line.
    let mut examples: Vec<(Vec<String>, bool)> = Vec::new();
    let mut defaults: Vec<String> = Vec::new();
    let mut sees: Vec<String> = Vec::new();
    let mut info = JsDocInfo::default();

    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];

        if let Some(rest) = line.strip_prefix("@param ") {
            // @param name - description  or  @param name description
            // A `{@slice mode}` inline tag is binding metadata, not prose:
            // record it against the param name and strip it from the
            // rendered bullet. Extracted before `format_param`, whose
            // leading-`{type}` stripping would otherwise eat the tag.
            let (rest, mode) = extract_slice_tag(rest);
            if let Some(mode) = mode {
                if let Some(name) = param_name(&rest) {
                    info.param_slice_modes.push((name, mode));
                }
            }
            params.push(format_param(&rest));
        } else if let Some(rest) = line
            .strip_prefix("@returns ")
            .or_else(|| line.strip_prefix("@return "))
        {
            returns = Some(rest.to_string());
        } else if line.trim() == "@tw-nullish" {
            info.nullish = true;
        } else if let Some(rest) = line.strip_prefix("@tw-abi ") {
            // `@tw-abi u16` / `@tw-abi status: u16`. Consumed, not rendered.
            let rest = rest.trim();
            match rest.split_once(':') {
                Some((param, ty)) => info
                    .abi_params
                    .push((param.trim().to_string(), ty.trim().to_string())),
                None => info.abi_type = Some(rest.to_string()),
            }
        } else if let Some(rest) = line.strip_prefix("@throws ") {
            // Capture both the structured type info (for `info.throws`) and a
            // human-readable line for the Errors section in the rendered doc.
            //
            // `@throws {never}` lines never contribute to the rendered
            // `## Errors` section — by definition there are no errors to
            // document. The structured `nothrow` flag still gets set so
            // codegen can drop the `catch`.
            let parsed = parse_throws_tag(rest);
            for ty in parsed.types {
                if !info.throws.contains(&ty) {
                    info.throws.push(ty);
                }
            }
            if parsed.nothrow {
                info.nothrow = true;
            } else {
                throws_lines.push(parsed.prose);
            }
        } else if is_removed_tag(line) {
            // Warned of by `DocComments::removed_tags`.
        } else if let Some(rest) = tag_rest(line, DEPRECATED_TAG) {
            // Its note runs to the next tag or the paragraph's end, and is
            // kept as one line: see [`Stated`].
            let mut note = vec![DEPRECATED_TAG, rest.trim()];
            while lines
                .get(i + 1)
                .is_some_and(|l| !l.is_empty() && !l.starts_with('@'))
            {
                i += 1;
                note.push(lines[i].trim());
            }
            note.retain(|part| !part.is_empty());
            description.push(note.join(" "));
        } else if let Some(rest) = tag_rest(line, FEATURE_TAG) {
            // The name is the tag's first word: `unread_features` warns
            // of the rest, and of a tag with none.
            if let Some(name) = rest.split_whitespace().next() {
                description.push(format!("{FEATURE_TAG} {name}"));
            }
        } else if let Some(rest) = tag_rest(line, STRUCT_TAG) {
            // The tag takes no value: what follows it is prose.
            description.push(STRUCT_TAG.to_string());
            if !rest.trim().is_empty() {
                description.push(rest.trim().to_string());
            }
        } else if let Some(rest) =
            tag_rest(line, "@default").or_else(|| tag_rest(line, "@defaultValue"))
        {
            let (text, next) = tag_text(lines, i, rest);
            if !text.is_empty() {
                defaults.push(text);
            }
            i = next;
            continue;
        } else if let Some(rest) = tag_rest(line, "@see") {
            let (text, next) = tag_text(lines, i, rest);
            if !text.is_empty() {
                sees.push(text);
            }
            i = next;
            continue;
        } else if let Some(rest) = tag_rest(line, "@example").filter(|r| !r.trim().is_empty()) {
            // `@example "GB"`: a value on the tag's own line. Lines after
            // it, up to the next tag, continue the same example.
            let mut code_lines = vec![rest.trim().to_string()];
            i += 1;
            while i < lines.len() && !lines[i].starts_with('@') {
                code_lines.push(lines[i].to_string());
                i += 1;
            }
            while code_lines.last().is_some_and(|l| l.is_empty()) {
                code_lines.pop();
            }
            examples.push((code_lines, true));
            continue;
        } else if line == "@example" {
            // Collect all lines until the next tag or end
            let mut code_lines = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].starts_with('@') {
                code_lines.push(lines[i].to_string());
                i += 1;
            }
            // Trim empty leading/trailing lines from example
            while code_lines.first().is_some_and(|l| l.is_empty()) {
                code_lines.remove(0);
            }
            while code_lines.last().is_some_and(|l| l.is_empty()) {
                code_lines.pop();
            }
            if !code_lines.is_empty() {
                examples.push((code_lines, false));
            }
            continue; // don't increment i again
        } else if line.starts_with('@') {
            // Unknown tag — pass through as-is
            description.push(line.to_string());
        } else {
            // The property-doc form: a bare `{@slice mode}` in the
            // description applies to the setter's value argument.
            let (line, mode) = extract_slice_tag(line);
            if let Some(mode) = mode {
                info.slice_mode.get_or_insert(mode);
            }
            description.push(line);
        }

        i += 1;
    }

    // Build the output
    let mut out: Vec<String> = Vec::new();

    // Description
    out.extend(description);

    // A default value belongs with the description it qualifies.
    for value in &defaults {
        if !out.is_empty() && !out.last().is_none_or(|l| l.is_empty()) {
            out.push(String::new());
        }
        out.push(format!("Defaults to {}.", code_span(value)));
    }

    // Argument bullets
    if !params.is_empty() {
        if !out.is_empty() && !out.last().is_none_or(|l| l.is_empty()) {
            out.push(String::new());
        }
        for p in &params {
            out.push(p.clone());
        }
    }

    // Returns line
    if let Some(ret) = &returns {
        if !out.is_empty() && !out.last().is_none_or(|l| l.is_empty()) {
            out.push(String::new());
        }
        out.push(format!("Returns: {ret}"));
    }

    // Errors section — surfaces `@throws` lines so the rendered doc still
    // captures them even though the structured info is what drives codegen.
    if !throws_lines.is_empty() {
        if !out.is_empty() && !out.last().is_none_or(|l| l.is_empty()) {
            out.push(String::new());
        }
        out.push("## Errors".to_string());
        out.push(String::new());
        for line in &throws_lines {
            out.push(format!("* {line}"));
        }
    }

    // Examples
    for (example, inline) in &examples {
        if !out.is_empty() && !out.last().is_none_or(|l| l.is_empty()) {
            out.push(String::new());
        }
        out.push("## Example".to_string());
        out.push(String::new());
        match &example[..] {
            // One value on the tag's line reads as the value it is.
            [one] if *inline && !one.starts_with("```") => out.push(code_span(one)),
            // An example that fences its own code keeps its fences (and
            // its language) rather than nesting them in another.
            lines if lines.iter().any(|l| l.trim_start().starts_with("```")) => {
                out.extend(lines.iter().cloned())
            }
            lines => {
                out.push("```js".to_string());
                out.extend(lines.iter().cloned());
                out.push("```".to_string());
            }
        }
    }

    if !sees.is_empty() {
        if !out.is_empty() && !out.last().is_none_or(|l| l.is_empty()) {
            out.push(String::new());
        }
        out.push("## See also".to_string());
        out.push(String::new());
        for see in &sees {
            out.push(format!("* {}", autolink(see)));
        }
    }

    // Trim trailing empty lines
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    label_bare_fences(&mut out);

    (render_links(&out.join("\n")), info)
}

/// Labels each fence that opens with no language `js`: rustdoc takes an
/// unlabelled block for Rust, and tests it. A closing fence stays bare.
fn label_bare_fences(lines: &mut [String]) {
    let mut open = false;
    for line in lines {
        let trimmed = line.trim_start();
        let Some(info) = trimmed.strip_prefix("```") else {
            continue;
        };
        if !open && info.trim().is_empty() {
            let indent = &line[..line.len() - trimmed.len()];
            *line = format!("{indent}```js");
        }
        open = !open;
    }
}

/// The text of a block tag that starts on line `i` with `rest`: that and
/// each following line up to a blank one or the next tag, joined with
/// spaces. Returns the text and the index of the line after it.
fn tag_text(lines: &[&str], i: usize, rest: &str) -> (String, usize) {
    let mut parts = vec![rest.trim().to_string()];
    let mut next = i + 1;
    while next < lines.len() && !lines[next].is_empty() && !lines[next].starts_with('@') {
        parts.push(lines[next].trim().to_string());
        next += 1;
    }
    let text = parts
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>();
    (text.join(" "), next)
}

/// `value` as inline code, unless it is already.
fn code_span(value: &str) -> String {
    let value = value.trim();
    match value.starts_with('`') && value.ends_with('`') && value.len() > 1 {
        true => value.to_string(),
        false => format!("`{value}`"),
    }
}

/// A bare URL as an autolink (`<url>`), which rustdoc renders as a link
/// rather than warning of; anything else as it is.
fn autolink(text: &str) -> String {
    let text = text.trim();
    match is_url(text) {
        true => format!("<{text}>"),
        false => text.to_string(),
    }
}

fn is_url(text: &str) -> bool {
    (text.starts_with("https://") || text.starts_with("http://"))
        && !text.contains(char::is_whitespace)
}

/// Each inline `{@link target}`, `{@link target text}`, `{@link target|text}`
/// (and `@linkcode` / `@linkplain`) rendered as Markdown. A URL becomes a
/// link; a symbol becomes inline code, since a JavaScript name rarely
/// resolves as a Rust intra-doc link and a broken one is a rustdoc warning.
fn render_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("{@link") {
        let after = &rest[start + "{@link".len()..];
        let after = after
            .strip_prefix("code")
            .or_else(|| after.strip_prefix("plain"))
            .unwrap_or(after);
        let Some(end) = after.find('}') else { break };
        if !after.starts_with(char::is_whitespace) {
            out.push_str(&rest[..start + 1]);
            rest = &rest[start + 1..];
            continue;
        }
        let inner = after[..end].trim();
        let (target, label) = match inner.split_once('|') {
            Some((t, l)) => (t.trim(), Some(l.trim())),
            None => match inner.split_once(char::is_whitespace) {
                Some((t, l)) => (t, Some(l.trim())),
                None => (inner, None),
            },
        };
        out.push_str(&rest[..start]);
        out.push_str(&match (is_url(target), label) {
            (true, Some(label)) => format!("[{label}]({target})"),
            (true, None) => format!("<{target}>"),
            (false, Some(label)) => label.to_string(),
            (false, None) => format!("`{target}`"),
        });
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// What follows `tag` on a line it starts: `Some("")` for the tag alone.
fn tag_rest<'a>(line: &'a str, tag: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(tag)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then_some(rest)
}

/// Result of parsing one `@throws` tag's contents.
struct ParsedThrows {
    /// Named identifiers extracted from `{...}`, in source order. Empty if
    /// the tag was pure prose, only listed primitives, or only `never`.
    types: Vec<String>,
    /// `true` when the tag contained `never` and *no* other non-primitive
    /// type. `@throws {never | TypeError}` does *not* set this — the
    /// resulting throws is just `TypeError` (the `never` is absorbed).
    nothrow: bool,
    /// Human-readable line for the rendered Errors section.
    prose: String,
}

/// Parse the contents of an `@throws` tag.
///
/// Per the JSDoc spec, structured types live inside curly braces:
///
/// * `{TypeError} when foo` — single type
/// * `{TypeError | RangeError} when bar` — union
/// * `{@link ImagesError} if upload fails` — JSDoc link form (linked
///   identifier is taken as the type)
/// * `{never}` — declares the callable never throws (sets `nothrow`)
/// * `If the X does not exist, an error will be thrown.` — pure prose, no type
///
/// Primitive type names (`string`/`number`/etc.) inside `{...}` are *not*
/// added to `types` — they'd widen the LUB to `JsValue` anyway and aren't
/// resolvable to a Rust error type. `never` is its own special case: it
/// sets `nothrow` instead of contributing a type.
fn parse_throws_tag(rest: &str) -> ParsedThrows {
    let trimmed = rest.trim();

    if let Some(stripped) = trimmed.strip_prefix('{') {
        if let Some(end) = stripped.find('}') {
            let inner = stripped[..end].trim();
            let after = stripped[end + 1..].trim();

            // Handle `{@link Foo}` — keep just the linked name.
            let inner = inner.strip_prefix("@link ").map(str::trim).unwrap_or(inner);

            let mut names: Vec<String> = Vec::new();
            let mut saw_never = false;
            for raw in inner.split('|').map(str::trim) {
                if raw.is_empty() {
                    continue;
                }
                if raw == "never" {
                    saw_never = true;
                    continue;
                }
                if is_primitive_type_name(raw) {
                    continue;
                }
                names.push(raw.to_string());
            }

            // `nothrow` only fires when `never` was the sole non-empty arm.
            // `@throws {never | TypeError}` is just `@throws {TypeError}` —
            // `T | never` collapses to `T` in TS, and we mirror that.
            let nothrow = saw_never && names.is_empty();

            // Build a prose line for the rendered Errors section. Use the
            // raw inner text (with `{@link X}` collapsed to `X`) so unions
            // and link forms read naturally.
            let prose = if after.is_empty() {
                format!("`{inner}`")
            } else {
                format!("`{inner}` — {after}")
            };
            return ParsedThrows {
                types: names,
                nothrow,
                prose,
            };
        }
    }

    // No braces, or unmatched `{`: treat as pure prose with no structured type.
    ParsedThrows {
        types: Vec::new(),
        nothrow: false,
        prose: trimmed.to_string(),
    }
}

/// Names of TypeScript primitive types that should not be promoted to a
/// throws "type" — they widen the LUB to `JsValue` anyway and aren't
/// resolvable to a Rust error type.
fn is_primitive_type_name(s: &str) -> bool {
    matches!(
        s,
        "string"
            | "number"
            | "bigint"
            | "boolean"
            | "undefined"
            | "null"
            | "void"
            | "any"
            | "unknown"
            | "object"
            | "symbol"
            | "never"
    )
}

/// Extract a `{@slice <mode>}` inline tag from `text`, returning the text
/// with the tag (and any doubled spacing it leaves) removed, and the mode
/// name. Only the first tag is recognised.
fn extract_slice_tag(text: &str) -> (String, Option<String>) {
    let Some(start) = text.find("{@slice ") else {
        return (text.to_string(), None);
    };
    let Some(len) = text[start..].find('}') else {
        return (text.to_string(), None);
    };
    let mode = text[start + "{@slice ".len()..start + len]
        .trim()
        .to_string();
    let cleaned = format!("{}{}", &text[..start], &text[start + len + 1..]).replace("  ", " ");
    (cleaned.trim_end().to_string(), Some(mode))
}

/// The parameter name from a `@param` rest string, after any `{type}`
/// annotation, with optionality brackets (`[name]`, `[name=default]`)
/// removed.
fn param_name(rest: &str) -> Option<String> {
    let rest = rest.trim();
    let rest = if rest.starts_with('{') {
        rest.split_once('}').map_or(rest, |(_, r)| r.trim())
    } else {
        rest
    };
    let name = rest.split_whitespace().next()?;
    let name = name.trim_start_matches('[').trim_end_matches(']');
    let name = name.split_once('=').map_or(name, |(n, _)| n);
    (!name.is_empty()).then(|| name.to_string())
}

/// Format a `@param` rest string into a Rust-style argument list item.
///
/// Input forms:
/// - `name - description`
/// - `name description`
/// - `{type} name - description` (type is stripped)
///
/// Output: `* \`name\` - description`
fn format_param(rest: &str) -> String {
    let rest = rest.trim();

    // Strip optional JSDoc type annotation `{...}`
    let rest = if rest.starts_with('{') {
        if let Some(end) = rest.find('}') {
            rest[end + 1..].trim()
        } else {
            rest
        }
    } else {
        rest
    };

    // Split into name and description
    if let Some((name, desc)) = rest.split_once(" - ") {
        format!("* `{}` - {}", name.trim(), desc.trim())
    } else if let Some((name, desc)) = rest.split_once(' ') {
        format!("* `{}` - {}", name.trim(), desc.trim())
    } else {
        format!("* `{rest}`")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_single_line() {
        assert_eq!(
            clean_jsdoc(" A simple description "),
            "A simple description"
        );
    }

    #[test]
    fn test_clean_multi_line() {
        let raw = "\n * First line\n * Second line\n ";
        assert_eq!(clean_jsdoc(raw), "First line\nSecond line");
    }

    #[test]
    fn test_param_conversion() {
        let raw = "\n * Does a thing.\n * @param x - the value\n * @returns the result\n ";
        assert_eq!(
            clean_jsdoc(raw),
            "Does a thing.\n\n* `x` - the value\n\nReturns: the result"
        );
    }

    #[test]
    fn test_param_without_dash() {
        let raw = "\n * Hello.\n * @param source Source code to parse\n ";
        assert_eq!(
            clean_jsdoc(raw),
            "Hello.\n\n* `source` - Source code to parse"
        );
    }

    #[test]
    fn test_multiple_params() {
        let raw = "\n * Parse it.\n * @param source Source code\n * @param name Optional name\n * @returns The parsed result.\n ";
        assert_eq!(
            clean_jsdoc(raw),
            "Parse it.\n\n* `source` - Source code\n* `name` - Optional name\n\nReturns: The parsed result."
        );
    }

    #[test]
    fn test_example_block() {
        let raw = "\n * Do something.\n * @example\n * const x = foo();\n * console.log(x);\n ";
        assert_eq!(
            clean_jsdoc(raw),
            "Do something.\n\n## Example\n\n```js\nconst x = foo();\nconsole.log(x);\n```"
        );
    }

    #[test]
    fn test_multiple_examples() {
        let raw = "\n * Thing.\n * @example\n * foo();\n * @example\n * bar();\n ";
        assert_eq!(
            clean_jsdoc(raw),
            "Thing.\n\n## Example\n\n```js\nfoo();\n```\n\n## Example\n\n```js\nbar();\n```"
        );
    }

    #[test]
    fn test_param_with_jsdoc_type() {
        assert_eq!(
            format_param("{string} name - the name"),
            "* `name` - the name"
        );
    }

    #[test]
    fn slice_tags_are_recorded_and_stripped() {
        let raw = "\n * Writes data.\n * @param data {@slice view} consumed synchronously\n * @param other - untouched\n ";
        let (doc, info) = clean_jsdoc_with_info(raw);
        assert_eq!(
            info.param_slice_modes,
            vec![("data".to_string(), "view".to_string())]
        );
        assert!(doc.contains("* `data` - consumed synchronously"));
        assert!(!doc.contains("@slice"));

        // The property-doc form: a bare tag in the description.
        let raw = "\n * Buffer contents. {@slice copy}\n ";
        let (doc, info) = clean_jsdoc_with_info(raw);
        assert_eq!(info.slice_mode.as_deref(), Some("copy"));
        assert_eq!(doc, "Buffer contents.");

        let raw = "\n * @param buf {@slice mut view} filled\n ";
        let (_, info) = clean_jsdoc_with_info(raw);
        let (_, mode) = &info.param_slice_modes[0];
        assert_eq!(
            crate::ir::SliceModeHint::parse(mode),
            Some(crate::ir::SliceModeHint::View { mutable: true })
        );
    }

    #[test]
    fn slice_tag_param_name_forms() {
        assert_eq!(param_name("data - desc"), Some("data".to_string()));
        assert_eq!(param_name("{number[]} data desc"), Some("data".to_string()));
        assert_eq!(param_name("[data=1] desc"), Some("data".to_string()));
        assert_eq!(param_name(""), None);
        // Unknown modes are recorded raw; the attach point validates.
        let (rest, mode) = extract_slice_tag("data {@slice bogus} desc");
        assert_eq!(mode.as_deref(), Some("bogus"));
        assert_eq!(rest, "data desc");
    }

    #[test]
    fn test_description_only() {
        let raw = "\n * Just a description with `inline code`.\n ";
        assert_eq!(clean_jsdoc(raw), "Just a description with `inline code`.");
    }

    #[test]
    fn test_example_between_tags() {
        let raw = "\n * Desc.\n * @example\n * code();\n * @returns result\n ";
        assert_eq!(
            clean_jsdoc(raw),
            "Desc.\n\nReturns: result\n\n## Example\n\n```js\ncode();\n```"
        );
    }

    fn parse(raw: &str) -> (String, JsDocInfo) {
        clean_jsdoc_with_info(raw)
    }

    #[test]
    fn test_throws_single_braced_type() {
        let raw = "\n * Does X.\n * @throws {TypeError} when foo is bad\n ";
        let (doc, info) = parse(raw);
        assert_eq!(info.throws, vec!["TypeError"]);
        // The Errors section appears in the rendered doc with the raw type
        // and prose preserved.
        assert!(doc.contains("## Errors"));
        assert!(doc.contains("`TypeError` — when foo is bad"));
    }

    #[test]
    fn test_throws_union() {
        let raw = "\n * @throws {TypeError | RangeError} on bad input\n ";
        let (_doc, info) = parse(raw);
        assert_eq!(info.throws, vec!["TypeError", "RangeError"]);
    }

    #[test]
    fn test_throws_link_form() {
        let raw = "\n * @throws {@link ImagesError} if upload fails\n ";
        let (doc, info) = parse(raw);
        assert_eq!(info.throws, vec!["ImagesError"]);
        // The rendered doc uses the linked name without the `@link` marker.
        assert!(doc.contains("`ImagesError` — if upload fails"));
    }

    #[test]
    fn test_throws_multiple_lines_dedup_preserves_order() {
        // Multiple `@throws` lines accumulate into the same union, with
        // duplicates collapsed but order preserved across lines.
        let raw = "
                 * @throws {NotFoundError} if not found
                 * @throws {BadRequestError} if invalid
                 * @throws {NotFoundError} again
                 ";
        let (_doc, info) = parse(raw);
        assert_eq!(info.throws, vec!["NotFoundError", "BadRequestError"]);
    }

    #[test]
    fn test_throws_pure_prose_has_no_types() {
        let raw = "\n * @throws If the resource does not exist, an error is thrown.\n ";
        let (doc, info) = parse(raw);
        assert!(info.throws.is_empty());
        // Prose still surfaces in the rendered Errors section.
        assert!(doc.contains("## Errors"));
        assert!(doc.contains("If the resource does not exist"));
    }

    #[test]
    fn test_throws_primitives_filtered() {
        // Primitive types in the union don't make it into `info.throws`
        // since they aren't useful as a Rust error type.
        let raw = "\n * @throws {TypeError | string} bad input\n ";
        let (_doc, info) = parse(raw);
        assert_eq!(info.throws, vec!["TypeError"]);
        assert!(!info.nothrow);
    }

    #[test]
    fn test_throws_unmatched_brace_falls_back_to_prose() {
        // If `}` is missing we don't attempt structured parsing.
        let raw = "\n * @throws {TypeError if oops\n ";
        let (_doc, info) = parse(raw);
        assert!(info.throws.is_empty());
        assert!(!info.nothrow);
    }

    #[test]
    fn test_no_throws_yields_empty_info() {
        let raw = "\n * Just a description.\n ";
        let (_doc, info) = parse(raw);
        assert!(info.throws.is_empty());
        assert!(!info.nothrow);
    }

    #[test]
    fn test_throws_never_sets_nothrow() {
        // `@throws {never}` is the explicit "this never throws" annotation —
        // it sets `nothrow` and contributes no named type.
        let raw = "\n * Always succeeds.\n * @throws {never}\n ";
        let (_doc, info) = parse(raw);
        assert!(info.throws.is_empty());
        assert!(info.nothrow);
        assert_eq!(info.throws(), crate::ir::Throws::Never);
    }

    #[test]
    fn test_throws_never_omits_errors_section() {
        // `@throws {never}` is a "negative" annotation — it documents the
        // absence of failure modes. Surfacing it under an `## Errors`
        // heading would read backwards, so the rendered doc has no
        // Errors section at all.
        let raw = "\n * Always succeeds.\n * @throws {never} guaranteed by construction\n ";
        let (doc, info) = parse(raw);
        assert!(info.throws.is_empty());
        assert!(info.nothrow);
        assert!(!doc.contains("## Errors"));
        assert!(!doc.contains("never"));
    }

    #[test]
    fn test_throws_never_alongside_typed_throws_keeps_errors_section() {
        // If a callable has *both* `@throws {never}` and `@throws {T}`
        // lines (a degenerate but possible JSDoc), the typed one still
        // surfaces in the Errors section. The `never` line is dropped
        // from the prose, but only the never line — typed throws win.
        let raw = "
            * @throws {never} this branch never fires
            * @throws {TypeError} when foo is bad
            ";
        let (doc, info) = parse(raw);
        assert_eq!(info.throws, vec!["TypeError"]);
        assert!(info.nothrow); // we still saw the never marker
        assert!(doc.contains("## Errors"));
        assert!(doc.contains("`TypeError`"));
        assert!(!doc.contains("this branch never fires"));
    }

    #[test]
    fn test_throws_never_in_union_is_absorbed() {
        // `T | never` is just `T` in the TS type system — we mirror that
        // here. The `never` arm is silently dropped and the residual type
        // wins, with `nothrow` staying false.
        let raw = "\n * @throws {never | TypeError} sometimes\n ";
        let (_doc, info) = parse(raw);
        assert_eq!(info.throws, vec!["TypeError"]);
        assert!(!info.nothrow);
        assert_eq!(
            info.throws(),
            crate::ir::Throws::Type(crate::ir::TypeRef::ident("TypeError"))
        );
    }

    #[test]
    fn test_tw_rejects_is_gone_with_its_line() {
        use crate::ir::Throws;
        let raw = "
            * Loads it.
            * @throws {RangeError} on a bad offset
            * @tw-rejects {TypeError | Missing} when the fetch fails
            ";
        let (doc, info) = parse(raw);
        assert_eq!(info.throws, vec!["RangeError"]);
        assert_eq!(
            doc,
            "Loads it.\n\n## Errors\n\n* `RangeError` — on a bad offset"
        );
        let (doc, info) = parse("\n * Always settles.\n * @tw-rejects {never} by design\n ");
        assert_eq!(doc, "Always settles.");
        assert_eq!(info.throws(), Throws::None);

        // A longer tag isn't this one, and after another tag on its line
        // it's that tag's prose, as `@tw-abi` is.
        let (doc, _) = parse("\n * @tw-rejects\n * @tw-rejectsX {A}\n ");
        assert_eq!(doc, "@tw-rejectsX {A}");
        let (doc, info) = parse("\n * @throws {A} @tw-rejects {B}\n ");
        assert_eq!(info.throws, vec!["A"]);
        assert_eq!(doc, "## Errors\n\n* `A` — @tw-rejects {B}");
        let (doc, info) = parse("\n * @throws {A} @tw-abi u16\n ");
        assert_eq!(info.abi_type, None);
        assert_eq!(doc, "## Errors\n\n* `A` — @tw-abi u16");
    }

    fn stated(raw: &str) -> (Option<String>, Stated) {
        Stated::split(Some(&clean_jsdoc(raw)))
    }

    fn deprecated(note: Option<&str>) -> Option<Option<String>> {
        Some(note.map(str::to_string))
    }

    #[test]
    fn deprecated_is_stated_with_its_note_and_leaves_the_doc() {
        let (doc, s) = stated("\n * Reads it.\n * @deprecated\n ");
        assert_eq!(doc.as_deref(), Some("Reads it."));
        assert_eq!(s.deprecated, deprecated(None));

        let (doc, s) = stated(" @deprecated Use `read` instead. ");
        assert_eq!(doc, None);
        assert_eq!(s.deprecated, deprecated(Some("Use `read` instead.")));

        // A note runs to the end of its paragraph, or to the next tag.
        let raw = "
            * Reads it.
            * @deprecated Use `read`
            *   instead.
            *
            * [MDN Reference](https://example.com)
            * @param key - the key
            ";
        let (doc, s) = stated(raw);
        assert_eq!(s.deprecated, deprecated(Some("Use `read` instead.")));
        assert_eq!(
            doc.as_deref(),
            Some("Reads it.\n\n[MDN Reference](https://example.com)\n\n* `key` - the key")
        );
        let (doc, s) = stated("\n * @deprecated\n * Gone in 2.\n * @returns nothing\n ");
        assert_eq!(s.deprecated, deprecated(Some("Gone in 2.")));
        assert_eq!(doc.as_deref(), Some("Returns: nothing"));

        // A tag between two paragraphs leaves one break.
        let (doc, s) = stated("\n * One.\n *\n * @deprecated\n *\n * Two.\n ");
        assert_eq!(s.deprecated, deprecated(None));
        assert_eq!(doc.as_deref(), Some("One.\n\nTwo."));

        // The first of two is the one, and a longer tag is another.
        let (_, s) = stated("\n * @deprecated first\n * @deprecated second\n ");
        assert_eq!(s.deprecated, deprecated(Some("first")));
        let (doc, s) = stated(" @deprecatedSince 2 ");
        assert_eq!(doc.as_deref(), Some("@deprecatedSince 2"));
        assert_eq!(s, Stated::default());
        // Within a line it is prose, as every tag is.
        let (doc, s) = stated(" Old. @deprecated ");
        assert_eq!(doc.as_deref(), Some("Old. @deprecated"));
        assert_eq!(s, Stated::default());
        // An inline tag is rendered, in the note as in the doc.
        let raw = "\n * See {@link Other}.\n * @deprecated Use {@link Other | the other} or {@linkcode Third}.\n ";
        let (doc, s) = stated(raw);
        assert_eq!(doc.as_deref(), Some("See `Other`."));
        let note = "Use the other or `Third`.";
        assert_eq!(s.deprecated, deprecated(Some(note)));
    }

    #[test]
    fn each_feature_is_stated_once_by_its_first_word() {
        let raw = "
            * A queue.
            * @tw-feature queues
            * @tw-feature retries Redelivery of a message.
            * @tw-feature queues
            * @tw-feature
            * @tw-abi u16
            ";
        let (doc, s) = stated(raw);
        assert_eq!(doc.as_deref(), Some("A queue."));
        assert_eq!(s.features, ["queues", "retries"]);
        assert_eq!(s.deprecated, None);

        let (doc, s) = stated(" @tw-featured d1 ");
        assert_eq!(doc.as_deref(), Some("@tw-featured d1"));
        assert!(s.is_empty());
    }

    #[test]
    fn a_struct_tag_is_stated_and_leaves_the_doc() {
        let (doc, s) = stated("\n * A point.\n * @tw-struct\n * @deprecated\n ");
        assert_eq!(doc.as_deref(), Some("A point."));
        assert!(s.record);
        assert_eq!(s.deprecated, deprecated(None));
        assert_eq!(
            s.onto(&doc).as_deref(),
            Some("A point.\n@deprecated\n@tw-struct")
        );

        // The tag takes no value: what follows it is the doc's.
        let (doc, s) = stated(" @tw-struct A point. ");
        assert_eq!(doc.as_deref(), Some("A point."));
        assert!(s.record);

        // Another tag, and the tag in prose, state nothing.
        for raw in [" @tw-structs ", " A `@tw-struct` crosses by value. "] {
            let (doc, s) = stated(raw);
            assert_eq!(doc.as_deref(), Some(raw.trim()));
            assert!(s.is_empty(), "{raw}");
        }

        // Either block of a declaration makes it one.
        let mut doc = Some("Text.".to_string());
        merge_stated(&mut doc, &Some("@tw-struct".to_string()));
        assert_eq!(doc.as_deref(), Some("Text.\n@tw-struct"));
        let mut doc = Some("@tw-struct".to_string());
        merge_stated(&mut doc, &None);
        assert_eq!(doc.as_deref(), Some("@tw-struct"));
    }

    #[test]
    fn a_feature_tag_that_is_not_one_name_is_found_by_what_is_not_read() {
        let source = "/**
 * A queue.
 * @tw-feature queues
 * @tw-feature retries dead-letter
 * @tw-feature
 */
declare class Queue {}
/** @tw-feature r2 The object store. */ interface R2 {}
/** A `@tw-feature a b` in prose is prose. @tw-featured c d */
declare function f(/** @tw-feature */ a: string): void;
";
        let allocator = oxc_allocator::Allocator::default();
        let parsed =
            oxc_parser::Parser::new(&allocator, source, oxc_span::SourceType::d_ts()).parse();
        let docs = DocComments::new(&parsed.program.comments, source);
        let unread: Vec<(&str, String)> = docs
            .unread_features()
            .into_iter()
            .map(|(span, message)| (&source[span.start as usize..span.end as usize], message))
            .collect();
        let rest = |name: &str, rest: &str| {
            format!(
                "`@tw-feature` names one feature, `{name}`: `{rest}` isn't read, \
                 and another feature takes a tag of its own"
            )
        };
        let none = "`@tw-feature` names no feature, so it states none".to_string();
        assert_eq!(
            unread,
            [
                ("dead-letter", rest("retries", "dead-letter")),
                ("@tw-feature", none.clone()),
                ("The object store.", rest("r2", "The object store.")),
                ("@tw-feature", none),
            ]
        );
    }

    #[test]
    fn merged_blocks_are_deprecated_together_and_have_the_features_of_each() {
        let of = |raw: &str| Stated::of(&Some(clean_jsdoc(raw)));
        let mut both = of("\n * @deprecated\n * @tw-feature a\n * @tw-feature b\n ");
        both.merge(&of(
            "\n * @deprecated later\n * @tw-feature c\n * @tw-feature a\n ",
        ));
        assert_eq!(both.deprecated, deprecated(Some("later")));
        assert_eq!(both.features, ["a", "b", "c"]);

        let mut one = of(" @deprecated ");
        one.merge(&Stated::default());
        assert!(one.is_empty());

        let mut doc = Some("Text.\n@deprecated\n@tw-feature a".to_string());
        merge_stated(&mut doc, &Some("Other.\n@tw-feature b".to_string()));
        assert_eq!(doc.as_deref(), Some("Text.\n@tw-feature a\n@tw-feature b"));
        assert_eq!(Stated::default().onto(&doc).as_deref(), Some("Text."));
        assert_eq!(
            Stated::of(&doc).onto(&None).as_deref(),
            Some("@tw-feature a\n@tw-feature b")
        );
        assert_eq!(Stated::default().onto(&None), None);
    }

    #[test]
    fn test_throws_never_only_after_primitives_filtered() {
        // `{never | string}` filters `string` and leaves `never` alone —
        // since no real types remain, this is treated as nothrow.
        let raw = "\n * @throws {never | string} dead code\n ";
        let (_doc, info) = parse(raw);
        assert!(info.throws.is_empty());
        assert!(info.nothrow);
    }

    #[test]
    fn test_inline_example_is_a_code_span() {
        let raw = "\n * The country.\n * @example \"GB\"\n ";
        assert_eq!(clean_jsdoc(raw), "The country.\n\n## Example\n\n`\"GB\"`");
    }

    #[test]
    fn test_fenced_example_keeps_its_fences() {
        let raw = "\n * Get one.\n * @example\n * ```ts\n * get(\"a\");\n * ```\n ";
        assert_eq!(
            clean_jsdoc(raw),
            "Get one.\n\n## Example\n\n```ts\nget(\"a\");\n```"
        );
    }

    #[test]
    fn test_bare_fence_is_labelled_js() {
        // rustdoc would test an unlabelled block as Rust.
        let raw = "\n * Fetch it.\n * ```\n * fetch(url);\n * ```\n * @example\n * ```\n * get(\"a\");\n * ```\n ";
        assert_eq!(
            clean_jsdoc(raw),
            "Fetch it.\n```js\nfetch(url);\n```\n\n## Example\n\n```js\nget(\"a\");\n```"
        );
    }

    #[test]
    fn test_default_renders_as_a_sentence() {
        let raw = "\n * The region.\n * @default \"\"\n ";
        assert_eq!(clean_jsdoc(raw), "The region.\n\nDefaults to `\"\"`.");
    }

    #[test]
    fn test_doubled_star_before_a_tag() {
        // A `** @tag` line is the tag, which `Stated` reads off the doc.
        let (doc, stated) = Stated::split(Some(&clean_jsdoc("\n ** @deprecated\n ")));
        assert_eq!(doc, None);
        assert_eq!(stated.deprecated, Some(None));
    }

    #[test]
    fn test_deprecated_note_renders_its_links() {
        let (doc, stated) = Stated::split(Some(&clean_jsdoc(" @deprecated Use {@link backend}. ")));
        assert_eq!(doc, None);
        assert_eq!(stated.deprecated, Some(Some("Use `backend`.".to_string())));
    }

    #[test]
    fn test_see_autolinks_a_url() {
        let raw = "\n * Limits.\n * @see https://example.com/a\n ";
        assert_eq!(
            clean_jsdoc(raw),
            "Limits.\n\n## See also\n\n* <https://example.com/a>"
        );
    }

    #[test]
    fn test_inline_links() {
        assert_eq!(
            clean_jsdoc(" See {@link certRFC9440}. "),
            "See `certRFC9440`."
        );
        assert_eq!(
            clean_jsdoc(" See {@link Foo.bar the bar}. "),
            "See the bar."
        );
        assert_eq!(
            clean_jsdoc(" See {@link https://x.dev|the docs}. "),
            "See [the docs](https://x.dev)."
        );
        assert_eq!(
            clean_jsdoc(" See {@linkcode https://x.dev}. "),
            "See <https://x.dev>."
        );
        assert_eq!(clean_jsdoc(" Not {@slicey}. "), "Not {@slicey}.");
    }
}
