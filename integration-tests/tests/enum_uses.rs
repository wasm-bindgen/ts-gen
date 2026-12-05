#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::enum_uses::*;

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that every use of the same literals reads the one enum.
#[allow(dead_code)]
fn each_use_reads_one_enum(reasoning: &Reasoning, pen: &Pen) {
    let _: Option<AutoOrConcise> = reasoning.generate_summary();
    let _: Option<AutoOrConcise> = reasoning.summary();
    reasoning.set_summary(AutoOrConcise::Auto);
    reasoning.set_generate_summary(AutoOrConcise::Concise);
    reasoning.retry(AutoOrConcise::Concise);
    let _: FastOrSlow = reasoning.swap(FastOrSlow::Fast);

    let _: FineOrBroad = Pen::tip();
    Pen::set_cap(FineOrBroad::Fine);
    let _: FineOrBroad = pen.ink();
}
