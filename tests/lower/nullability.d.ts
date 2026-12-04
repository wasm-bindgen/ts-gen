//! @ts-gen --lib-name nullability

// Nullability: `T | null` is `T!`, and
// `T | null | undefined` one absence, `T?`, read or written. The
// `nullability-strict` fixture keeps three states.
// `@tw-nullish` collapses a member to plain `T?`.

interface Init {
  signal?: Signal | null;
  /** @tw-nullish */
  body?: string | null;
}
declare class Signal {}
declare class Res {
  readonly body: string | null;
  /** @tw-nullish */
  readonly text: string | null;
  get(name: string | null): string | null;
  /** @tw-nullish */
  find(name: string | null): string | null;
}
// `null` at any depth keeps `T!`, a future parameter's value too.
declare function nested(
  xs: Promise<string | null>,
  ys: Array<string | null>,
  r: Record<string, string | null>,
  cb: (x: string | null) => string | null,
): Promise<string | null>;
// A future's value with both reads as one absence, the `T?` it is.
declare function later(): Promise<string | null | undefined>;
// An omittable parameter's omission is its `undefined`, so a trailing
// `x?: T | null` or `T | null | undefined` lowers like `T | undefined`,
// keeping only `T!` under `--strict-nullable`.
declare function greet(name?: string | null): void;
declare function both(x: string | null | undefined): void;
declare function optional(x: string | undefined): void;
declare function lead(x: string | null | undefined, y: number): void;
declare function leadOpt(x?: string | null, y?: number): void;
// `any` and `unknown` are `Any`, which holds `null` and `undefined`, so a
// union with either adds nothing. An optional member's `?` is its own.
interface Bag {
  value: any;
  nullable: unknown | null;
  missing?: any;
}
declare function take(a: any, b: any | undefined, c?: unknown): void;
declare function leadAny(a?: any, b?: number): void;
declare function listen(cb: (x?: string | null, y?: any) => void): void;
// A setter isn't called for `undefined`, so a property is set as an
// omittable parameter of its type is passed: only a required
// `x: T | null` writes `null`.
type MaybeSignal = Signal | null;
type Maybe<T> = T | null;
interface Props {
  opt?: Signal;
  optNull?: Signal | null;
  optUndef?: Signal | undefined;
  optBoth?: Signal | null | undefined;
  reqNull: Signal | null;
  reqUndef: Signal | undefined;
  reqBoth: Signal | null | undefined;
  aliased?: MaybeSignal;
  generic?: Maybe<Signal>;
}
