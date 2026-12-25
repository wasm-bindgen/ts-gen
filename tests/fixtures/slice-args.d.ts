//! @ts-gen --lib-name slice-args --export slice-args

// Every `T[]` argument reaches JS as a plain `Array`. A slice of numbers
// needs `slice = "array"` for that, however the element is spelled (an alias,
// a literal union, a numeric enum); every other slice (strings, JS handles, a
// type parameter) is already an `Array` and takes no attribute.

export type Count = number;
export declare enum Level {
  Low = 1,
  High = 2,
}
export declare class Item {
  constructor(name: string);
  readonly name: string;
}

export declare function numbers(values: number[]): string;
export declare function counts(values: Count[]): string;
export declare function literals(values: (1 | 2)[]): string;
export declare function levels(values: Level[]): string;
export declare function strings(values: string[]): string;
export declare function flags(values: boolean[]): string;
export declare function bigints(values: bigint[]): string;
export declare function items(values: Item[]): string;
export declare function generic<T>(values: T[]): string;

// `TypedArray | number[]` (or `bigint[]` for the 64-bit arrays) is how
// wasm-bindgen declares a numeric slice argument, and how libraries accept
// either form. The slice of the typed array's element comes first and takes
// `slice = "copy"`, so JS receives a fresh typed array rather than a view of
// linear memory; the typed array keeps a handle overload. A
// `Uint8ClampedArray` slice is wrapped in `Clamped`, and beside a `Uint8Array`
// the slice is the `Uint8Array`'s.
export declare function bytes(values: Uint8Array | number[]): string;
export declare function words(values: BigInt64Array | bigint[]): string;
export declare function unsigned(values: BigUint64Array | bigint[]): string;
export declare function buffered(values: Uint8Array<ArrayBuffer> | number[]): string;
export declare function clamped(values: Uint8ClampedArray | number[]): string;
export declare function pixels(values: Uint8Array | Uint8ClampedArray | number[]): string;
export declare function floats(values?: number[] | Float64Array | null): string;
export declare function maybeBytes(values: Uint8Array | number[] | undefined): string;
export declare function maybeClamped(values: Uint8ClampedArray | number[] | undefined): string;

// Slice modes are per-argument, so a `number[]` beside a typed-array
// union doesn't turn the typed slice's copy into a plain `Array`.
export declare function mixed(nums: number[], bytes: Uint8Array | number[]): string;

// `Array<T>` / `ReadonlyArray<T>` are the same TS type as `T[]` and lower
// identically. `ArrayLike<T>` is the distinct TS type that keeps the JS
// array-handle form.
export declare function spelled(values: Array<string>): string;
export declare function spelled_readonly(values: ReadonlyArray<number>): string;
export declare function array_like(values: ArrayLike<string>): string;

// Per-monomorphization keeps a type-parameter element as a bare `T`, which
// wasm-bindgen lowers per instantiation: `T = f64` would be a `Float64Array`
// view. So a `T[]` argument takes `slice = "array"`, which reaches JS as a
// plain `Array` for numeric `T` and is a no-op for every other `T`.
export declare class Bag<T> {
  constructor();
  take(values: T[]): string;
}
export declare function mixedGeneric<T>(values: T[], weights: number[], data: Float64Array | number[]): string;

// `ArrayBuffer | ArrayBufferView` (`BufferSource`) is one `buffer`, however
// it's spelled and whatever else the union holds: either class is written
// as itself. `{@slice view}` adds the bytes as a view of linear memory.
export type BufferSource = ArrayBufferView | ArrayBuffer;
export declare function hash(data: BufferSource): string;
export declare function store(key: string, value: string | ArrayBuffer | ArrayBufferView): string;
export declare function echo(data: ArrayBuffer | ArrayBufferView): ArrayBuffer | ArrayBufferView;
/** @param data {@slice view} read before the call returns */
export declare function peek(data: BufferSource): string;
export declare function concat(parts: BufferSource[]): string;
// Whether the callee received bytes it owns, rather than a view of linear
// memory.
export declare function owned(data: BufferSource): boolean;
/** @param data {@slice view} read before the call returns */
export declare function ownedView(data: BufferSource): boolean;
// A typed array beside the buffer: one view, the `u8` slice's.
/** @param data {@slice view} read before the call returns */
export declare function peekBytes(data: ArrayBuffer | ArrayBufferView | Uint8Array): string;
// A buffer the callee writes into: the bytes as a `&mut [u8]` view.
/** @param data {@slice mut view} */
export declare function scramble(data: BufferSource): void;
// A buffer that can be `null`: the view is of the bytes, and never `null`.
/** @param data {@slice view} read before the call returns */
export declare function peekMaybe(data: BufferSource | null, label: string): string;
// An `ArrayBufferView` is lent as its bytes, whatever its elements.
/** @param data {@slice view} read before the call returns */
export declare function peekView(data: ArrayBufferView, offset?: number): string;
/** @param data {@slice mut view} */
export declare function scrambleView(data: ArrayBufferView | null): void;
// A buffer the callee reads by its elements is lent as those the hint
// states, a view each, and one view alone is the slice.
/** @param data {@slice view u16 f32} read before the call returns */
export declare function peekElements(data: BufferSource | null, label: string): string;
/** @param data {@slice mut view u16} */
export declare function doubleElements(data: ArrayBufferView): void;
// The view beside a second parameter of several types.
/** @param data {@slice view} read before the call returns */
export declare function peekAs(label: string | Item, data: BufferSource): string;

export declare function slab(kind: string): ArrayBuffer | ArrayBufferView;
export declare function maybeSlab(kind?: string): BufferSource | undefined;
export declare function slabLater(kind: string): Promise<BufferSource>;
export declare class Slab {
  constructor(kind: string);
  readonly data: BufferSource;
  bytes(): BufferSource;
  static of(kind: string): BufferSource;
}
export declare function decode(input?: BufferSource, label?: string): string;

// Statics named as a parameter or a local of the generated bytes helper:
// neither can shadow a static.
export declare const length: number;
export declare const view: number;
