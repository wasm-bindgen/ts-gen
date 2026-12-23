//! @ts-gen --lib-name numeric-consts

// Constants: a readonly numeric literal of a static side, a namespace or
// the top level is a value of the IR, of the width its tag states. One on
// instances alone is a getter of its literal's enum.

declare class Shape {
  static readonly SIDES: 4;
  /** @tw-abi u16 */
  static readonly KIND: 7;
  static readonly BELOW: -1;
  static readonly HALF: 0.5;
  readonly dimensions: 2;
}

declare namespace BufferUsage {
  const MAP_READ: 1;
}

declare const VERSION: 3;
