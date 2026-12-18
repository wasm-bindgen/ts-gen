//! @ts-gen --lib-name std-class-names --export std-class-names --export tests/fixtures/std-class-names.d.ts

// A library's class named like one of the standard library's, beside
// global interfaces told by the standard library's class of that name.
// The library's type is re-exported under the name where the globals'
// tests are written, so they name the standard library's by its full
// path. Exercised against real JS in the integration tests.

declare module "std-class-names" {
  export class Map {
    readonly zoom: number;
  }

  export interface Pinned extends Map {
    readonly kind: "pinned";
  }

  export function chart(key: string): Pinned | Map;
}

interface Tagged extends Map<string, string> {
  readonly kind: "tagged";
  readonly at: number;
}

// Shares `"tagged"` with `Tagged`, so the arm of `Tagged` ahead of it is
// told by its `at` too, in a test of the arm's own.
interface Labelled extends Map<string, string> {
  readonly kind: "tagged" | "labelled";
  readonly at: string;
}

declare function tagEntries(key: string): Tagged;
declare function labelEntries(key: string): Tagged | Labelled;
