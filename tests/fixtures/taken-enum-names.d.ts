//! @ts-gen --export other --export writer --export tests/fixtures/taken-enum-names.d.ts

// An enum of a name a declaration has, a module's too, is numbered past
// it, as any synthesised name is.
declare class Foo {
  a: number;
}
declare class Bar {
  b: string;
}
type Grade = 0 | 1 | 2 | "auto";
type Value = string | number | string[];
declare function write(v: Foo | Bar): void;
declare function read(): Foo | Bar;
declare function grade(): Exclude<Grade, "auto">;
declare function value(v: Exclude<Value, string[]>): void;
interface Held {
  grade: Exclude<Grade, "auto">;
  either: Foo | Bar;
}

// Another enum of its members, under a name of its own, isn't it.
type Either = Foo | Bar | string[];
declare function either(): Exclude<Either, string[]>;
interface Levels {
  level: 0 | 1 | 2;
}

declare module "other" {
  export interface FooOrBar {
    x: number;
  }
  export interface ExcludeGradeAuto {
    y: number;
  }
  export function get(): FooOrBar;
}

// So is a module's own of a name another enum has, which only writes it:
// its parameters and setters take each arm.
declare module "writer" {
  namespace Own {
    type Value = string | boolean | string[];
  }
  export class Foo {
    x: number;
  }
  export class Bar {
    y: string;
  }
  export function write(v: Foo | Bar): void;
  export function value(v: Exclude<Own.Value, string[]>): void;
  export class Keeper {
    constructor(v: Foo | Bar);
    set kept(v: Exclude<Own.Value, string[]>);
    keep(v: Foo | Bar): void;
  }
}
