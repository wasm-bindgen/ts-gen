#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::enum_uses::*;

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that each use of the same literals reads the enum named for it.
#[allow(dead_code)]
fn each_use_reads_its_enum(reasoning: &Reasoning, pen: &Pen) {
    let _: Option<ReasoningGenerateSummary> = reasoning.generate_summary();
    let _: Option<ReasoningSummary> = reasoning.summary();
    reasoning.set_summary(ReasoningSummary::Auto);
    reasoning.set_generate_summary(ReasoningGenerateSummary::Concise);
    reasoning.retry(ReasoningSummary::Concise).unwrap();
    let _: ReasoningSwapResult = reasoning.swap(ReasoningMode::Fast).unwrap();

    let _: PenTip = Pen::tip();
    Pen::set_cap(PenCap::Fine);
    let _: PenInk = pen.ink();
}
