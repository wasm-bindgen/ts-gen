//! @ts-gen --lib-name grades --export grades --export other --export tests/fixtures/exclude-enum-modules.d.ts

// A module's enum of a name another enum has, over other members, has
// no path to be named by. It takes the name of an enum it is one with,
// and is numbered where there is none.
type Grade = 0 | 1 | 2 | "auto";
declare function grade(): Exclude<Grade, "auto">;
type Level = 0 | 1 | "top";
declare function level(): Exclude<Level, "top">;

declare module "grades" {
  namespace Scale {
    type Grade = 0 | 5 | 10 | "auto";
  }
  export function grade(): Exclude<Scale.Grade, "auto">;
  export namespace Inner {
    namespace Fine {
      type Grade = 0 | 7 | "auto";
    }
    function grade(): Exclude<Fine.Grade, "auto">;
    function outer(): Exclude<Scale.Grade, "auto">;
  }
  export interface ExcludeRateMax {
    x: number;
  }
  namespace Slow {
    type Rate = 0 | 3 | "max";
  }
  export function rate(): Exclude<Slow.Rate, "max">;
}

declare module "other" {
  namespace Scale {
    type Grade = 0 | 9 | "auto";
  }
  export function grade(): Exclude<Scale.Grade, "auto">;
  export function global(): Exclude<Grade, "auto">;

  // The root's union, read beside the module's own of its name, is the
  // root's enum whatever other names are taken, and the module's own is
  // numbered.
  namespace Tier {
    type Level = 0 | 3 | "top";
  }
  export function level(): Exclude<Tier.Level, "top">;
  export function rootLevel(): Exclude<Level, "top">;

  // A name numbered past a declaration in two modules is numbered on
  // from the name, not from the number.
  export interface ExcludeRateMax {
    y: number;
  }
  namespace Fast {
    type Rate = 0 | 4 | "max";
  }
  export function rate(): Exclude<Fast.Rate, "max">;
}
