//! A profile (IR.md §12): a preset, or one with any of its settings moved.

use ts_gen_abi::profile::{
    BoxNone, Carrier, Eh, Encoding, MemoryWidth, Profile, Results, StrCarrier, Throws, Validation,
};

use crate::source::Source;

pub const PRESETS: [fn() -> Profile; 3] = [Profile::all_linear, Profile::all_gc, Profile::all_host];

pub fn profile(src: &mut Source) -> Profile {
    let preset = PRESETS[src.below(3)]();
    if !src.chance(96) {
        return preset;
    }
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
    p.strict_null = src.flip();
    if src.flip() {
        p.box_none = BoxNone::Unit;
    }
    p.termination_flag = src.flip();
    p.finalizers ^= src.flip();
    if src.flip() {
        p.results = Results::Single;
    }
    if src.flip() {
        p.throws = Throws::Js;
    }
    p.jspi = src.flip();
    match p.check() {
        Ok(()) => p,
        Err(_) => preset,
    }
}
