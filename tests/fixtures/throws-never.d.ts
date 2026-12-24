// Fixture: `@throws {never}` JSDoc → a plain binding.
//
// Sync callables annotated with `@throws {never}` drop the `catch`
// attribute and return a bare `T`. Promise-returning callables drop it
// too, and return a plain `Promise<T>`.
// Constructors catch by default; annotated `@throws {never}` they
// return the type bare.

declare class NeverThrows {
  /**
   * Always succeeds — a plain `String`.
   * @throws {never}
   */
  safeOp(x: number): string;

  /**
   * Promise, declared infallible — a plain `Promise<Loaded>`.
   * @throws {never}
   */
  loaded(): Promise<Loaded>;

  /**
   * Sync method without `@throws {never}` — catches as usual.
   */
  normalOp(x: number): string;

  /**
   * Sync with a typed throws — returns the typed error.
   * @throws {RangeError}
   */
  typedOp(x: number): string;

  /**
   * Constructor declared infallible — `new(name) -> NeverThrows`, no
   * `catch`.
   * @throws {never}
   */
  constructor(name: string);
}

interface Loaded {
  readonly ready: boolean;
}

/**
 * Free function with `@throws {never}` — a plain `f64`.
 * @throws {never}
 */
declare function pureCompute(x: number): number;

/**
 * Promise-returning free function with `@throws {never}` — no `catch`.
 * @throws {never}
 */
declare function infallibleFetch(url: string): Promise<string>;
