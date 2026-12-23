//! The profile (IR.md §12): the settings the bridge generator and the
//! language generator share. The IR is unchanged by it.
//!
//! The text form is a list of entries separated by newlines or commas, with
//! `#` comments. A preset (`all-linear`, `all-gc`, `all-host`) may come first; every
//! other entry is `key = value`:
//!
//! ```text
//! all-gc
//! memory = 32
//! str = host
//! rename.tw:terminated = __instance_terminated
//! mangle = env
//! ```
//!
//! `tls.<export> = <bytes>` is keyed as a rename is, by a global the
//! language exports.
//!
//! With no preset the base is `all-linear`.

use std::collections::BTreeMap;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carrier {
    Linear,
    Gc,
    /// `externref`: the JS value itself (a typed array, a JS array, or a
    /// language object externalized with `extern.convert_any`), for
    /// languages whose interop can't name GC types.
    Host,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Wtf16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrCarrier {
    Linear(Encoding),
    Gc(Encoding),
    /// `externref` JS strings, used natively through `wasm:js-string`.
    Host,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryWidth {
    M32,
    M64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eh {
    /// `try_table` / `exnref`.
    Modern,
    /// `try` / `catch` / `rethrow`.
    Legacy,
}

/// How core functions between the language and the bridge return (§12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Results {
    Multi,
    /// Slot 0 is the result, and the rest go through the spill, for
    /// languages that can't declare multi-value functions.
    Single,
}

/// An optional box's none in Wasm (§12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxNone {
    /// `ref.null`: the bridge folds both JS empties into it, and writes the
    /// node's default for it.
    Null,
    /// The unit box, `undefined`, with empties kept faithfully.
    Unit,
}

/// Which values from JS the bridge validates (§10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Validation {
    /// Every value.
    On,
    /// What an untrusted binding receives. What a trusted binding receives
    /// is trusted.
    Untrusted,
    /// Nothing: every value is trusted.
    Off,
}

/// How a JS reference crosses between the language and the bridge (§13).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refs {
    /// The `externref` itself.
    Externref,
    /// An `i32` slot in `tw:table` (§14), for languages that can't name
    /// `externref`.
    Index,
}

/// How `throws` errors cross between the language and the bridge (§15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Throws {
    /// A tag per error enum, `("tw:tag", E)`.
    Tag,
    /// JS exceptions in, `("tw:err", "set:E")` out, for languages that
    /// can't import tags.
    Js,
    /// No exception enters the language: an import that can throw returns
    /// a leading `i32` status, for languages that can neither catch a Wasm
    /// exception nor unwind through their frames.
    Status,
}

/// Who keeps the language's shadow stack across a JSPI suspension (§16).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stack {
    /// The language saves and restores it around each suspension.
    Language,
    /// The bridge moves a parked call's frames out and back, through the
    /// stack pointer the language exports as `__stack_pointer`.
    Bridge,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// `T[]`.
    pub vec: Carrier,
    /// `arr<T>`.
    pub array: Carrier,
    pub str: StrCarrier,
    pub handles: Carrier,
    /// The linear memory, defined and exported by the language. GC doesn't
    /// preclude one (for `*T[]`).
    pub memory: Option<MemoryWidth>,
    pub eh: Eh,
    pub validation: Validation,
    pub box_none: BoxNone,
    /// `tw:terminated`, checked on every entry.
    pub termination_flag: bool,
    /// Exported-class finalizers (linear handles only).
    pub finalizers: bool,
    pub results: Results,
    pub throws: Throws,
    /// JSPI (§16): the bridge provides `("tw:future", "suspend")` and
    /// `suspend_list`, which suspend the language, and calls the exports
    /// and callbacks returning a future through `WebAssembly.promising`.
    pub jspi: bool,
    /// Under JSPI, who keeps the language's shadow stack while a call is
    /// parked (§16).
    pub stack: Stack,
    /// Under `stack = bridge`, the language's per-thread statics (§16):
    /// the exported global holding each one's address, and its size in
    /// bytes.
    pub tls: BTreeMap<String, u32>,
    pub refs: Refs,
    /// Protocol name overrides, default name → name.
    pub renames: BTreeMap<String, String>,
    /// `mangle = <module>` (§19): the language imports what the bridge
    /// provides from this one module, and it and the exports this spec
    /// names are under [`crate::mangle`]d names.
    pub mangle: Option<String>,
}

impl Default for Profile {
    fn default() -> Profile {
        Profile::all_linear()
    }
}

/// A profile text error, at a 1-based entry line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "profile line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for Error {}

const PRESETS: [&str; 3] = ["all-linear", "all-gc", "all-host"];

impl Profile {
    /// Every category linear, memory32: the Rust preset.
    pub fn all_linear() -> Profile {
        Profile {
            vec: Carrier::Linear,
            array: Carrier::Linear,
            str: StrCarrier::Linear(Encoding::Utf8),
            handles: Carrier::Linear,
            memory: Some(MemoryWidth::M32),
            eh: Eh::Modern,
            validation: Validation::On,
            box_none: BoxNone::Null,
            termination_flag: false,
            finalizers: true,
            results: Results::Multi,
            throws: Throws::Tag,
            jspi: false,
            stack: Stack::Language,
            tls: BTreeMap::new(),
            refs: Refs::Externref,
            renames: BTreeMap::new(),
            mangle: None,
        }
    }

    /// Every category GC, with no linear memory.
    pub fn all_gc() -> Profile {
        Profile {
            vec: Carrier::Gc,
            array: Carrier::Gc,
            str: StrCarrier::Gc(Encoding::Wtf16),
            handles: Carrier::Gc,
            memory: None,
            ..Profile::all_linear()
        }
    }

    /// Every category on `externref`, with no linear memory: languages
    /// whose interop has no GC types (Kotlin/Wasm).
    pub fn all_host() -> Profile {
        Profile {
            vec: Carrier::Host,
            array: Carrier::Host,
            str: StrCarrier::Host,
            handles: Carrier::Host,
            memory: None,
            finalizers: false,
            ..Profile::all_linear()
        }
    }

    pub fn preset(name: &str) -> Option<Profile> {
        match name {
            "all-linear" => Some(Profile::all_linear()),
            "all-gc" => Some(Profile::all_gc()),
            "all-host" => Some(Profile::all_host()),
            _ => None,
        }
    }

    /// A protocol name after renames: `name(protocol::TERMINATED)`. An
    /// import's group and an export's whole name are each a name (§19), and
    /// every one the bridge takes or the lowered JSON gives is read here.
    pub fn name<'a>(&'a self, default: &'a str) -> &'a str {
        self.renames.get(default).map_or(default, String::as_str)
    }

    /// A member's import module (§5) as the language declares it: the
    /// globals' is a protocol name, and a module specifier is the IR's.
    pub fn module<'a>(&'a self, module: &'a str) -> &'a str {
        match module == crate::protocol::GLOBAL {
            true => self.name(module),
            false => module,
        }
    }

    /// The import `(module, name)` as the language module declares it, both
    /// already the profile's ([`Profile::name`], [`Profile::module`]).
    pub fn import(&self, module: &str, name: &str) -> crate::protocol::Import {
        match &self.mangle {
            Some(m) => crate::protocol::Import::new(m, crate::mangle::import(module, name)),
            None => crate::protocol::Import::new(module, name),
        }
    }

    /// The export `default`, a key or a protocol export's default name, as
    /// the language module declares it: the name a `rename` gives it, as
    /// written, and otherwise under `mangle` its symbol. The memory and
    /// the stack pointer are the toolchain's to name, so never a symbol,
    /// as a `tls` export is, which the profile names itself.
    pub fn export(&self, default: &str) -> String {
        let toolchains =
            [crate::protocol::MEMORY, crate::protocol::STACK_POINTER].contains(&default);
        match (self.renames.get(default), &self.mangle) {
            (Some(to), _) => to.clone(),
            (None, Some(_)) if !toolchains => crate::mangle::export(default),
            (None, _) => default.into(),
        }
    }

    /// The default name of the export the language module declares as
    /// `name`, `None` for one that is the toolchain's own under `mangle`.
    pub fn export_of(&self, name: &str) -> Option<String> {
        if let Some((default, _)) = self.renames.iter().find(|(_, to)| *to == name) {
            return Some(default.clone());
        }
        match &self.mangle {
            Some(_) if self.written(name) => Some(name.into()),
            Some(_) => crate::mangle::export_of(name),
            None => Some(name.into()),
        }
    }

    /// Whether the export `name` is one the profile gives as written,
    /// which `mangle` leaves: a `rename`'s, the memory, the stack pointer
    /// or a `tls` export.
    pub fn written(&self, name: &str) -> bool {
        self.renames.values().any(|to| to == name)
            || self.tls.contains_key(name)
            || [crate::protocol::MEMORY, crate::protocol::STACK_POINTER]
                .iter()
                .any(|d| self.name(d) == name)
    }

    /// Whether any category is carried in linear memory.
    pub fn uses_linear(&self) -> bool {
        self.vec == Carrier::Linear
            || self.array == Carrier::Linear
            || matches!(self.str, StrCarrier::Linear(_))
            || self.handles == Carrier::Linear
    }

    /// Consistency: linear categories (including linear handles, which are
    /// pointers) need a memory.
    pub fn check(&self) -> Result<(), String> {
        if self.uses_linear() && self.memory.is_none() {
            return Err("a linear category needs `memory = 32` or `memory = 64`".into());
        }
        if self.refs == Refs::Index {
            let linear = self.vec == Carrier::Linear
                && self.array == Carrier::Linear
                && matches!(self.str, StrCarrier::Linear(_))
                && self.handles == Carrier::Linear;
            if !linear {
                return Err("`refs = index` needs every category linear".into());
            }
            if self.throws == Throws::Js {
                return Err(
                    "`refs = index` can't catch a JS exception, so it can't use `throws = js`"
                        .into(),
                );
            }
        }
        if self.stack == Stack::Bridge {
            if !self.jspi {
                return Err("`stack = bridge` needs `jspi = on`".into());
            }
            if self.memory.is_none() {
                return Err("`stack = bridge` needs `memory = 32` or `memory = 64`".into());
            }
        }
        if !self.tls.is_empty() && self.stack != Stack::Bridge {
            return Err("`tls.<export>` needs `stack = bridge`".into());
        }
        // The bridge module catches a foreign exception by reference.
        if self.throws == Throws::Status && self.eh != Eh::Modern {
            return Err("`throws = status` needs `eh = modern`".into());
        }
        Ok(())
    }

    pub fn parse(src: &str) -> Result<Profile, Error> {
        let mut entries = Vec::new();
        for (i, line) in src.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("");
            for e in line.split(',') {
                let e = e.trim();
                if !e.is_empty() {
                    entries.push((i + 1, e));
                }
            }
        }
        let mut p = Profile::all_linear();
        for (n, &(line, e)) in entries.iter().enumerate() {
            let err = |message: String| Error { line, message };
            let Some((key, value)) = e.split_once('=') else {
                match Profile::preset(e) {
                    Some(preset) if n == 0 => {
                        p = preset;
                        continue;
                    }
                    Some(_) => return Err(err(format!("the preset `{e}` must come first"))),
                    None => {
                        return Err(err(format!(
                            "expected `key = value` or a preset ({}), found `{e}`",
                            PRESETS.join(", ")
                        )))
                    }
                }
            };
            let (key, value) = (key.trim(), value.trim());
            if let Some(default) = key.strip_prefix("rename.") {
                if default.is_empty() || value.is_empty() {
                    return Err(err("`rename.<name> = <new name>`".into()));
                }
                if default == crate::protocol::TABLE
                    || default.starts_with(crate::protocol::TABLE_GROUP)
                {
                    return Err(err(format!(
                        "`rename.{default}`: the bridge defines `tw:table`, which the language imports (IR.md §14, migrating a generator)"
                    )));
                }
                p.renames.insert(default.into(), value.into());
                continue;
            }
            if let Some(export) = key.strip_prefix("tls.") {
                if export.is_empty() {
                    return Err(err("`tls.<export> = <bytes>`".into()));
                }
                match value.parse::<u32>() {
                    Ok(bytes) if bytes != 0 => p.tls.insert(export.into(), bytes),
                    _ => return Err(err(format!("`{value}` is not a size in bytes for `{key}`"))),
                };
                continue;
            }
            let bad = || err(format!("`{value}` is not a valid `{key}`"));
            match key {
                "mangle" if value.is_empty() => return Err(err("`mangle = <module>`".into())),
                "mangle" if value == "off" => p.mangle = None,
                "mangle" => p.mangle = Some(value.into()),
                "vec" => p.vec = carrier(value).ok_or_else(bad)?,
                "array" => p.array = carrier(value).ok_or_else(bad)?,
                "handles" => p.handles = carrier(value).ok_or_else(bad)?,
                "str" => p.str = str_carrier(value).ok_or_else(bad)?,
                "memory" => {
                    p.memory = match value {
                        "none" => None,
                        "32" => Some(MemoryWidth::M32),
                        "64" => Some(MemoryWidth::M64),
                        _ => return Err(bad()),
                    }
                }
                "eh" => {
                    p.eh = match value {
                        "modern" => Eh::Modern,
                        "legacy" => Eh::Legacy,
                        _ => return Err(bad()),
                    }
                }
                "validation" => {
                    p.validation = match value {
                        "on" => Validation::On,
                        "untrusted" => Validation::Untrusted,
                        "off" => Validation::Off,
                        _ => return Err(bad()),
                    }
                }
                "box-none" => {
                    p.box_none = match value {
                        "null" => BoxNone::Null,
                        "unit" => BoxNone::Unit,
                        _ => return Err(bad()),
                    }
                }
                "termination" => p.termination_flag = switch(value).ok_or_else(bad)?,
                "finalizers" => p.finalizers = switch(value).ok_or_else(bad)?,
                "jspi" => p.jspi = switch(value).ok_or_else(bad)?,
                "stack" => {
                    p.stack = match value {
                        "language" => Stack::Language,
                        "bridge" => Stack::Bridge,
                        _ => return Err(bad()),
                    }
                }
                "results" => {
                    p.results = match value {
                        "multi" => Results::Multi,
                        "single" => Results::Single,
                        _ => return Err(bad()),
                    }
                }
                "refs" => {
                    p.refs = match value {
                        "externref" => Refs::Externref,
                        "index" => Refs::Index,
                        _ => return Err(bad()),
                    }
                }
                "throws" => {
                    p.throws = match value {
                        "tag" => Throws::Tag,
                        "js" => Throws::Js,
                        "status" => Throws::Status,
                        _ => return Err(bad()),
                    }
                }
                _ => return Err(err(format!("unknown setting `{key}`"))),
            }
        }
        let last = entries.last().map_or(1, |e| e.0);
        p.check().map_err(|message| Error {
            line: last,
            message,
        })?;
        Ok(p)
    }
}

/// Every setting, one per line, in the text form [`Profile::parse`] reads.
impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let carrier = |c: Carrier| match c {
            Carrier::Linear => "linear",
            Carrier::Gc => "gc",
            Carrier::Host => "host",
        };
        let on = |b: bool| if b { "on" } else { "off" };
        writeln!(f, "vec = {}", carrier(self.vec))?;
        writeln!(f, "array = {}", carrier(self.array))?;
        let enc = |e: Encoding| match e {
            Encoding::Utf8 => "utf8",
            Encoding::Wtf16 => "wtf16",
        };
        match self.str {
            StrCarrier::Linear(e) => writeln!(f, "str = linear+{}", enc(e))?,
            StrCarrier::Gc(e) => writeln!(f, "str = gc+{}", enc(e))?,
            StrCarrier::Host => writeln!(f, "str = host")?,
        }
        writeln!(f, "handles = {}", carrier(self.handles))?;
        let memory = match self.memory {
            None => "none",
            Some(MemoryWidth::M32) => "32",
            Some(MemoryWidth::M64) => "64",
        };
        writeln!(f, "memory = {memory}")?;
        let eh = match self.eh {
            Eh::Modern => "modern",
            Eh::Legacy => "legacy",
        };
        writeln!(f, "eh = {eh}")?;
        let validation = match self.validation {
            Validation::On => "on",
            Validation::Untrusted => "untrusted",
            Validation::Off => "off",
        };
        writeln!(f, "validation = {validation}")?;
        let box_none = match self.box_none {
            BoxNone::Null => "null",
            BoxNone::Unit => "unit",
        };
        writeln!(f, "box-none = {box_none}")?;
        writeln!(f, "termination = {}", on(self.termination_flag))?;
        writeln!(f, "finalizers = {}", on(self.finalizers))?;
        let results = match self.results {
            Results::Multi => "multi",
            Results::Single => "single",
        };
        writeln!(f, "results = {results}")?;
        writeln!(f, "throws = {}", self.throws)?;
        writeln!(f, "jspi = {}", on(self.jspi))?;
        let stack = match self.stack {
            Stack::Language => "language",
            Stack::Bridge => "bridge",
        };
        writeln!(f, "stack = {stack}")?;
        let refs = match self.refs {
            Refs::Externref => "externref",
            Refs::Index => "index",
        };
        writeln!(f, "refs = {refs}")?;
        for (export, bytes) in &self.tls {
            writeln!(f, "tls.{export} = {bytes}")?;
        }
        for (from, to) in &self.renames {
            writeln!(f, "rename.{from} = {to}")?;
        }
        if let Some(module) = &self.mangle {
            writeln!(f, "mangle = {module}")?;
        }
        Ok(())
    }
}

impl fmt::Display for Throws {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Throws::Tag => "tag",
            Throws::Js => "js",
            Throws::Status => "status",
        })
    }
}

fn carrier(v: &str) -> Option<Carrier> {
    match v {
        "linear" => Some(Carrier::Linear),
        "gc" => Some(Carrier::Gc),
        "host" => Some(Carrier::Host),
        _ => None,
    }
}

/// `linear`, `gc` (UTF-8), `linear+wtf16`, `gc+utf8`, ..., `host`.
fn str_carrier(v: &str) -> Option<StrCarrier> {
    if v == "host" {
        return Some(StrCarrier::Host);
    }
    // GC strings default to WTF-16, which `wasm:js-string` reads directly.
    let (c, e) = v
        .split_once('+')
        .unwrap_or((v, if v == "gc" { "wtf16" } else { "utf8" }));
    let e = match e {
        "utf8" => Encoding::Utf8,
        "wtf16" => Encoding::Wtf16,
        _ => return None,
    };
    match carrier(c)? {
        Carrier::Linear => Some(StrCarrier::Linear(e)),
        Carrier::Gc => Some(StrCarrier::Gc(e)),
        Carrier::Host => None,
    }
}

fn switch(v: &str) -> Option<bool> {
    match v {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}
