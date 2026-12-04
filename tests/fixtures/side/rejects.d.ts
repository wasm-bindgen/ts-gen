// Side file for `tests/lower/rejects.d.ts`: `@tw-rejects` is layered on
// by name, as `@throws` is, and each replaces only its own tag's reading.

interface Store {
  /** @tw-rejects {never} */
  get(key: string): Promise<string>;
  /**
   * @throws {TypeError} on a key that isn't a string
   * @tw-rejects {DOMException} when the store is full
   */
  put(key: string, value: string): Promise<void>;
  /** @throws {RangeError} */
  drop(key: string): Promise<void>;
}

/** @tw-rejects {DOMException} */
declare function openStore(name: string): Promise<Store>;
