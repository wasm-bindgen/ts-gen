default:
    @just --list

# Install wasm-bindgen-cli (test-integration's runner) at the wasm-bindgen commit Cargo.lock pins
install-wasm-bindgen-cli:
    cargo install wasm-bindgen-cli --locked \
        --git https://github.com/wasm-bindgen/wasm-bindgen \
        --rev "$(grep -m1 'source = "git+https://github.com/wasm-bindgen/wasm-bindgen' {{justfile_directory()}}/Cargo.lock | grep -o '#[0-9a-f]\{40\}' | tr -d '#')"

# Apply formatting
fmt:
    cargo +stable fmt --all

# Check formatting (CI uses this)
fmt-check:
    cargo +stable fmt --all -- --check

# Lint with clippy (excludes integration-tests; that crate only builds for wasm32)
clippy:
    cargo +stable clippy --no-deps --workspace --all-features --exclude ts-gen-integration-tests -- -D warnings

# Run the unit, snapshot and runtime tests (Node 26; TSGEN_SKIP_KOTLIN / TSGEN_SKIP_ZENA / TSGEN_SKIP_RUST skip those toolchains)
test *ARGS="":
    RUST_BACKTRACE=1 cargo +stable test -p ts-gen -p ts-gen-wasm-bindgen -p ts-gen-abi -p ts-gen-bridge -p zena-bindgen -p rust-bridge-experiment -p ts-gen-fuzz {{ARGS}}

# Fuzz the IR: every oracle, or those named, over a range of seeds (--list, --seeds A..B, --secs N, --seed N, --jobs N)
fuzz *ARGS="":
    cargo +stable run -q --profile fuzz -p ts-gen-fuzz -- {{ARGS}}

# Run the bridge microbenchmarks (Node 26; BENCH=<dir> filters) and print a ns/op table
bench:
    rm -f target/tmp/bench/results.jsonl
    cargo +stable test -q -p ts-gen-bridge --test bridge -- --ignored bench --nocapture
    python3 bridge/benches/table.py target/tmp/bench/results.jsonl

# Run the Kotlin example generator's tests: snapshots, Kotlin/Wasm compiles and runtime (requires a JDK + Node 26)
test-kotlin *ARGS="":
    RUST_BACKTRACE=1 cargo +stable test -p ts-gen --test kotlin {{ARGS}}

# Run the Zena example generator's tests; ZENA (a zena-cli) and ZENA_REPO_ROOT enable the compile checks (requires Node 26), WORKERD or a workerd on PATH the example's workerd tour
test-zena *ARGS="":
    RUST_BACKTRACE=1 cargo +stable test -p zena-bindgen {{ARGS}}

# Re-bless all snapshots: dom/dom.tw and the IRs of the fixtures, then what each generator makes of them
test-overwrite:
    RUST_BACKTRACE=1 BLESS=1 cargo +stable test -p ts-gen --test dom
    RUST_BACKTRACE=1 BLESS=1 cargo +stable test -p ts-gen --test lower
    RUST_BACKTRACE=1 BLESS=1 cargo +stable test -p ts-gen -p ts-gen-wasm-bindgen -p zena-bindgen -p rust-bridge-experiment

# Run wasm-bindgen integration tests (requires wasm32-unknown-unknown target + Node)
# package.json must live alongside the crate's Cargo.toml: wasm-bindgen-test-runner
# reads `<CARGO_MANIFEST_DIR>/package.json` to discover the npm dependencies that
# generated bindings reference via `#[wasm_bindgen(module = "...")]`.
test-integration *ARGS="":
    npm install --prefix integration-tests
    RUST_BACKTRACE=1 \
    NODE_PATH={{justfile_directory()}}/integration-tests/node_modules \
    CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
        cargo +stable test -p ts-gen-integration-tests --target wasm32-unknown-unknown --all-features {{ARGS}}

# Check that the gated bindings of the `features` fixture compile with no feature, with each alone, with each two and with all, and the `deprecated` fixture's without a warning (requires wasm32-unknown-unknown)
test-features:
    #!/usr/bin/env bash
    set -euo pipefail
    cd {{justfile_directory()}}
    snapshots=tests/snapshots
    out=target/features
    rm -rf $out && mkdir -p $out
    # The crate's features are the table the gates are written against.
    table=$snapshots/features/default.toml
    cmp $table $snapshots/features/mono.toml
    diff <(sed -n '/^\[features\]$/,/^$/p' integration-tests/Cargo.toml | sed '/^$/d') $table \
        || { echo "the [features] of integration-tests/Cargo.toml aren't $table"; exit 1; }
    for name in features deprecated; do
        for config in default mono; do
            cp $snapshots/$name/$config.rs $out/${name}_$config.rs
        done
    done
    features=$(sed -n 's/^\([^ []*\) = .*/\1/p' $table)
    # A gate missed anywhere is an error under some of them.
    check() {
        RUSTFLAGS="-D warnings" TS_GEN_CORPUS=$PWD/$out \
            cargo +stable check -q -p ts-gen-integration-tests --lib --target wasm32-unknown-unknown --features "$1" \
            || { echo "the bindings don't compile with --features '$1'"; exit 1; }
    }
    check ""
    for feature in $features; do check $feature; done
    for a in $features; do
        for b in $features; do
            if [[ $a < $b ]]; then check $a,$b; fi
        done
    done
    check "$(echo $features | tr ' ' ,)"

# Generate Rust from the declarations npm pins, workers-types (default and mono, with tests/fixtures/workers-types.patch applied) and from dom/dom.tw, TypeScript's lib.dom, and check that it compiles against both js-sys APIs (requires wasm32-unknown-unknown). CI runs one corpus against one API per job.
test-corpus names="workers_types workers_types_mono dom" apis="stable unstable":
    #!/usr/bin/env bash
    set -euo pipefail
    cd {{justfile_directory()}}
    modules=integration-tests/node_modules
    out=target/corpus
    rm -rf $out && mkdir -p $out
    # `ts-gen` lowers a `.d.ts`, so it is built and npm read for
    # workers-types alone: an IR is the generator's to read as it is.
    lowers=
    if [[ "{{names}}" == *workers_types* ]]; then
        lowers="-p ts-gen"
        npm install --prefix integration-tests
        # workers-types as the fixture carries it: upstream with the patch
        # beside the fixture applied. A patch that no longer applies fails here.
        workers=$out/workers-types.d.ts
        patch --forward --fuzz=0 --silent --output=$workers \
            $modules/@cloudflare/workers-types/index.d.ts tests/fixtures/workers-types.patch \
            || { echo "tests/fixtures/workers-types.patch doesn't apply to the workers-types npm pins"; exit 1; }
    fi
    # Optimized: the generator takes minutes on files this size otherwise.
    cargo +stable build --release -p ts-gen-wasm-bindgen $lowers
    bin=target/release
    generate() {
        mkdir $out/$3
        TS_GEN_WASM_BINDGEN=$bin/ts-gen-wasm-bindgen $bin/$1 \
            --input "$2" --output "$out/$3/$3.rs" "${@:4}" 2> "$out/$3.log" || { tail -n 20 "$out/$3.log"; return 1; }
    }
    runs=
    for name in {{names}}; do
        case $name in
            workers_types) generate ts-gen $workers $name & ;;
            workers_types_mono) generate ts-gen $workers $name -- --experimental-generic-mono & ;;
            # The IR `tests/dom.rs` holds to lib.dom, under the arguments that
            # head it, left out of mono: its bindings there don't compile yet.
            dom) generate ts-gen-wasm-bindgen dom/dom.tw $name $(sed -n '1s|^// ts-gen-wasm-bindgen||p' dom/dom.tw) & ;;
            *) echo "no corpus is named $name"; exit 1 ;;
        esac
        runs="$runs $!"
    done
    for run in $runs; do wait $run; done
    # The integration tests' crate, as the bindings in `TS_GEN_CORPUS` alone.
    # One file at a time and with no incremental cache to write: the three
    # as one crate take 14GB, and more time than they do apart.
    for api in {{apis}}; do
        case $api in
            stable) flags= ;;
            unstable) flags=--cfg=js_sys_unstable_apis ;;
            *) echo "no js-sys API is named $api"; exit 1 ;;
        esac
        for name in {{names}}; do
            RUSTFLAGS=$flags CARGO_INCREMENTAL=0 TS_GEN_CORPUS=$PWD/$out/$name \
                cargo +stable check -p ts-gen-integration-tests --lib --target wasm32-unknown-unknown
        done
    done
