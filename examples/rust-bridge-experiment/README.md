# rust-bridge-experiment

An experiment: Rust bindings for a ts-gen IR over the `tw` bridge, with
no wasm-bindgen. [`ts-gen-wasm-bindgen`](../../wasm-bindgen) is ts-gen's Rust
generator; this one checks that stable Rust can speak the bridge ABI
directly.

Each member is a raw Wasm import named by its key, wrapped in a safe
function:

```rust
pub fn label(&self) -> String {
    #[link(wasm_import_module = "tw:js/global")]
    unsafe extern "C" {
        #[link_name = "Point#get:label()"]
        fn __import(a0: i32) -> i32;
    }
    unsafe {
        let __st = __import(self.0.raw());
        let __r0 = rt::ret_i32();
        let __r1 = rt::ret_i32();
        rt::check(__st, "Point#get:label()");
        rt::string(__r0, __r1)
    }
}
```

Stable Rust can't hold an `externref`, catch a Wasm exception or return
several values, so the profile is fixed:

```text
all-linear, refs = index, results = single, throws = status
```

A reference is a slot of the bridge's table (`rt::Ref`, freed on drop), an
import leads its results with a status, and results past the first are
popped from the spill (IR.md §12, §13, §15).

```sh
ts-gen --input app.d.ts --ir -o app.tw
rust-bridge-experiment app.tw -o src/bindings.rs
cargo build --release --target wasm32-unknown-unknown
ts-gen --input app.tw --bridge app.wasm -o out \
  --profile "all-linear, refs = index, results = single, throws = status"
```

The output is one file, declared as a module (`mod bindings;`). It holds
its own runtime, `rt`, with the `tw:realloc` and `tw:free` exports, so a
module links one such file.

What it binds:

* imports: the IR's own top-level classes (constructors, accessors,
  methods, statics) and functions, a namespace's as a Rust module;
* types: scalars but `f16`, `str`, `Any` and those classes, each nullable
  as an `Option`;
* `throws`: `Result<T, rt::Error>`, with the arm the bridge mapped the
  error to and its message. Without `throws`, what a call throws is a
  panic;
* exports: a function, which calls the one of its name in the module that
  declares the bindings (`export namespace util { len(s: str): u32; }`
  calls `super::util::len`);
* constants: a `pub const` of the value, in the `impl` of its class or
  in the module of its namespace (`static const DIMENSIONS: u8 = 2;` is
  `Point::DIMENSIONS`). It has no import: the bridge has nothing for one.

Every other member is skipped, and reported on stderr: generics, enums
and their constants, sequences, callbacks, futures, exported classes, a
lib's classes and classes in a namespace or a `module` block.

`cargo test -p rust-bridge-experiment` snapshots the bindings of
`tests/fixtures/*.tw`, builds [tests/app](tests/app) over them for
`wasm32-unknown-unknown`, and runs it through the bridge in Node 26.
`TSGEN_SKIP_RUST` skips the run.
