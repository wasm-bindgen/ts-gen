#![cfg(target_arch = "wasm32")]

use wasm_bindgen::JsValue;

use ts_gen_integration_tests::global_scope::{
    f, fx, xf, Cx, Fx, OnlyA, Proc, Sx, Vx, Win, Xc, Xf, Xs, Xv,
};

// The globals have no backing JavaScript, so this is compile-only coverage
// that an interface two input files declare is one type with the members
// of both, that an interface and a constructor `var` in different files
// are one class with the statics every file declares, and that a function
// doesn't take an interface's name.
#[allow(dead_code)]
fn global_scope_compiles(win: &Win, only_a: &OnlyA, process: &Proc) {
    win.a().unwrap();
    win.b().unwrap();
    let _: fn(&Win, &OnlyA) -> Result<(), JsValue> = f;
    let _: f64 = only_a.x();
    let _: f64 = process.pid();
}

#[allow(dead_code)]
fn constructor_vars_merge_across_files() -> Result<(), JsValue> {
    Xv::new()?.inst()?;
    Xv::stat()?;
    Vx::new()?.inst()?;
    Vx::stat()?;
    Xc::new()?.inst()?;
    Xc::stat()?;
    Cx::new()?.inst()?;
    Cx::stat()?;
    Xs::new()?.inst()?;
    Xs::new_with_n(1.0)?.inst()?;
    Xs::added()?;
    Sx::new()?.inst()?;
    Sx::added()?;
    let _: f64 = xf()?.a();
    let _: f64 = fx()?.a();
    let _: fn() -> Result<Xf, JsValue> = xf;
    let _: fn() -> Result<Fx, JsValue> = fx;
    Ok(())
}
