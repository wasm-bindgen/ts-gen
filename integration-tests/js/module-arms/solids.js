import { Shape } from "./index.js";

export class Solid {
  constructor(faces) {
    this.faces = faces;
  }
}

const solid = (faces, props) => Object.assign(new Solid(faces), props);

export function cast(key) {
  return key === "cube"
    ? solid(6, { kind: "cube" })
    : key === "tile"
      ? Object.assign(new Shape(key), { kind: "tile" })
      : key === "cracked"
        ? Object.assign(new globalThis.Hazard(3), { reason: "cracked" })
        : solid(4, {});
}

export function lay(key) {
  return key === "brick"
    ? solid(6, { kind: "brick", weight: 2 })
    : key === "heavy"
      ? solid(6, { kind: "brick", weight: "a lot" })
      : solid(6, { kind: "slab", weight: "more" });
}
