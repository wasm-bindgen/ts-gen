#![cfg(target_arch = "wasm32")]

use js_sys::JsString;
use ts_gen_integration_tests::type_eval::scoped::PartialSettings;
use ts_gen_integration_tests::type_eval::{
    indexed, later_promise, listed, mapped, omitted, patch, ExtendedKeys, FlagsAOrB, Holder,
    HourOrMinuteOrSecondOrHoursOrMinutesOrSeconds, Indexed, Leads, LooseOptions, Mixed, Named,
    NotMinute, OmitOptionsFixed, OptionKey, PartialBox, PartialOptions, PatchOptions,
    PickOptionsNameOrSize, PluralSome, ReadonlyOptions, RequiredOptions, RoundToUnit, Rounding,
    Sized_, StrictOptions, Supplier, Unit,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that evaluated types take the shapes wasm-bindgen accepts:
// string enums for literal results and all-optional dictionaries with
// builders for object results, flattened members included.
#[allow(dead_code)]
fn evaluated_types_compile(
    rounding: &Rounding<JsString>,
    frozen: &ReadonlyOptions,
    required: &RequiredOptions,
    strict: &StrictOptions,
    holder: &Holder<JsString>,
    loose: &LooseOptions,
    flags: &FlagsAOrB,
    open: &wasm_bindgen::JsValue,
    leads: &Leads,
    supplier: &Supplier,
    held: &Indexed,
) {
    // Each use of a mapped alias takes its instantiation, a dictionary of
    // its own spelling whatever utility has the same members; a use that
    // can't evaluate still names the alias.
    mapped(loose, strict, flags, &PatchOptions::new()).unwrap();
    patch(open).unwrap();
    // One evaluated spelling is one type wherever it's written: a function
    // type written out takes its alias, and an array or a promise of the
    // shape holds the dictionary a parameter of it takes.
    leads.lead(supplier).unwrap();
    leads.lead_s(supplier).unwrap();
    let partials: Vec<PartialOptions> = listed().unwrap();
    let _: js_sys::Promise<PartialOptions> = later_promise();
    held.set_p(&partials);
    let _: Unit = indexed().unwrap();
    let _: f64 = required.size();
    let partial_box: PartialBox<JsString> = holder.partial();
    let _: Option<JsString> = partial_box.value();
    let _: Holder<JsString> = Holder::new(&PartialBox::builder_typed().label("l").build());
    let partial = PartialOptions::new();
    partial.set_name("n");
    partial.set_size(1.0);
    let _: Option<String> = partial.name();
    let _: Option<bool> = partial.fixed();
    let picked = PickOptionsNameOrSize::builder("n").size(2.0).build();
    omitted(&OmitOptionsFixed::builder("n").size(2.0).build()).unwrap();
    let _: String = picked.name();
    let _: Option<f64> = Sized_::builder().size(3.0).build().size();
    let named = Named::new("n", true);
    named.set_name("n");
    named.set_label("l");
    let _: bool = named.fixed();
    let _: String = Mixed::builder("n").size(4.0).build().name();
    let _: Option<f64> = PartialSettings::builder().depth(1.0).build().depth();
    let _: bool = frozen.fixed();
    let _: Option<HourOrMinuteOrSecondOrHoursOrMinutesOrSeconds> = rounding.smallest_unit();
    rounding.set_smallest_unit(HourOrMinuteOrSecondOrHoursOrMinutesOrSeconds::Hours);
    let _ = (
        RoundToUnit::Minute,
        NotMinute::Hour,
        ExtendedKeys::Extra,
        OptionKey::Fixed,
        PluralSome::Minutes,
    );
}
