// One evaluated shape is one dictionary in its scope, under the first name
// given, whichever declaration writes it. An object utility names its
// result wherever it's written, so the name isn't the place's.

declare class A {}
interface D {
  a: A;
  b?: A;
}
declare function f(x: Partial<D>): void;
declare function g(): Partial<D>[];
declare function h(): Promise<Partial<D>>;

// A function type written out and its alias are one type.
type S = () => Partial<D>;
declare class C {
  lead(x: () => Partial<D>): void;
  lead_s(x: S): void;
}

// Two utilities with the same members, in two declarations. An alias is
// promoted before either, so its name is the first.
interface Options {
  name: string;
  size?: number;
  readonly fixed: boolean;
}
declare function omit(x: Omit<Options, "fixed">): void;
declare function pick(y: Pick<Options, "name" | "size">, z: Required<Options>): void;
type Strict = { [P in keyof Options]-?: Options[P] };

// Reading one property evaluates each. The others' types are the
// interface's own, whichever of the two is declared first, and the reader
// declares none it doesn't name.
interface I {
  p: Partial<D>[];
  inline: { x: string }[];
  q: A;
}
declare function k(): I["q"];
declare function early(): Late["q"];
interface Late {
  p: Partial<D>[];
  inline: { x: string }[];
  q: A;
}

// At an argument the properties are the reader's own types, and only the
// one read is declared.
interface Box<T> {
  p: { v: T }[];
  q: { w: T };
}
declare function unbox(): Box<string>["q"];
declare function keys(): keyof Box<string>;

// An inline object type isn't an evaluation: named for where it's
// written, it is its own declaration's.
type AiImageClassificationOutput = {
  score?: number;
  label?: string;
}[];
type AiObjectDetectionOutput = {
  score?: number;
  label?: string;
}[];
interface Scored {
  score: number;
  label: string;
}
declare function scored(s: Partial<Scored>): void;

// An alias of a utility that filters a type holding an evaluated shape
// names the shape as any other use of it does.
type Filtered = NonNullable<Partial<D>[]>;
type Kept = Exclude<Partial<D>[] | string, string>;
declare function filtered(): Filtered;
