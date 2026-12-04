// A value that is the class its alias names is left out; one beside no
// alias of its name keeps its static.

interface M {
  readonly size: number;
}
declare var M: { prototype: M; new (): M };

type Alias = M;
declare var Alias: typeof M;

declare var Lone: typeof M;
