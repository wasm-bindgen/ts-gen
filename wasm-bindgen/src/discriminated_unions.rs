//! Codegen for [`ts_gen_model::ir::DiscriminatedUnionDecl`].
//!
//! A discriminated union is rendered as a dictionary interface is: a
//! single `pub type Foo;` with getter/setter bindings for every property
//! in the merged shape, plus an `impl Foo` block of `new_*` / `builder_*`
//! factories and a `FooBuilder` wrapper carrying the fluent setters of its
//! optional fields. The IR states the merged shape alone, so a field is
//! required where every branch requires it.

use proc_macro2::TokenStream;
use quote::quote;

use ts_gen_model::ir::{DiscriminatedUnionDecl, ModuleContext};
use ts_gen_model::scope::ScopeId;

use super::classes::{generate_dictionary_factory, generate_extern_block, ClassConfig};
use super::typemap::CodegenContext;

/// Generate the full `extern` block + factory impls for a
/// [`DiscriminatedUnionDecl`].
pub fn generate_discriminated_union(
    decl: &DiscriminatedUnionDecl,
    ctx: &ModuleContext,
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
) -> TokenStream {
    let config = ClassConfig::from_discriminated_union(decl, ctx, cgctx, scope);
    let extern_block = generate_extern_block(&config);

    let factory = generate_dictionary_factory(&config);

    quote! {
        #extern_block
        #factory
    }
}
