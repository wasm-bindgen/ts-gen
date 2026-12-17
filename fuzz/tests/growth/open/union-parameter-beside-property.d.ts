interface FooBar {
  baz: string | number;
}
//! @added
interface FooBar {
  qux(baz: boolean | number): void;
}
