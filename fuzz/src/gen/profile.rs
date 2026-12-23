//! A profile (IR.md §12): a preset, or one with any of its settings moved,
//! with some of its protocol names renamed, and at times with its names
//! mangled, but those it renames an export to.

use ts_gen_abi::profile::{
    BoxNone, Carrier, Eh, Encoding, MemoryWidth, Profile, Refs, Results, StrCarrier, Throws,
    Validation,
};

use ts_gen_abi::protocol;

use crate::source::Source;

pub const PRESETS: [fn() -> Profile; 3] = [Profile::all_linear, Profile::all_gc, Profile::all_host];

/// Default names a profile renames (§12, §19): the language's exports, an
/// import's group, and a typed export by its whole name.
const RENAMED: &[&str] = &[
    protocol::TERMINATED,
    protocol::MEMORY,
    protocol::REALLOC,
    protocol::FREE,
    protocol::GLOBAL,
    protocol::BOX,
    protocol::CALL,
    protocol::FUTURE,
    protocol::RET,
    protocol::TAG,
    protocol::INSTANCEOF,
    protocol::NEW,
    protocol::LOOP_TICK,
    protocol::FUTURE_WAKE,
    "tw:call:fn()",
    "tw:call:fn(str)",
    "tw:drop:fn()",
    "tw:drop:C1",
];

pub fn profile(src: &mut Source) -> Profile {
    let preset = PRESETS[src.below(3)]();
    let mut p = match src.chance(96) {
        false => preset,
        true => moved(src, preset),
    };
    for _ in 0..src.count(3) {
        let default = *src.pick(RENAMED);
        let plain: String = default
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        // A toolchain's own name (`__instance_terminated`), or another of
        // the protocol's shape.
        let name = match src.flip() {
            false => format!("__{plain}"),
            true => format!("tw:x/{plain}"),
        };
        p.renames.insert(default.into(), name);
    }
    // A toolchain that names C identifiers alone (§19) mostly imports from
    // `env`. The others are a specifier, and a group of the protocol's.
    if src.chance(64) {
        let module = match src.below(8) {
            6 => "./bridge.js",
            7 => protocol::CALL,
            _ => "env",
        };
        p.mangle = Some(module.into());
    }
    p
}

fn moved(src: &mut Source, preset: Profile) -> Profile {
    let mut p = preset.clone();
    let carrier = |src: &mut Source, own: Carrier| match src.below(4) {
        0 => own,
        1 => Carrier::Linear,
        2 => Carrier::Gc,
        _ => Carrier::Host,
    };
    p.vec = carrier(src, p.vec);
    p.array = carrier(src, p.array);
    p.handles = carrier(src, p.handles);
    p.str = match src.below(6) {
        0 => p.str,
        1 => StrCarrier::Linear(Encoding::Utf8),
        2 => StrCarrier::Linear(Encoding::Wtf16),
        3 => StrCarrier::Gc(Encoding::Utf8),
        4 => StrCarrier::Gc(Encoding::Wtf16),
        _ => StrCarrier::Host,
    };
    p.memory = match src.below(4) {
        0 => p.memory,
        1 => None,
        2 => Some(MemoryWidth::M32),
        _ => Some(MemoryWidth::M64),
    };
    if src.flip() {
        p.eh = Eh::Legacy;
    }
    p.validation = match src.below(3) {
        0 => Validation::On,
        1 => Validation::Untrusted,
        _ => Validation::Off,
    };
    if src.flip() {
        p.box_none = BoxNone::Unit;
    }
    p.termination_flag = src.flip();
    p.finalizers ^= src.flip();
    if src.flip() {
        p.results = Results::Single;
    }
    p.throws = match src.below(3) {
        0 => p.throws,
        1 => Throws::Js,
        _ => Throws::Status,
    };
    // A status wrapper catches with `try_table`.
    if p.throws == Throws::Status {
        p.eh = Eh::Modern;
    }
    p.jspi = src.flip();
    // Index needs every category linear, which few moves keep, so it
    // makes them linear (the Go target's, with `throws = status`).
    if src.flip() {
        let mut q = p.clone();
        q.refs = Refs::Index;
        q.vec = Carrier::Linear;
        q.array = Carrier::Linear;
        q.handles = Carrier::Linear;
        if !matches!(q.str, StrCarrier::Linear(_)) {
            q.str = StrCarrier::Linear(Encoding::Utf8);
        }
        q.memory = q.memory.or(Some(MemoryWidth::M32));
        if q.check().is_ok() {
            p = q;
        }
    }
    match p.check() {
        Ok(()) => p,
        Err(_) => preset,
    }
}
