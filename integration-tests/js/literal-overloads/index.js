const seen = (options) =>
  Object.keys(options)
    .sort()
    .map((k) => `${k}=${options[k]}`)
    .join(",");

export const store = () => ({
  async read(key, options) {
    if (options === undefined) return key;
    const text = `${key}:${seen(options)}`;
    return options.type === "arrayBuffer" ? new TextEncoder().encode(text).buffer : text;
  },
  tail: seen,
  open: seen,
  getReader: (options) => (options === undefined ? "default" : seen(options).length),
  lock: seen,
});

const args = (...values) => values.map(String).join(",");

export const lone = () => ({
  open: args,
  seek: args,
  both: args,
  load: async (...values) => args(...values),
  spread: args,
  close: args,
  get: (name) => (name === "a" ? 1 : `get:${name}`),
  find: (name) => (name === "b" ? 2 : `find:${name}`),
  reset: args,
  act: args,
  put: args,
  write: (data) => (typeof data === "string" ? data : `bytes:${data.byteLength}`),
  read: (kind) => new TextEncoder().encode(kind),
});

export class LoneClass {
  constructor(kind) {
    this.kind = kind;
  }
  static make(kind) {
    return new LoneClass(`made:${kind}`);
  }
}

export const loneFree = args;
