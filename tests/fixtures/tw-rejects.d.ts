// Fixture: `@tw-rejects {E}` names what the promise a callable returns
// rejects with, apart from what calling it throws. Rust has one error for
// the two, so each method binds as the `@throws` beside it does:
// `@tw-rejects {never}` as `@throws {never}`, `@tw-rejects {E}` as
// `@throws {E}`, and both tags as `@throws {A | B}`.

declare class Loader {
  /** @tw-rejects {never} */
  ready(): Promise<boolean>;
  /** @throws {never} */
  readyThrows(): Promise<boolean>;

  /** @tw-rejects {TypeError} when the load fails */
  load(url: string): Promise<string>;
  /** @throws {TypeError} when the load fails */
  loadThrows(url: string): Promise<string>;

  /**
   * @throws {RangeError} on a negative offset
   * @tw-rejects {TypeError} when the read fails
   */
  read(offset: number): Promise<string>;
  /** @throws {RangeError | TypeError} */
  readThrows(offset: number): Promise<string>;

  /**
   * Only the rejection is typed.
   * @throws {never}
   * @tw-rejects {TypeError}
   */
  fetch(url: string): Promise<string>;
  /**
   * Only the throw is typed.
   * @throws {RangeError}
   * @tw-rejects {never}
   */
  seek(offset: number): Promise<void>;

  /**
   * Not a promise: the tag is ignored.
   * @tw-rejects {TypeError}
   */
  size(): number;
}

/** @tw-rejects {never} */
declare function ready(): Promise<boolean>;
/** @tw-rejects {@link Failure} if the service is down */
declare function connect(url: string): Promise<Loader>;

declare class Failure extends Error {
  readonly code: number;
}
