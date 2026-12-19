//! @ts-gen --ir dom/dom.tw --export RTCStatsReport

#![cfg(target_arch = "wasm32")]

use js_sys::Map;
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::webidl_maplike::RtcStatsReport;

// Node has no `RTCStatsReport`.
fn report() -> RtcStatsReport {
    js_sys::eval(
        "globalThis.RTCStatsReport ??= class extends Map {};
        new RTCStatsReport([['inbound', { packets: 3 }], ['outbound', { packets: 5 }]])",
    )
    .unwrap()
    .unchecked_into()
}

#[wasm_bindgen_test]
fn a_maplike_is_a_map() {
    let report = report();
    assert!(report.is_instance_of::<Map>());
    let map: &Map = &report;
    assert_eq!(map.size(), 2);
    assert!(map.has(&"inbound".into()));
    assert!(!map.has(&"missing".into()));
}

#[wasm_bindgen_test]
fn a_maplike_calls_back_for_each_entry() {
    let report = report();
    let mut keys = Vec::new();
    let map: &Map = &report;
    map.for_each(&mut |_, key| keys.push(key.as_string().unwrap()));
    assert_eq!(keys, ["inbound", "outbound"]);
}
