ir 1;

// A future that never rejects is a `future<T>` to the bridge: the same
// operations, under the same names.
class Api {
  ready(): future<u32, never>;
  later(cb: fn() -> future<u32, never>);
}
