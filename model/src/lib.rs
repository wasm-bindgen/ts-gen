//! `ts-gen-model`: the parse model of `ts-gen`.
//!
//! The declarations and types a `.d.ts` reads as ([`ir`]), the context
//! that owns them ([`context`]) and the scopes their names resolve in
//! ([`scope`]), with the naming and diagnostics they share ([`util`]).
//! `ts-gen` fills the model by parsing; nothing here parses.

mod builtins;
pub mod context;
pub mod external_map;
pub mod ir;
pub mod scope;
pub mod util;
