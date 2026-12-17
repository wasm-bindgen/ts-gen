declare class Kv {
  get(keys: string | string[]): void;
}
//! @added
declare namespace Other {
  interface KvKeys {
    all: boolean;
  }
}
