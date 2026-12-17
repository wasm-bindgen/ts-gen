#![cfg(target_arch = "wasm32")]

use ts_gen_integration_tests::enum_uses::*;

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that each use of the same literals reads the enum named for it.
#[allow(dead_code)]
fn each_use_reads_its_enum(reasoning: &Reasoning, pen: &Pen) {
    let _: Option<reasoning::GenerateSummary> = reasoning.generate_summary();
    let _: Option<reasoning::Summary> = reasoning.summary();
    reasoning.set_summary(reasoning::Summary::Auto);
    reasoning.set_generate_summary(reasoning::GenerateSummary::Concise);
    reasoning.retry(reasoning::Summary::Concise);
    let _: reasoning::SwapResult = reasoning.swap(reasoning::Mode::Fast);

    let _: pen::Tip = Pen::tip();
    Pen::set_cap(pen::Cap::Fine);
    let _: pen::Ink = pen.ink();
}
