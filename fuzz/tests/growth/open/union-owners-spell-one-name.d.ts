interface Foo {
  barBaz: string | number;
}
interface FooBar {
  baz: string | number;
}
//! @added
interface FooBar {
  qux(baz: boolean | number): void;
}
