// A literal argument of a literal-only type parameter is its enum wherever
// the declaration is written: after the uses here, and before one.

declare function before(o: Later<"b">): void;
interface Holds {
  held: Later<"a">;
}
interface Later<U extends "a" | "b"> {
  kind: U;
}
declare function after(o: Later<"b">): Later<"a">;
