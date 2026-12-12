declare class Kv {
  get(keys: string | string[]): void;
}
//! @added
interface Kv {
  list(prefixes: string | string[]): void;
}
