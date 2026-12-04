// Runs tests/fixtures/null-args.tw's exports, printing what each returns
// or throws.
import { readFile } from 'node:fs/promises';

const wasm = async (file, options) =>
  new WebAssembly.Module(await readFile(new URL(file, import.meta.url)), options);

const named = (x) => (x === undefined ? 'undefined' : x === null ? 'null' : 'a value');
globalThis.A = class A {};
globalThis.Holder = class Holder {
  constructor(value) {
    this.value = value;
  }
  get() {
    return this.value;
  }
  set(value) {
    this.value = value;
  }
  get holds() {
    return named(this.value);
  }
};
globalThis.heldA = globalThis.heldOpt = (n) =>
  new Holder(n < 0 ? undefined : n === 0 ? null : new A());
globalThis.KV = {
  get: async (keys, type) =>
    new Map(keys.map((k) => [k, k === 'missing' ? undefined : k === 'absent' ? null : k])),
};
globalThis.valueAt = (map, key) => {
  const value = map.get(key);
  return typeof value === 'string' ? value : String(value);
};

globalThis.matched = { groups: { name: 'name', unmatched: undefined } };
globalThis.groupAt = (groups, key) => String(groups[key]);

const bridge = await import('./bridge.js');
bridge.instantiate(
  await wasm('./language.wasm', { builtins: ['js-string'], importedStringConstants: '_' }),
  await wasm('./bridge.wasm'),
  {
    env: { captureStackTrace: () => null, formatStackTrace: () => null },
    _: new Proxy({}, { get: (_, text) => text }),
  },
);

for (const name of process.argv.slice(2)) {
  let end;
  try {
    end = await bridge[name]();
  } catch (e) {
    end = String(e);
  }
  console.log(`${name}: ${end}`);
}
process.exit(0);
