//! @ts-gen --lib-name literal-variants --export literal-variants
// Literals of more than one kind are one enum, each a variant of its own
// literal, so a write is as exact as a read. Exercised against a real JS
// module in the integration tests.

export type Repeat = true | "x" | "y";
export type Digits = "auto" | 0 | 1 | -1 | 0.5;

// `typeof` and the value JS was given.
export declare function describeRepeat(repeat: Repeat): string;
export declare function describeDigits(digits: Digits): string;

// The value JS evaluates `source` to.
export declare function repeatOf(source: string): Repeat;
export declare function digitsOf(source: string): Digits;
export declare function maybeDigits(source: string): Digits | undefined;
export declare function everyDigit(): Digits[];
export declare function describeAll(digits: Digits[]): string;
export declare function laterRepeat(source: string): Promise<Repeat>;

export interface Options {
  repeat: Repeat;
  digits?: Digits;
}

export declare function describeOptions(options: Options): string;

// Number literals beside `number` are an open set: each literal a variant,
// and every other number the payload's.
export type Status = 200 | 404 | number;
export declare function statusOf(source: string): Status;
export declare function describeStatus(status: Status): string;
