//! @ts-gen --lib-name promise-builtins --export promise-builtins --export tests/fixtures/promise-builtins.d.ts
//! @ts-gen --export node:fs --export fs --export cloudflare:sockets --export bun:sqlite --export user-lib --export npm:lodash --export jsr:@std/path --export https://esm.sh/foo

// Fixture: under `--fallible` (the `mono` snapshot) an async callable's
// sync `_promise` form catches and returns its `Promise<T>`, which a
// synchronous throw rejects. That holds wherever the callable is bound
// (the `--lib-name` module, a `declare module` of any specifier, the
// global object) and whether or not it is declared `async`, which
// TypeScript rejects in an ambient context and ts-gen parses.
// `@throws` on an async callable types the rejection in both forms. The
// `promise` and `async` snapshots render the other `--promise-returns`
// modes.

/** The `--lib-name` module. */
export declare function load(url: string): Promise<string>;

/**
 * Typed: `Promise<Number, TypeError>`.
 * @throws {TypeError} on a malformed key
 */
export declare function count(key: string): Promise<number>;

/** Declared `async`. */
export declare async function size(key: string): Promise<number>;

export declare class Store {
  /** A method of the module's class. */
  get(key: string): Promise<string>;
  /** Declared `async`. */
  async put(key: string, value: string): Promise<void>;
  /** Declared `async`. */
  static async open(name: string): Promise<Store>;
}

declare global {
  /** A global function. */
  function sleep(ms: number): Promise<void>;

  class Cache {
    /** A global class's method. */
    match(url: string): Promise<string | undefined>;
    /**
     * `@throws` types the rejection: the `async fn` form is
     * `Result<(), TypeError>`, and the `_promise` form a
     * `Promise<Undefined, TypeError>`.
     * @throws {TypeError} on a non-GET request
     */
    put(url: string, body: string): Promise<void>;
    /** A global class's static. */
    static open(name: string): Promise<Cache>;
  }

  namespace scheduler {
    /** A function of a global namespace. */
    function wait(ms: number): Promise<void>;
  }
}

declare module "node:fs" {
  /** A `node:` module. */
  export function readFile(path: string): Promise<string>;
}

declare module "fs" {
  /** A bare Node module. */
  export function readFile(path: string): Promise<string>;
}

declare module "cloudflare:sockets" {
  export interface Socket {
    /** A `cloudflare:` module's method. */
    close(): Promise<void>;
  }
  /** A `cloudflare:` module. */
  export function connect(address: string): Promise<Socket>;
}

declare module "bun:sqlite" {
  /** Any other specifier with a `scheme:`. */
  export function open(path: string): Promise<number>;
}

declare module "user-lib" {
  /** A package. */
  export function fetchText(url: string): Promise<string>;
}

declare module "npm:lodash" {
  /** A package registry's scheme. */
  export function fetchText(url: string): Promise<string>;
}

declare module "jsr:@std/path" {
  /** A package registry's scheme. */
  export function fetchText(url: string): Promise<string>;
}

declare module "https://esm.sh/foo" {
  /** A URL. */
  export function fetchText(url: string): Promise<string>;
}
