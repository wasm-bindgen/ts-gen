//! @ts-gen --lib-name module-arms --export module-arms --export module-arms/solids --export tests/fixtures/module-arms.d.ts

// An interface of a module told by a class: its own module's, another
// module's, a global the file declares and one of the standard library.
// Each is named in the test by the Rust type that imports it, from the
// module the test is written in. Exercised against real JS in the
// integration tests.

declare global {
  class Hazard {
    readonly code: number;
  }
}

export declare class Shape {
  readonly name: string;
}

export interface Square extends Shape {
  readonly kind: "square";
  readonly side: number;
}

// Shares `"square"` with `Square`, so the arm of `Square` ahead of it is
// told by its `side` too, in a test of the arm's own that names `Shape`.
export interface Polygon extends Shape {
  readonly kind: "square" | "triangle";
  readonly side: string;
}

export interface Denied extends Hazard {
  readonly reason: "denied";
}

export interface Aborted extends Error {
  readonly name: "AbortError";
}

export declare function draw(key: string): Square | Polygon;
export declare function fail(key: string): Denied | Hazard;
export declare function abort(key: string): Aborted | Error;

declare module "module-arms/solids" {
  export class Solid {
    readonly faces: number;
  }

  export interface Cube extends Solid {
    readonly kind: "cube";
  }

  export interface Tile extends Shape {
    readonly kind: "tile";
  }

  export interface Cracked extends Hazard {
    readonly reason: "cracked";
  }

  export interface Brick extends Solid {
    readonly kind: "brick";
    readonly weight: number;
  }

  export interface Block extends Solid {
    readonly kind: "brick" | "slab";
    readonly weight: string;
  }

  export function cast(key: string): Cube | Tile | Cracked | Solid;
  export function lay(key: string): Brick | Block;
}
