//! Mangled names (IR.md §19), under a profile's `mangle = <module>`: every
//! import the bridge provides and every export the spec names as a C
//! identifier, for a toolchain that can name nothing else. An export the
//! toolchain names is left as written ([`crate::profile::Profile::export`]).
//!
//! A name is escaped as its UTF-8 bytes, percent-encoded with `_` for `%`:
//! an ASCII letter or digit stands for itself, and every other byte is `_`
//! and its two lowercase hex digits. An escape never holds `__`, which
//! separates the parts of a symbol:
//!
//! ```text
//! ("tw:future", "get<Response>")  twi__tw_3afuture__get_3cResponse_3e
//! "tw:call:fn(Event)"             twx__tw_3acall_3afn_28Event_29
//! ```
//!
//! The escape is a bijection onto the symbols [`import_of`] and
//! [`export_of`] read, so a symbol names one import or export and is read
//! back with no table.

/// The prefix of a mangled import, before its module and name.
pub const IMPORT: &str = "twi__";
/// The prefix of a mangled export.
pub const EXPORT: &str = "twx__";
const SEPARATOR: &str = "__";

/// `s` in `[A-Za-z0-9_]`, with no `__`.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b.is_ascii_alphanumeric() {
            true => out.push(b as char),
            false => {
                out.push('_');
                out.push(char::from_digit(u32::from(b >> 4), 16).unwrap());
                out.push(char::from_digit(u32::from(b & 15), 16).unwrap());
            }
        }
    }
    out
}

/// What [`escape`] wrote as `s`, `None` for any other string: a letter or
/// digit that is escaped, an uppercase hex digit, or bytes that aren't
/// UTF-8.
pub fn unescape(s: &str) -> Option<String> {
    let hex = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        match b {
            b'_' => {
                let b = hex(bytes.next()?)? << 4 | hex(bytes.next()?)?;
                if b.is_ascii_alphanumeric() {
                    return None;
                }
                out.push(b);
            }
            b if b.is_ascii_alphanumeric() => out.push(b),
            _ => return None,
        }
    }
    String::from_utf8(out).ok()
}

/// The symbol of the import `(module, name)`.
pub fn import(module: &str, name: &str) -> String {
    format!("{IMPORT}{}{SEPARATOR}{}", escape(module), escape(name))
}

/// The symbol of the export `name`.
pub fn export(name: &str) -> String {
    format!("{EXPORT}{}", escape(name))
}

/// The `(module, name)` a mangled import names.
pub fn import_of(symbol: &str) -> Option<(String, String)> {
    let (module, name) = symbol.strip_prefix(IMPORT)?.split_once(SEPARATOR)?;
    Some((unescape(module)?, unescape(name)?))
}

/// The name a mangled export names.
pub fn export_of(symbol: &str) -> Option<String> {
    unescape(symbol.strip_prefix(EXPORT)?)
}
