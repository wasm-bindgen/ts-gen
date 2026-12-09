//! @ts-gen --export place --export elsewhere --export tests/fixtures/default-arg-places.d.ts

// A type argument is its parameter's default when it names what the default
// names, each read from its own place: the argument where it is written, the
// default where its type is declared. `D` in `NS` is `NS.D`, so `NS.G<D>`
// written outside `NS` is another instantiation and keeps its argument, while
// `NS.G<NS.D>` is the bare `G`.

declare class D {
  g: number;
}

declare namespace NS {
  class D {
    n: number;
  }
  type Alias = D;
  interface G<T = D> {
    v: T;
  }
  // The arguments inside a default are read where it is declared too.
  interface H<T = G<D>> {
    h: T;
  }
  interface List<T = D[]> {
    items: T;
  }
  interface Aliased<T = Alias> {
    a: T;
  }
  interface Maybe<T = D | null> {
    m: T;
  }
  function inside(
    g: G<D>,
    h: H<G<D>>,
    list: List<D[]>,
    aliased: Aliased<D>,
    maybe: Maybe<D | null>,
  ): void;
}

declare function bare(
  g: NS.G,
  h: NS.H,
  list: NS.List,
  aliased: NS.Aliased,
  maybe: NS.Maybe,
): void;
declare function named(
  g: NS.G<NS.D>,
  h: NS.H<NS.G<NS.D>>,
  list: NS.List<NS.D[]>,
  aliased: NS.Aliased<NS.Alias>,
  maybe: NS.Maybe<NS.D | null>,
): void;
declare function outside(
  g: NS.G<D>,
  h: NS.H<NS.G<D>>,
  list: NS.List<D[]>,
  aliased: NS.Aliased<D>,
  maybe: NS.Maybe<D | null>,
): void;
// A type parameter of the use is no declaration.
declare function passed<D>(g: NS.G<D>): void;

declare class Holder {
  outside: NS.G<D>;
  named: NS.G<NS.D>;
  take(g: NS.G<D>): NS.G<D>;
  keep(g: NS.G<NS.D>): NS.G<NS.D>;
}
type Outside = NS.G<D>;
type Named = NS.G<NS.D>;
declare const outsideValue: NS.G<D>;
declare const namedValue: NS.G<NS.D>;

declare namespace Other {
  class D {
    o: number;
  }
  function own(g: NS.G<D>): void;
  function named(g: NS.G<NS.D>): void;
}

// A default naming an earlier parameter is that parameter's argument.
interface Pair<A = string, B = A> {
  a: A;
  b: B;
}
declare function pair(): Pair;
declare function strings(pair: Pair<string, string>): void;
declare function numbers(pair: Pair<number>): void;
declare function mixed(pair: Pair<string, number>): void;
declare function generic<A>(pair: Pair<string, A>): void;

// The erased reading of a keyed member names the values of its map by
// absolute paths, where the default is written by a relative one.
declare class Source {
  s: number;
}
declare class Signal {
  kind: string;
}
declare class Progress<T extends Source = Source> extends Signal {
  readonly source: T;
}
declare class Done extends Signal {
  ok: boolean;
}
interface SignalMap {
  progress: Progress;
  done: Done;
  other: Signal;
}
declare class Emitter {
  on<K extends keyof SignalMap>(kind: K, listener: (signal: SignalMap[K]) => any): void;
}

declare module "place" {
  export class D {
    p: number;
  }
  export interface G<T = D> {
    v: T;
  }
  export function inside(g: G<D>): void;
}

declare module "elsewhere" {
  import { G, D as PlaceD } from "place";
  export class D {
    o: number;
  }
  export function own(g: G<D>): void;
  export function named(g: G<PlaceD>): void;
}
