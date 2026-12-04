// A worker's own declarations, reduced from one that runs: its bindings,
// which name the workers-types beside it, and the stub of its entrypoint.
// `Env` is what makes this a corpus of its own: workers-types has type
// parameters of the name (`ExportedHandler<Env = unknown, …>`), and a
// worker declares it.
interface Env {
  readonly GREETING: string;
  readonly BACKEND: Fetcher;
  readonly COUNTER: DurableObjectNamespace;
  readonly GREETER: GreeterStub;
}

interface GreeterStub {
  greet(name: string, style?: "plain" | "loud"): Promise<string>;
  /** @tw-abi u32 */
  checksum(bytes: Uint8Array): Promise<number>;
  divide(a: number, b: number): Promise<[number, number]>;
}

interface Order {
  item: string;
  /** @tw-abi u32 */
  quantity: number;
  tags: string[];
  note?: string;
}
