//! @ts-gen --lib-name sequences

// Sequences: a written typed array is the class and its copy
// `T[]` (a `number[]` beside it is the same copy), a parameter's and a
// setter's also behind an alias of the two, which a read keeps as its enum;
// `arr<T>` and tuples are JS arrays; type arguments are boxes (`Arr`,
// `Tuple`, `Str`). A `{@slice view}` adds a `*T[]` view beside the copy,
// `{@slice mut view}` a `*mut T[]`, `@js(unshared)` over an `ArrayBuffer`.

declare function digest(data: Uint8Array): Uint8Array;
declare function fill(values: Float32Array | number[]): void;
declare function big(values: BigInt64Array): void;
declare function clamp(px: Uint8ClampedArray): void;
declare function pairs(): [string, number][];
declare function list(xs: Array<string>): ReadonlyArray<number>;
declare class Stream<T> {
  read(): T;
}
declare function bytes(): Stream<Uint8Array>;
declare function arrays(): Stream<string[]>;
declare function tuples(): Stream<[string, number]>;
/** @param buf {@slice mut view} filled with random bytes */
declare function random(buf: Uint8Array<ArrayBuffer>): void;
/** @param data {@slice view} copied by the callee */
declare function write(offset: number, data: Float32Array | number[]): void;

type Float32List = Float32Array | number[];
declare function uniform(location: number, values: Float32List): void;
declare function uniformMaybe(values: Float32List | null, offset?: number): void;
declare function label(value: Float32List | string): void;
declare function current(): Float32List;
interface Uniforms {
  weights: Float32List;
  bias?: Float32List;
}
