// A type named for the reference it's written as is named by that
// reference's words: a literal's, which the characters no identifier holds
// separate, and those of the text of a type with no spelling of its own.
// It is declared beside its use, in a namespace too, and two spellings of
// the same words are numbered. Each is an identifier, so its member is
// emitted.

declare class A {}
interface D {
  a: A;
  b?: A;
}

declare function media(type: NonNullable<"text/plain" | "a.b" | null>): void;
declare function dotted(a: Exclude<"b.c" | "d" | "e", "e">): void;
declare function dashed(a: Exclude<"b-c" | "d" | "e", "e">): void;
declare function callback(a: Promise<(...rest: Partial<D>[]) => A>): void;
declare function pair(a: Promise<[Partial<D>, string]>): void;

interface HelloWorldBinding {
  get(): Promise<{
    value: string;
    ms?: number;
  }>;
  set(value: string): Promise<void>;
}

declare namespace N {
  function media(type: NonNullable<"image/png" | "c.d" | null>): void;
  interface Binding {
    get(): Promise<{ value: string; at?: number }>;
  }
}
