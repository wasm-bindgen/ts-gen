//! @ts-gen --annotate tests/fixtures/side/rejects.d.ts

// `@tw-rejects {E}` names what the promise a callable returns rejects
// with, apart from what calling it throws: beside it, `@throws` names
// what the call itself throws, and alone, a promise's `@throws` still
// names its rejections. `never`, from either tag, is a future that never
// rejects. A callable returning no promise ignores the tag.

declare class DOMException extends Error {}

interface Loader {
  plain(): Promise<boolean>;
  /** @throws {never} */
  settles(): Promise<boolean>;
  /** @throws {TypeError} */
  typed(): Promise<boolean>;
  /** @tw-rejects {never} */
  quiet(): Promise<boolean>;
  /** @tw-rejects {TypeError} when the load fails */
  rejects(): Promise<boolean>;
  /**
   * @throws {RangeError} on a bad offset
   * @tw-rejects {TypeError} when the load fails
   */
  both(offset: number): Promise<boolean>;
  /**
   * @throws {never}
   * @tw-rejects {TypeError}
   */
  onlyRejects(): Promise<boolean>;
  /**
   * @throws {RangeError}
   * @tw-rejects {never}
   */
  onlyThrows(): Promise<boolean>;
  /**
   * @tw-rejects {@link DOMException} on a full store
   * @tw-rejects {TypeError | RangeError}
   */
  several(): Promise<void>;
  /** @tw-rejects {never} */
  hangs(): Promise<never>;
  /** @tw-rejects {TypeError} */
  sync(): boolean;
  /** @tw-rejects {never} */
  maybe(): Promise<boolean> | undefined;
}

declare class Session {
  /** @tw-rejects {never} */
  static open(): Promise<Session>;
}

/** @tw-rejects {never} */
declare function ready(): Promise<boolean>;
/** @tw-rejects {TypeError} */
declare function connect(url: string): Promise<Session>;
/**
 * @throws {TypeError}
 * @tw-rejects {never}
 */
declare function connect(url: string, retries: number): Promise<Session>;

// The side file's tags, layered on by name.
interface Store {
  get(key: string): Promise<string>;
  /** Stores a value. */
  put(key: string, value: string): Promise<void>;
  /** @tw-rejects {never} */
  drop(key: string): Promise<void>;
}
declare function openStore(name: string): Promise<Store>;
