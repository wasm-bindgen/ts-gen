// Unions of the same literals under names that differ by a number are
// two enums: a use's own number, or the one the second of a name takes.
interface Hosts {
  ipv4: "on" | "off";
  ipv6: "on" | "off";
  v1: 0 | 1;
  v2: 0 | 1;
}
declare function pair(x1: "a" | "b", x2: "a" | "b"): void;
declare function utf8(): "x" | "y";
declare function utf16(): "x" | "y";

declare function open(mode: "r" | "w"): void;
interface Opts {
  level: "low" | "high";
}
declare namespace N {
  function open(mode: "r" | "w"): void;
  interface Opts {
    level: "low" | "high";
  }
}
declare namespace M {
  function open(mode: "r" | "w"): "r" | "w";
}

// So are two utilities of the same members under names of their own,
// each of which is free.
type Grade = 0 | 1 | "auto";
type Grade2 = 0 | 1 | "auto";
declare function grade(): Exclude<Grade, "auto">;
declare function grade2(): Exclude<Grade2, "auto">;
type T = 0 | 1 | 2 | 3;
declare function t3(): Exclude<T, 3>;
declare namespace Fourth {
  type T = 0 | 1 | 2 | 4;
  function t4(): Exclude<T, 4>;
  interface Held {
    t: Exclude<T, 4>;
  }
}

// A class has no builder, so the enum of its `builder` property keeps
// the name.
declare class Query {
  builder: "x" | "y";
}
