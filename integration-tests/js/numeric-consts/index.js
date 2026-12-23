// Runtime for tests/fixtures/numeric-consts.d.ts: the values the fixture
// declares as literals, which the constants generated from it must equal.
export class Shape {
  static SIDES = 4;
  static KIND = 7;
  static BELOW = -1;
  static HALF = 0.5;
  static LARGE = 2 ** 32;
  static MASK = 0x8000;
  static count = 3;
  static EITHER = 1;
  static LABEL = "shape";
  static CLOSED = true;
  static ORDER = 1;
  dimensions = 2;
  ORDER = 2;
}

export class Node {
  static ELEMENT_NODE = 1;
  static TEXT_NODE = 3;
  ELEMENT_NODE = 1;
  TEXT_NODE = 3;
  constructor(nodeType) {
    this.nodeType = nodeType;
  }
}

export class Context {
  static DEPTH = 256;
  DEPTH = 256;
}

export const Filter = { ACCEPT: 1, REJECT: 2, SHOW_ALL: 0xffffffff };
export const NodeFilter = { FILTER_ACCEPT: 1, FILTER_REJECT: 2 };
export const BufferUsage = { MAP_READ: 1, MAP_WRITE: 2, cursor: 5 };
export const VERSION = 3;
export const Level = { DEBUG: 0, INFO: 1 };
export const Limits = { MAX: 255, MIN: 0 };

export class Casing {
  static maxValue = 255;
  static MAX_VALUE = 256;
  static "2D" = 2;
  static TEXTURE_2D = 0x0de1;
  static FLOAT_MAT2x3 = 0x8b65;
  static innerHTML = 1;
}

export const Packets = { _1: 1, tag: (packet) => packet._1 };

const exported = {
  Shape,
  Node,
  Context,
  Filter,
  NodeFilter,
  BufferUsage,
  VERSION,
  Level,
  Limits,
  Casing,
  Packets,
};

export const read = (path) => path.split(".").reduce((value, name) => value[name], exported);
