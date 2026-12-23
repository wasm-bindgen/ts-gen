// Runs tests/fixtures/constants.tw's `report`, printing each constant the
// app passes with the type JS is given it as.
import { readFile } from 'node:fs/promises';

const wasm = async (file, options) =>
  new WebAssembly.Module(await readFile(new URL(file, import.meta.url)), options);

const seen = (name, value) => console.log(`${name} ${typeof value} ${Object.is(value, -0) ? '-0' : value}`);
globalThis.seen = seen;
globalThis.seenSigned = seen;
globalThis.seenUnsigned = seen;

const bridge = await import('./bridge.js');
bridge.instantiate(
  await wasm('./language.wasm', { builtins: ['js-string'], importedStringConstants: '_' }),
  await wasm('./bridge.wasm'),
  {
    env: { captureStackTrace: () => null, formatStackTrace: () => null },
    _: new Proxy({}, { get: (_, text) => text }),
  },
);

bridge.report();
process.exit(0);
