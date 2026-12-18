// The library's class, named as the standard library's is.
export class Map {
  constructor(zoom) {
    this.zoom = zoom;
  }
}

// A map of the library's, with the properties the globals are told by
// where the key asks for them.
export function chart(key) {
  const map = new Map(key.length);
  return key === "pinned"
    ? Object.assign(map, { kind: "pinned" })
    : key === "tagged"
      ? Object.assign(map, { kind: "tagged", at: 1 })
      : key === "labelled"
        ? Object.assign(map, { kind: "labelled", at: "two" })
        : map;
}

// The globals the declarations name, of the standard library's `Map`.
const entries = (props) => Object.assign(new globalThis.Map([["key", "value"]]), props);

globalThis.tagEntries = (key) => entries({ kind: "tagged", at: key.length });

globalThis.labelEntries = (key) =>
  key === "tagged"
    ? entries({ kind: "tagged", at: 1 })
    : key === "named"
      ? entries({ kind: "tagged", at: "one" })
      : entries({ kind: "labelled", at: "two" });
