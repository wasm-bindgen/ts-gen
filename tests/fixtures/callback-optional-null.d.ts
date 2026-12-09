// A callback whose optional parameter also admits `null`, as a Node
// callback's `(err?: Error | null) => void` does, binds as the one whose
// parameter is written `A | null | undefined`.

declare class A {}
declare function k1(cb: (a?: A | null) => void): void;
declare function k3(cb: (a: A | null | undefined) => void): void;
