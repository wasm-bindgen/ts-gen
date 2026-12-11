//! @ts-gen --lib-name namespace-nested --export namespace-nested --export tests/fixtures/namespace-nested.d.ts

// A nested namespace binds its members to their full JS path, so
// `Outer.Inner.Kind` and `Other.Inner.Kind` stay apart even though both
// end in `Inner.Kind`.

declare global {
  namespace Outer {
    namespace Inner {
      class Thing {
        static make(): Thing;
      }
      function run(): void;
      const LIMIT: number;
      type Kind = "a" | "b";
      enum Level {
        One = 1,
      }
    }
  }

  namespace Other {
    namespace Inner {
      type Kind = "x" | "y";
    }
  }

  // A value is a member of its namespace by the names it is exported
  // under: JS has `Renamed.shown`, and no `Renamed.local`. One with an
  // `export` of its own has that name too, and one the block doesn't
  // export is no member. A nested namespace is reached by its exported
  // name as well, as the function merged with it is.
  namespace Renamed {
    function local(): string;
    const count: number;
    class Hidden {
      constructor();
      static make(): Hidden;
    }
    export function kept(): string;
    export const size: number;
    function unlisted(): void;
    namespace Inner {
      function run(): string;
    }
    function make(): string;
    namespace make {
      const limit: number;
    }
    export { local as shown, local as also, count as total, Hidden as Shown, kept as held, size as extent };
    export { Inner as Outer, make as create };
  }
}

// A dotted namespace is its namespaces, nested.
declare namespace Shop.Stock {
  interface Item {
    id: string;
  }
  function find(id: string): Item;
}
declare function restock(item: Shop.Stock.Item): void;
