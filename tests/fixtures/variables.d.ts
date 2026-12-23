//! @ts-gen --lib-name variables --export variables --export tests/fixtures/variables.d.ts

// A variable is read from JS each time, and written where JS can assign
// it: a global, a member of a namespace, and a module's export, which
// only its own module assigns.

declare global {
  var ticks: number;
  var label: string;
  var absent: string | null;
  /** @throws {RangeError} */
  var guarded: number;
  const frozen: number;
  namespace Settings {
    let depth: number;
    namespace Inner {
      let level: number;
    }
  }
}

export let count: number;
export const fixed: number;
export function bump(): void;
export namespace config {
  let depth: number;
}
export function configDepth(): number;
