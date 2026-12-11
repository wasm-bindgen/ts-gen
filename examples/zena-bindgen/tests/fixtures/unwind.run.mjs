// Runs tests/fixtures/unwind.tw's exports, printing how each ends. An
// export that never settles prints `pending`.
import { readFile } from 'node:fs/promises';

const wasm = async (file, options) =>
  new WebAssembly.Module(await readFile(new URL(file, import.meta.url)), options);

globalThis.boom = () => {
  throw new SyntaxError('boom!');
};
globalThis.typed = () => {
  throw new TypeError('typed!');
};
globalThis.later = () => new Promise((resolve) => setTimeout(resolve, 1));
globalThis.mistyped = globalThis.mistypedAs = () =>
  new Promise((resolve) => setTimeout(resolve, 1, 'text'));
globalThis.maybe = globalThis.maybeAs = globalThis.maybeOf = (n) =>
  new Promise((resolve) => setTimeout(resolve, 1, n < 0 ? undefined : n === 0 ? 'text' : n));
globalThis.orNull = globalThis.orNullAs = globalThis.orNullOf = (n) =>
  new Promise((resolve) => setTimeout(resolve, 1, n < 0 ? undefined : n === 0 ? null : n));
globalThis.either = (n) =>
  new Promise((resolve) => setTimeout(resolve, 1, n < 0 ? 'text' : n === 0 ? true : n));
const buffer = (key) =>
  new Promise((resolve) =>
    setTimeout(
      resolve,
      1,
      key === 'missing' ? undefined : key === 'absent' ? null : new ArrayBuffer(2),
    ),
  );
globalThis.KV = { get: (key, type) => (type === 'arrayBuffer' ? buffer(key) : 'text') };
globalThis.bufferAs = buffer;
const named = (x) => (x === undefined ? 'undefined' : x === null ? 'null' : 'a value');
globalThis.settled = globalThis.settledOf = globalThis.settledAs = async (f) => named(await f);
globalThis.settledBy = globalThis.settledByOf = async (f) => named(await f());
globalThis.anyOf = globalThis.anyOrNull = (n) =>
  new Promise((resolve) => setTimeout(resolve, 1, n < 0 ? undefined : n === 0 ? null : 'text'));
globalThis.pick = (n) => (n < 0 ? undefined : n === 0 ? null : 'text');
globalThis.which = (x) => (x === undefined ? 'undefined' : x === null ? 'null' : x);

// What the loop throws, where no promise carries it.
process.on('uncaughtException', () => {});

const bridge = await import('./bridge.js');
bridge.instantiate(
  await wasm('./language.wasm', { builtins: ['js-string'], importedStringConstants: '_' }),
  await wasm('./bridge.wasm'),
  {
    env: { captureStackTrace: () => null, formatStackTrace: () => null },
    _: new Proxy({}, { get: (_, text) => text }),
  },
);

// An export still pending once the loop has nothing left to run stays so.
let idle;
process.on('beforeExit', () => idle('pending'));

for (const name of process.argv.slice(2)) {
  const pending = new Promise((resolve) => (idle = resolve));
  let end;
  try {
    end = await Promise.race([bridge[name](), pending]);
  } catch (e) {
    end = String(e);
  }
  console.log(`${name}: ${end}`);
}
process.exit(0);
