// Runs the exports named on the command line over a `random` that fills
// its argument with 7s, printing what each returns.
import { readFile } from 'node:fs/promises';

const wasm = async (file, options) =>
  new WebAssembly.Module(await readFile(new URL(file, import.meta.url)), options);

globalThis.random = (buf) => {
  buf.fill(7);
};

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
  console.log(`${name}: ${bridge[name]()}`);
}
