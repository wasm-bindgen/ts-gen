//! @ts-gen --lib-name slice-hints --export slice-hints

// A `{@slice view|array|copy}` JSDoc inline tag selects the wasm-bindgen
// slice mode for the parameter named by its enclosing `@param` (or for a
// property's setter value, when it appears in the property doc). `view`
// is never inferred: it is the author asserting the callee neither
// retains the buffer past the call nor re-enters wasm.

/**
 * Retains the received array for `first()` to read.
 * @param data {@slice view} consumed synchronously by the host
 */
export declare function keepView(data: Float64Array | number[]): void;

/** @param data {@slice copy} */
export declare function keepCopy(data: Float64Array | number[]): void;

/** Reads element 0 of the last retained array. */
export declare function first(): number;

/** @param values {@slice array} a plain `Array` instead of the typed copy */
export declare function entries(values: BigInt64Array | bigint[]): string;

/** @param values {@slice array} a plain `Array` instead of the typed copy */
export declare function bytes(values: Uint8Array | number[]): string;

// A `number[]` is a slice of numbers, a plain `Array` unless a hint makes
// it a typed array: a copy, or a view of the caller's.
/** @param values {@slice copy} */
export declare function listCopy(values: number[]): string;
/** @param values {@slice view} read before the call returns */
export declare function listView(values: number[]): string;

// A bare typed array's copy is the language's own; `view` adds the
// element slice — "Rust callers hold native bytes here" — beside the
// handle.
/** @param bytes {@slice copy} */
export declare function digest(bytes: Uint8Array): string;

// `Uint8Array<ArrayBuffer>` rejects a view of shared memory (WebIDL without
// `[AllowShared]`). An atomics build's wasm memory is shared, so there the
// `view` becomes a copy. The default `ArrayBufferLike` accepts either.
/** @param data {@slice view} */
export declare function keepUnsharedView(data: Uint8Array<ArrayBuffer>): void;

/** @param data {@slice view} */
export declare function keepSharedView(data: Uint8Array<ArrayBufferLike> | number[]): void;

// `{@slice mut view}` says the callee writes into the view too, so Rust lends
// `&mut [T]`. An atomics build has no form of an unshared one: a copy's
// writes would never reach the slice.
/** @param buf {@slice mut view} filled by the host */
export declare function fillView(buf: Uint8Array): void;
/** @param buf {@slice mut view} */
export declare function fillUnsharedView(buf: Uint8Array<ArrayBuffer>): void;

export interface Target {
  /** The write destination. {@slice view} */
  buffer?: Float64Array | number[];
}

export declare function describeTarget(target: Target): string;

// On a property the hint states how the constructor parameter that fills
// it takes a list, while its setter takes what its getter reads: a
// property is one field. A property keeps its value, so a `view` there
// reads as a copy.
export interface Weights {
  /** {@slice array} */
  values: Float64Array | number[];
  /** {@slice copy} */
  samples?: number[];
}

export declare function describeWeights(weights: Weights): string;
