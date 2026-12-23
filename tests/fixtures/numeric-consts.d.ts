//! @ts-gen --lib-name numeric-consts --export numeric-consts
// A numeric literal declared readonly on a static side is a value known
// when bindings are generated: a constant of the IR, with no import behind
// it. Checked against what JS reads in the integration tests.

// `static readonly` on a class. The type is `f64` unless a width is stated.
export declare class Shape {
  /** How many sides a shape has. */
  static readonly SIDES: 4;
  /** @tw-abi u16 */
  static readonly KIND: 7;
  /** @tw-abi i8 */
  static readonly BELOW: -1;
  static readonly HALF: 0.5;
  static readonly LARGE: 4294967296;
  static readonly MASK: 0x8000;

  // Writable, a union of literals, a string and a boolean: properties.
  static count: 3;
  static readonly EITHER: 1 | 2;
  static readonly LABEL: "shape";
  static readonly CLOSED: true;

  // On instances only: an accessor, which computes its value.
  readonly dimensions: 2;

  // The same name on both sides with another value: the static side is the
  // constant, and the instance keeps its accessor.
  static readonly ORDER: 1;
  readonly ORDER: 2;

  constructor();
}

// An interface and the `declare var` of its constructor: the static side is
// the variable's, and an instance declaration of the same name and value
// folds into the constant.
export interface Node {
  readonly nodeType: number;
  readonly ELEMENT_NODE: 1;
  readonly TEXT_NODE: 3;
}
export declare var Node: {
  prototype: Node;
  new (nodeType: number): Node;
  /** @tw-abi u16 */
  readonly ELEMENT_NODE: 1;
  /** @tw-abi u16 */
  readonly TEXT_NODE: 3;
};

// The static side of a class, and the instance side of an interface it
// implements: the class's member of the property, beside its constant.
export interface Base {
  readonly DEPTH: 256;
}
export interface Context extends Base {}
export declare var Context: {
  prototype: Context;
  new (): Context;
  readonly DEPTH: 256;
};

// An object of readonly numeric literals, with no interface of its name: its
// properties are the constants of a namespace.
export declare var Filter: {
  readonly ACCEPT: 1;
  readonly REJECT: 2;
  /** @tw-abi u32 */
  readonly SHOW_ALL: 0xffffffff;
};

// The same beside a type of its name: the namespace sits beside the type.
export type NodeFilter = "accept" | "reject";
export declare var NodeFilter: {
  readonly FILTER_ACCEPT: 1;
  readonly FILTER_REJECT: 2;
};

// A `const` of a namespace, and of the module.
export declare namespace BufferUsage {
  const MAP_READ: 1;
  /** @tw-abi u32 */
  const MAP_WRITE: 2;
  let cursor: 5;
}
export declare const VERSION: 3;

// An object of constants that a `typeof` names is read as a value, so it
// stays one, its properties accessors: the enum-object idiom, whose type
// queries its value.
export declare const Level: {
  readonly DEBUG: 0;
  readonly INFO: 1;
};
export type Level = typeof Level[keyof typeof Level];

// A constant declared twice is one constant, of the width either
// declaration states.
export declare namespace Limits {
  const MAX: 255;
}
export declare namespace Limits {
  /** @tw-abi u8 */
  const MAX: 255;
  const MIN: 0;
}

// A constant is named by its words in upper case, as web-sys names one: a
// name written so is itself, and two that case alike are numbered.
export declare class Casing {
  static readonly maxValue: 255;
  static readonly MAX_VALUE: 256;
  static readonly "2D": 2;
  static readonly TEXTURE_2D: 0x0de1;
  static readonly FLOAT_MAT2x3: 0x8b65;
  static readonly innerHTML: 1;
}

// A dictionary's factory takes its fields as parameters, and one spelled
// as a constant in scope would be read as the constant: it is respelled.
export declare namespace Packets {
  const _1: 1;
  interface Tagged {
    _1: string;
  }
  function tag(packet: Tagged): string;
}

// What JS reads at `path`, from the module's exports.
export declare function read(path: string): number;
