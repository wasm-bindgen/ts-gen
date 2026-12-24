declare class A {}
declare function load(): Promise<A>;
//! @added
interface Promise<T> {
  cancel(): void;
}
