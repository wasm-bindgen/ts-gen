//! @ts-gen --lib-name value-names
//! @ts-gen --provides tests/fixtures/side/value-names.d.ts

// TypeScript keeps types and values in separate namespaces, so one name
// can be both. In the IR a scope's name is a type or a value (IR.md §4):
// a value named as a type of its scope takes that name in lower camel
// case, numbered where it's taken, and keeps its JS name. A getter and
// setter of one value take one name. A value named as another scope's
// type keeps its name. A function the module provides is renamed as an
// imported value is, and a value named as a class it provides.

interface Cloudflare {
  readonly version: string;
}
declare const Cloudflare: Cloudflare;

interface URL {
  href: string;
}
declare var URL: URL;

interface Make {
  readonly made: boolean;
}
declare function Make(n: number): Make;

type Filter = ((n: number) => number) | { accept(n: number): number };
declare var Filter: { readonly SKIP: 1 };
declare function walk(filter: Filter): void;

interface Env {
  name: string;
}
declare const Env: Env;
declare const env: string;

declare namespace shapes {
  interface Thing {
    id: number;
  }
  const Thing: Thing;
  const Other: Thing;
}
declare const Thing: string;

declare module "remote" {
  export interface Item {
    id: number;
  }
  export const Item: Item;
}

interface Reply {
  readonly text: string;
}
declare const Tally: number;
