// A member typed through an alias that carries `null` or `undefined`
// reads and writes as the same union written inline does (`m` as `i`, `g`
// as `h`): the alias's empties are the member's.

declare class A {}
type Maybe<T> = T | null | undefined;
type Opt<T> = T | undefined;
type NU = A | null | undefined;
declare class C {
  m: Maybe<A>;
  g(): Maybe<A>;
  o: Opt<A>;
  gn(): NU;
  i: A | null | undefined;
  h(): A | null | undefined;
}
