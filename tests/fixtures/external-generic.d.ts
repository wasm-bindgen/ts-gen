//! @ts-gen --external Fetcher<T>=::worker::Fetcher --external DurableObjectNamespace<T>=::worker::DurableObjectNamespace --external KVNamespace=::worker::KvNamespace --external Remote.Stub<T>=::remote::Stub

// An external mapped with parameters (`Fetcher<T>=…`) is a generic Rust
// type: a reference keeps its type arguments, so a binding typed by the
// interface of what it reaches says so. One mapped by its name alone is
// named bare, its arguments dropped. A type in a namespace is mapped by
// its qualified path, parameters and all.

interface Env {
  readonly GREETER: Fetcher<GreeterStub>;
  readonly TALLY: DurableObjectNamespace<TallyStub>;
  readonly PLAIN: Fetcher;
  readonly KV: KVNamespace<string>;
  readonly REMOTE: Remote.Stub<TallyStub>;
  bindings(): Fetcher<GreeterStub>[];
}

interface GreeterStub {
  greet(name: string): Promise<string>;
}

interface TallyStub {
  add(by: number): Promise<number>;
}

declare namespace Remote {
  class Stub<T> {}
}
