//! @ts-gen --lib-name typed-array-alias --export typed-array-alias

// An alias of a typed array and a list binds as the union written out
// does: the slice of the array's element, then the array. A parameter binds
// so wherever the alias stands (alone, beside `null` or other arms, inside
// another alias, under a `{@slice view}` hint), and so does a setter, whose
// dictionary keeps its `new` and `builder`. `Float16Array` has no slice, so
// its alias binds the array and the list.

export type Float32List = Float32Array | number[];
export type Label = Float32List | string;
export type Float16List = Float16Array | number[];

export declare function uniform(location: number, values: Float32List): void;
export declare function uniformMaybe(values: Float32List | null): void;
export declare function label(value: Label): void;
/** @param data {@slice view} copied by the callee */
export declare function write(data: Float32List): void;
export declare function current(): Float32List;
export declare function half(values: Float16List): void;

export interface Uniforms {
  weights: Float32List;
  bias?: Float32List | null;
}

export declare class Program {
  constructor(values: Float32List);
  set values(values: Float32List);
  get values(): Float32List;
}
