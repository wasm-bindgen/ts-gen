declare class Shape {
  static readonly SIDES: 4;
  /** @tw-abi u16 */
  static readonly KIND: 7;
}
declare namespace Usage {
  const MAP_READ: 1;
}
declare const VERSION: 3;
//! @added
interface Shape {
  area(): number;
}
declare namespace Usage {
  const MAP_WRITE: 2;
}
declare namespace Shape {
  const CORNERS: 4;
}
declare const REVISION: 0.5;
declare var Filter: {
  readonly ACCEPT: 1;
};
