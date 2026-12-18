// The global class the declarations name.
globalThis.Hazard = class Hazard {
  constructor(code) {
    this.code = code;
  }
};

export class Shape {
  constructor(name) {
    this.name = name;
  }
}

const shape = (name, props) => Object.assign(new Shape(name), props);

export function draw(key) {
  return key === "square"
    ? shape(key, { kind: "square", side: 2 })
    : key === "named"
      ? shape(key, { kind: "square", side: "two" })
      : shape(key, { kind: "triangle", side: "three" });
}

export function fail(key) {
  const hazard = new globalThis.Hazard(key.length);
  return key === "denied" ? Object.assign(hazard, { reason: "denied" }) : hazard;
}

export function abort(key) {
  const error = new Error(key);
  if (key === "abort") error.name = "AbortError";
  return error;
}
