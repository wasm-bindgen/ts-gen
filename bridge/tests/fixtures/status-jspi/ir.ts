ir 1;

enum KvError extends err {
  @js(instance = DOMException[name = "NotFoundError"], new = DOMException, args = ($payload, "NotFoundError")) NotFound(Str);
}

class Probe {
  size(): u32;
  later(): future<u32>;
}

export namespace app {
  run(p: Probe): future<u32>;
  soon(p: Probe): future<u32>;
  find(k: u32): future<u32> throws KvError;
}
