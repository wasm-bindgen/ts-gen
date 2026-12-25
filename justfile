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

# Re-bless all snapshots: dom/dom.tw, workers/workers.tw and the IRs of the fixtures, then what each generator makes of them
test-overwrite:
    RUST_BACKTRACE=1 BLESS=1 cargo +stable test -p ts-gen --test dom
    RUST_BACKTRACE=1 BLESS=1 cargo +stable test -p ts-gen --test workers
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

# Generate Rust from workers/workers.tw, @cloudflare/workers-types, and from dom/dom.tw, TypeScript's lib.dom, each under the arguments that head it, and check that it compiles against both js-sys APIs (requires wasm32-unknown-unknown). workers-types is headed by --experimental-generic-mono, and `workers_types_default` leaves it out. The workers-types it is lowered from is the one npm pins with workers/workers-types.patch applied, or the recipe fails. `workers_types_features`, which the default leaves out, gates workers-types on its features and checks it with none, with each alone and with all. CI runs one corpus against one API per job.
test-corpus names="workers_types workers_types_default dom" apis="stable unstable":
    #!/usr/bin/env bash
    set -euo pipefail
    cd {{justfile_directory()}}
    modules=integration-tests/node_modules
    out=target/corpus
    rm -rf $out && mkdir -p $out
    # npm is read for workers-types alone: the workers-types
    # `workers/workers.tw` is lowered from is upstream's, as npm pins it,
    # with the patch beside it applied.
    if [[ "{{names}}" == *workers_types* ]]; then
        npm install --prefix integration-tests
        vendored=workers/workers-types-5.20261030.1/index.d.ts
        patch --forward --fuzz=0 --silent --output=$out/workers-types.d.ts \
            $modules/@cloudflare/workers-types/index.d.ts workers/workers-types.patch \
            || { echo "workers/workers-types.patch doesn't apply to the workers-types npm pins"; exit 1; }
        cmp -s $out/workers-types.d.ts $vendored \
            || { echo "$vendored isn't the workers-types npm pins with workers/workers-types.patch applied"; exit 1; }
    fi
    # Optimized: the generator takes minutes on files this size otherwise.
    cargo +stable build --release -p ts-gen-wasm-bindgen
    generate() {
        mkdir $out/$2
        target/release/ts-gen-wasm-bindgen \
            --input "$1" --output "$out/$2/$2.rs" "${@:3}" 2> "$out/$2.log" || { tail -n 20 "$out/$2.log"; return 1; }
    }
    # The arguments that head an IR, of which `assets:*` is no glob.
    set -f
    heading() { sed -n '1s|^// ts-gen-wasm-bindgen||p' $1; }
    runs=
    for name in {{names}}; do
        case $name in
            # The IR `tests/workers.rs` holds to workers-types, under the
            # arguments that head it: its generics are mono.
            workers_types) generate workers/workers.tw $name $(heading workers/workers.tw) & ;;
            workers_types_default) generate workers/workers.tw $name $(heading workers/workers.tw | sed 's/ --experimental-generic-mono//') & ;;
            workers_types_features) generate workers/workers.tw $name $(heading workers/workers.tw) --cargo-features $out/$name/$name.toml & ;;
            # The IR `tests/dom.rs` holds to lib.dom, under the arguments that
            # head it, left out of mono: its bindings there don't compile yet.
            dom) generate dom/dom.tw $name $(heading dom/dom.tw) & ;;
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
            check() {
                RUSTFLAGS="$flags $2" CARGO_INCREMENTAL=0 TS_GEN_CORPUS=$PWD/$out/$name TS_GEN_CORPUS_FEATURES=$1 \
                    cargo +stable check -p ts-gen-integration-tests --lib --target wasm32-unknown-unknown \
                    || { echo "$name doesn't compile with the features '$1'"; exit 1; }
            }
            case $name in
                # A gate an item lacks is an error with some feature alone,
                # and a private item no binding is left to call a warning.
                *_features)
                    features=$(sed -n 's/^"\{0,1\}\([^" ]*\)"\{0,1\} = .*/\1/p' $out/$name/$name.toml)
                    check "" "-D warnings"
                    for feature in $features; do check $feature "-D warnings"; done
                    check "$(echo $features | tr ' ' ,)" "-D warnings" ;;
                *) check "" "" ;;
            esac
        done
    done
