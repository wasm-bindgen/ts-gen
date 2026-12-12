// A literal-only type parameter's default is read as an argument is
// (IR.md §13): a string literal alone is the enum of it, and the default
// is an element of the bound, whether or not a use leaves it out.

interface Opts<U extends "a" | "b" = "a"> {
  value: U;
}
declare function use(o: Opts): void;
declare function useA(o: Opts<"a">): void;
declare function useB(o: Opts<"b">): void;

// An alias of one literal is the enum of it.
type Low = "low";
interface Level<L extends "low" | "high" = Low> {
  level: L;
}
declare function level(l: Level): void;

// A union is the bound's own element, or a new one.
interface Both<U extends "a" | "b" = "a" | "b"> {
  value: U;
}
declare function both(o: Both): void;
interface Some<U extends "a" | "b" | "c" = "a" | "b"> {
  value: U;
}
declare function some(o: Some): void;

// No use need leave the default out for the bound to hold it.
interface Unused<U extends "x" | "y" = "y"> {
  value: U;
}
interface UnusedSome<U extends "x" | "y" | "z" = "y" | "z"> {
  value: U;
}

// The parse erases a parameter bounded by number literals to its
// primitive, with its default.
interface Count<N extends 1 | 2 = 1> {
  value: N;
}
declare function count(c: Count): void;

// A default that isn't a literal is the type it names.
interface Plain<T = string> {
  value: T;
}
declare function plain(p: Plain): void;

// A use elsewhere that leaves the default out names the declaration's
// enum, and one that writes the literal the enum where it is.
declare namespace Units {
  interface Span<U extends "day" | "week" = "day"> {
    unit: U;
  }
}
declare function span(s: Units.Span): void;
declare function spanDay(s: Units.Span<"day">): void;
