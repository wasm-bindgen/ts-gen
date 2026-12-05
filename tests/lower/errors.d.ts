//! @ts-gen --lib-name errors

// Errors and async: `@throws {X}` names an enum, shared by every
// use of the same classes, so a typed member is never bare `throws`; on a
// promise it's the rejection, `future<T, E>`. It extends `err` with an arm
// per class, a subclass first, unless it names `TypeError` or `RangeError`,
// which `err` folds together: then it has an arm per class and its own
// `@fallback Error`.
// `@throws {never}` on a promise is a future that never rejects, and
// several lines are one union, as each overload has its own. A result
// that only may be a promise isn't a future, so its `@throws` is the
// call's.
// A future-returning call taking a dictionary with an `AbortSignal`
// `signal` aborts through a fresh controller when the future is dropped,
// whose signal joins the one the caller passes.

declare class DOMException extends Error {
  constructor(message?: string, name?: string);
  readonly name: string;
}
declare class QuotaExceededError extends Error {}

interface Kv {
  /** @throws {DOMException} */
  get(key: string): string;
  /** @throws {DOMException | QuotaExceededError} */
  put(key: string, value: string): Promise<void>;
  /** @throws {TypeError} */
  list(): string[];
  /** @throws {DOMException} */
  readonly size: number;
  /** @throws {TypeError | RangeError} */
  check(key: string): void;
  /** @throws {Error | QuotaExceededError | DOMException} */
  grow(): void;
  /** @throws {Error} */
  close(): void;
  count(): number;
}
declare class StorageError extends DOMException {}
/** @throws {DOMException | StorageError} */
declare function open(): void;

interface Loader {
  /** @throws {never} */
  settles(): Promise<boolean>;
  /**
   * @throws {@link DOMException} on a full store
   * @throws {TypeError | RangeError}
   */
  several(): Promise<void>;
  /** @throws {never} */
  hangs(): Promise<never>;
  /** @throws {TypeError} */
  maybe(): Promise<boolean> | undefined;
}
declare class Session {
  /** @throws {never} */
  static open(): Promise<Session>;
}
/** @throws {TypeError} */
declare function connect(url: string): Promise<Session>;
/** @throws {never} */
declare function connect(url: string, retries: number): Promise<Session>;

declare class AbortSignal {
  static any(signals: AbortSignal[]): AbortSignal;
  readonly aborted: boolean;
}
declare class AbortController {
  constructor();
  readonly signal: AbortSignal;
  abort(reason?: any): void;
}
interface RequestInit {
  method?: string;
  signal?: AbortSignal | null;
}
declare function fetch(input: string, init?: RequestInit): Promise<string>;
