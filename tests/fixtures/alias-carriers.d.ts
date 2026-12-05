// A Rust type alias takes the carriers its type has where it's written
// inline: an optional callback parameter (`CB` as `k`'s callback) and an
// element admitting both empties (`M` as `a`'s).

declare class A {}
type CB = (a?: A) => void;
declare function k(cb: (a?: A) => void): void;
declare function k2(cb: CB): void;
type M = string | null | undefined;
declare function a(x: Array<string | null | undefined>): void;
