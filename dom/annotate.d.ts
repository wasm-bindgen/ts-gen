// ABI choices for dom.tw, layered onto TypeScript's lib.dom.d.ts by
// tests/lower.rs: what WebIDL states of a member and its TypeScript lost.
// An `unsigned long` is `u32`.

interface DOMTokenList {
  /** @tw-abi u32 */
  readonly length: number;
  /** @tw-abi index: u32 */
  item(index: number): string | null;
}

interface Storage {
  /** @tw-abi u32 */
  readonly length: number;
  /** @tw-abi index: u32 */
  key(index: number): string | null;
}
