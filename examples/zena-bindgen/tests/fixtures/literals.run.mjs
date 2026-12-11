// Runs tests/fixtures/literals.tw's exports, printing what each returns
// or throws.
import { readFile } from 'node:fs/promises';

const wasm = async (file, options) =>
  new WebAssembly.Module(await readFile(new URL(file, import.meta.url)), options);

globalThis.shown = (d) => `${typeof d}:${d}`;
globalThis.literalAt = (n) => ['auto', true, 0, -1][n];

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
