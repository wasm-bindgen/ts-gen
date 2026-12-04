ir 1;

enum KvError extends err {
  @js(DOMException[name = "NotFoundError"]) NotFound(Str);
}

class Probe {
  size(): u32;
}

export namespace app {
  lookup(k: u32): u32 throws KvError;
}
