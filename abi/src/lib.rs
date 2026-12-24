//! The ts-gen IR and the `tw` bridge ABI, specified in `IR.md`.
//!
//! This crate is everything the producer, the bridge generator and the
//! language generators share, and nothing that depends on TypeScript:
//!
//! * [`ir`]: the model;
//! * [`text`]: the text format;
//! * [`resolve`]: what a type path names;
//! * [`key`]: canonical type spelling, member keys and import modules;
//! * [`instance`]: the test that a JS value is a class, interface or arm;
//! * [`protocol`]: the `tw` protocol names;
//! * [`mangle`]: those names and the keys as C identifiers;
//! * [`profile`]: the profile shared by the bridge and language generators.
//!
//! Built on these, each in its own module: [`validate`] (static checks),
//! [`layout`] (wire layouts), [`naming`] (conflict renaming), [`enums`]
//! (indices and orders) and [`union`] (arm variants), and [`json`], the lowered form for generators
//! not written in Rust.

pub mod enums;
pub mod instance;
pub mod ir;
pub mod json;
pub mod key;
pub mod keyed;
pub mod layout;
pub mod mangle;
pub mod naming;
pub mod profile;
pub mod protocol;
pub mod reach;
pub mod resolve;
pub mod surface;
pub mod text;
pub mod union;
pub mod validate;

/// `std.tw`, the JS standard library as a lib IR (IR.md §5), as text.
pub const STD_IR: &str = include_str!("../std.tw");
