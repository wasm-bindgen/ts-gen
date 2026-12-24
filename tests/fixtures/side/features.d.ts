// Side file for `features.d.ts`: a declaration alone names what its
// `@tw-feature` is on, and an interface a type of any kind.

/** @tw-feature tail */
interface Tail {
  /** @tw-feature flush */
  flush(): void;
  /** @tw-feature flush */
  filter(): void;
}

/** @tw-feature tail */
interface TailEvent {}

declare class Store {
  /** @tw-feature flush */
  static readonly MAX_VALUE: number;
}
