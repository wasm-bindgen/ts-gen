//! @ts-gen --lib-name fallible --export fallible

// Fixture: a callable that throws is one catching `Result` form under its
// own name. `@throws {never}` keeps a binding infallible; `@throws {T}`
// types the error; constructors and async callables catch as any other.

/** Throws when `n` is negative. */
export declare function checkedSqrt(n: number): number;

/**
 * Pure arithmetic — a plain `f64` return.
 * @throws {never}
 */
export declare function double(n: number): number;

/** @throws {RangeError} when `n` is out of range */
export declare function clampIndex(n: number, len: number): number;

export declare function parseLater(s: string): Promise<number>;

export declare class Counter {
  constructor(start: number);
  /** Throws when the counter would overflow `max`. */
  increment(by?: number): number;
  readonly value: number;
  max: number;
}

export declare class Signal {
  /**
   * Constructor declared infallible — plain `Signal`, no `catch`.
   * @throws {never}
   */
  constructor();
}
