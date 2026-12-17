// Runtime for tests/fixtures/literal-variants.d.ts: each literal as JS
// is given it and gives it.
const describe = (value) => `${typeof value}:${value}`;
const values = { true: true, false: false, x: "x", y: "y", auto: "auto", 0: 0, 1: 1, "-1": -1, 0.5: 0.5, 7: 7 };

export const describeRepeat = describe;
export const describeDigits = describe;
export const repeatOf = (source) => values[source];
export const digitsOf = (source) => values[source];
export const maybeDigits = (source) => values[source];
export const everyDigit = () => ["auto", 0, 1, -1, 0.5];
export const describeAll = (digits) => digits.map(describe).join(",");
export const laterRepeat = async (source) => values[source];
export const describeOptions = (options) =>
  `${describe(options.repeat)},${describe(options.digits)}`;
export const statusOf = (source) => Number(source);
export const describeStatus = describe;
