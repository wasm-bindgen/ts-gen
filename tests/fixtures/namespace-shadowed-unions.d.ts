// A union in a namespace that redeclares a name the root has is read as
// the namespace reads it: an alias's enum is the namespace's own, and one
// with no alias is named by its path.
type Value = string | number;
type Step = 0 | 1 | 2;
declare class Foo {
  a: number;
}
declare class Bar {
  b: string;
}
declare function value(): Value;
declare function step(): Step;
declare function either(): Foo | Bar;

declare namespace Shadow {
  type Value = string | boolean;
  type Step = 5 | 6;
  class Foo {
    x: number;
  }
  function value(): Value;
  function step(): Step;
  function either(): Foo | Bar;
  interface Held {
    value: Value;
    step: Step;
  }
}

// A namespace has one enum of a name. Where two unions there spell it,
// one over the root's `Foo` and one over a nested namespace's, the IR's
// enum is the second's, and the first is skipped.
declare namespace Twice {
  function outer(): Foo | Bar;
  namespace Inner {
    class Foo {
      y: number;
    }
  }
  function inner(): Inner.Foo | Bar;
}

// An alias named as the class it is of is that class, at the root and in
// a namespace: its union is the enum over the class.
declare namespace Kept {
  class Baz {
    z: number;
  }
}
type Baz = Kept.Baz;
declare function kept(): Baz | Bar;
declare namespace Again {
  type Baz = Kept.Baz;
  function kept(): Baz | Bar;
  interface Holder {
    kept: Baz | Bar;
  }
}
