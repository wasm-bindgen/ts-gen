// A parent beyond the first has its members declared on the child, read
// at the arguments the child passes it. One passed an argument over the
// child's own parameter (`Boxed<T[]>`) reads at no type the IR states, so
// its members are skipped on the child with a warning. The lowering left
// none of them out, so the warning is the generator's own.

interface Named {
  name: string;
}
interface Boxed<T> {
  value: T;
  put(value: T): void;
}
interface Wide<T> extends Named, Boxed<T[]> {
  id: number;
}
