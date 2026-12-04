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

# Run the unit, snapshot and runtime tests (Node 26; TSGEN_SKIP_KOTLIN / TSGEN_SKIP_ZENA skip those toolchains)
test *ARGS="":
    RUST_BACKTRACE=1 cargo +stable test -p ts-gen -p ts-gen-model -p ts-gen-wasm-bindgen -p ts-gen-abi -p ts-gen-bridge -p zena-bindgen -p ts-gen-fuzz {{ARGS}}

# Fuzz the IR: every oracle, or those named, over a range of seeds (--list, --seeds A..B, --secs N, --seed N)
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

# Re-bless all snapshots
test-overwrite:
    RUST_BACKTRACE=1 BLESS=1 cargo +stable test -p ts-gen -p ts-gen-wasm-bindgen -p zena-bindgen

# Run wasm-bindgen integration tests (requires wasm32-unknown-unknown target + Node)
# package.json must live alongside the crate's Cargo.toml: wasm-bindgen-test-runner
# reads `<CARGO_MANIFEST_DIR>/package.json` to discover the npm dependencies that
# generated bindings reference via `#[wasm_bindgen(module = "...")]`.
test-integration *ARGS="":
    npm install --prefix integration-tests
    RUST_BACKTRACE=1 \
    NODE_PATH={{justfile_directory()}}/integration-tests/node_modules \
    CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
        cargo +stable test -p ts-gen-integration-tests --target wasm32-unknown-unknown {{ARGS}}
