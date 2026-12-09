// A parent beyond the first has its members declared on the child, read
// at the arguments the child passes it: the IR states them on the parent
// alone, so one passed an argument over the child's own parameter
// (`Boxed<T[]>`) is read by substituting it.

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
