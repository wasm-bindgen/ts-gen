# ts-gen-bridge

The `tw` bridge generator. Given a ts-gen IR, a profile and a compiled
language module, it writes the bridge that connects the module to JS:

* `bridge.js`: ESM glue that converts between JS values and the module's
  wire forms, validates arguments, dispatches overloads, maps errors, and
  pairs language handles with JS wrappers. It also exports the IR's exports
  as JS classes, functions and namespaces.
* `bridge.wasm`: a small Wasm module providing every import whose wire holds
  a GC reference, since JS can't read GC objects. It translates them to and
  from linear forms in its own scratch memory and table. When nothing needs
  it, it holds only that scratch space.

[IR.md](../IR.md) is the normative spec for the IR, the profiles, the wire
layouts and the `tw` protocol. This crate implements §11–§19 of it.

## CLI

The crate is a library; `ts-gen --bridge` is its command line.

```text
ts-gen --input <file.tw> --bridge <language.wasm> -o <dir> [--profile <profile>] [--with <lib.tw>...] [--wat] [--factory]
```

It reads the language module as `.wasm` or `.wat`, and writes
`bridge.js` and `bridge.wasm` to `<dir>` (plus `bridge.wat` with `--wat`).
The input can also be the `.d.ts` files, lowered on the way.
`<profile>` is a file holding the profile text, or the text itself
(`all-host, results = single, throws = js`). It defaults to `all-linear`.
The settings are IR.md §12's; `box-none = unit`, for example, keeps a box's
`null` and `undefined` apart.
`--with` supplies the lib IRs the IR's `with` names. `--factory` shapes
`bridge.js` as a factory (below).

The language module imports each IR member under its `tw` key. A Rust or
Zena module does so directly:

```sh
ts-gen --input worker.d.ts --ir -o worker.tw
# ... compile the language module against the IR's bindings ...
ts-gen --input worker.tw --bridge worker.wasm --profile all-gc -o out
```

A language that can't choose an import's `(module, name)` renames its
imports to their keys first. Kotlin/Wasm imports every `@JsFun` from
`js_code` under the function's qualified name, so its generator does this
itself ([examples/kotlin-bindgen/example](../examples/kotlin-bindgen/example)):

```sh
kotlin-bindgen link worker.wasm bindings/links.tsv -o out/worker.wasm
ts-gen --input worker.tw --bridge out/worker.wasm \
  --profile "all-host, results = single, throws = js" -o out
```

A language that can only name a C identifier, or only import from one
module, takes every name mangled (IR.md §19), with `mangle = <module>` in
the profile:

```sh
ts-gen --input worker.tw --bridge worker.wasm --profile "all-linear, mangle = env" -o out
```

Its module imports `("tw:future", "state")` as
`("env", "twi__tw_3afuture__state")` and exports `tw:realloc` as
`twx__tw_3arealloc`: each name's bytes, with `_` and two hex digits for
any that isn't a letter or digit. The generator takes each symbol from the
profile or the lowered JSON, the bridge reads them back, and its errors
name an import or export by the name the symbol stands for. A tool that
reads names off the module reads a symbol back the same way:

```js
const demangle = (s) => s.slice(5).split("__").map((p) => decodeURIComponent(p.replaceAll("_", "%")));
demangle("twi__tw_3ajs_2fglobal__KVNamespace_23put_28str_2cstr_29");
// ["tw:js/global", "KVNamespace#put(str,str)"]
```

An import of `env` that isn't under `twi__` is the embedder's, passed to
`instantiate` as `{ env: { ... } }`. An export the toolchain names is read
as written: the memory, `__stack_pointer`, a `tls` export, and one a
`rename` gives.

## Using the bridge

```js
import { instantiate, Counter, util } from "./out/bridge.js";

const instance = instantiate(
  await WebAssembly.compileStreaming(fetch("worker.wasm")),
  await WebAssembly.compileStreaming(fetch("bridge.wasm")),
  { /* the language module's other imports */ },
);
```

`instantiate(language, bridge, imports)` instantiates the bridge module and
then the language module, and returns the language instance. A glue module
holds one instance. The IR's exports are the glue module's named exports.
They're usable once `instantiate` has returned.

A host running several instances of the language module (a pool, say)
generates with `--factory`. `bridge.js` then exports only `createBridge()`,
which returns a new bridge each call, over its own state: an object holding
`instantiate`, the diagnostics and the IR's exports.

```js
import { createBridge } from "./out/bridge.js";

const b = createBridge();
b.instantiate(language, bridge, imports);
b.util.add(1, 2);
```

Diagnostics are exported for tests:

* `scratchUse()` returns the bridge scratch stack pointers, which are back at
  their base between calls.
* `spillEmpty()` is true when the `results = single` spill is empty.
* `tableLive()` counts the externref table's live slots (IR.md §14).

## JSPI and the shadow stack

Under `jspi = on` a call parked in `tw:future suspend` leaves its frames on
the language's shadow stack, where the next call would write over them. A
language that saves and restores its stack itself (wasm-bindgen) needs
nothing here. For one that can't, `stack = bridge` has the bridge do it:

```sh
wasm-ld ... --export=__stack_pointer
ts-gen --input worker.tw --bridge worker.wasm --profile "jspi = on, stack = bridge" -o out
```

The bridge moves a parked call's frames out of the memory and puts them
back where they were once it resumes (IR.md §16). The language exports its
stack pointer and its memory, and nothing more.

A runtime's per-thread statics (an arena's watermark, a scope list's head)
are shared the same way. Each one is exported by its address and given
with its size, and every call that can suspend then has its own:

```sh
wasm-ld ... --export=__stack_pointer --export=arena_watermark
ts-gen ... --profile "jspi = on, stack = bridge, tls.arena_watermark = 8"
```

## Runtime requirements

The glue targets the current Wasm platform: WasmGC, exception handling with
`exnref` (or the legacy instructions under `eh = legacy`), JS string
builtins (`wasm:js-string`), memory64 for 64-bit profiles, and
`FinalizationRegistry`, plus JSPI under `jspi = on`. Node 26 has all of
them, as does workerd.

## Testing

```sh
just test                              # everything, including the bridge
cargo test -p ts-gen-bridge            # the bridge only
CI=1 cargo test -p ts-gen-bridge       # fail, rather than skip, without Node 26
BLESS=1 cargo test -p ts-gen-bridge    # re-bless the snapshots
```

Each directory in `tests/fixtures/` holds the following:

* `ir.ts` (an IR);
* an optional `profile` (default `all-linear`);
* an optional `lib.ts`;
* the language module, as either:
  * a `lang.wat` written by hand over `tests/runtime.wat`, or
  * a generated pass-through module, which imports each member, exports a
    `call:<key>` forwarder for it, and adds the trampolines and exports
    that `protocol` lists;
* optional extra Node flags in `node`;
* a `test.mjs`.

Each fixture runs twice: as written, and as its mangled twin
(`mangled::<name>`), the same language module with its imports and exports
renamed as `mangle = env` has them, under the same `test.mjs`.

The generated `bridge.js` and `bridge.wat` are snapshotted in
`tests/snapshots/`. With Node 26 or later on `PATH` (or under `~/.nvm`), each
fixture's `test.mjs` runs against the built modules, with `harness.mjs` for
memory and leak checks.
