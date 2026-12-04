ir 1;

type Next<T> = fn(Next<T>, T) -> T;

// Recursion that grows: `Grow<f64>` reaches `Grow<arr<f64>>`, and so on.
// Its back-edge is the erased reading, one function type.
type Grow<T> = fn(Grow<arr<T>>);

type Feed<T> = fn(T, Feed<arr<T>>);

class Driver {
  run(step: Next<f64>, x: f64): f64;
  grow(g: Grow<f64>);
  feed(f: Feed<f64>, x: f64);
}
