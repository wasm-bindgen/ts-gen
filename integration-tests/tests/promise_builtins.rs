//! @ts-gen --experimental-generic-mono --fallible

#![cfg(target_arch = "wasm32")]

use js_sys::{JsString, Number, Promise, TypeError, Undefined};
use ts_gen_integration_tests::promise_builtins::{
    bun, cloudflare, count, count_promise, fs, https, jsr, load_promise, node, npm, scheduler,
    size_promise, sleep_promise, user_lib, Cache, Store,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that under `--fallible` the `_promise` form of an async callable
// is its `Promise`, wherever the callable is bound.
#[allow(dead_code)]
async fn promise_builtins_compile(
    store: &Store,
    cache: &Cache,
    socket: &cloudflare::sockets::Socket,
) {
    // The `--lib-name` module and `declare module "user-lib"`.
    let _: Promise<JsString> = load_promise("u");
    let _: Promise<Number, TypeError> = count_promise("k");
    let _: Promise<JsString> = store.get_promise("k");
    let _: Promise<JsString> = user_lib::fetch_text_promise("u");

    // Package registries and URLs.
    let _: Promise<JsString> = npm::lodash::fetch_text_promise("u");
    let _: Promise<JsString> = jsr::std::path::fetch_text_promise("u");
    let _: Promise<JsString> = https::esmsh::foo::fetch_text_promise("u");

    // Declared `async`.
    let _: Promise<Number> = size_promise("k");
    let _: Promise<Undefined> = store.put_promise("k", "v");
    let _: Promise<Store> = Store::open_promise("s");

    // Globals.
    let _: Promise<Undefined> = sleep_promise(1.0);
    let _: Promise<Option<JsString>> = cache.match__promise("u");
    let _: Promise<Cache> = Cache::open_promise("c");
    let _: Promise<Undefined> = scheduler::wait_promise(1.0);

    // `@throws` types the rejection.
    let _: Promise<Undefined, TypeError> = cache.put_promise("u", "b");
    let _: Result<(), TypeError> = cache.put("u", "b").await;
    let _: Result<f64, TypeError> = count("k").await;

    // Host modules.
    let _: Promise<JsString> = node::fs::read_file_promise("p");
    let _: Promise<JsString> = fs::read_file_promise("p");
    let _: Promise<cloudflare::sockets::Socket> = cloudflare::sockets::connect_promise("a");
    let _: Promise<Undefined> = socket.close_promise();
    let _: Promise<Number> = bun::sqlite::open_promise("db");
}
