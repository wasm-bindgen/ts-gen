ir 1;

enum KvError extends err {
  @js(instance = DOMException[name = "NotFoundError"], new = DOMException, args = ($payload, "NotFoundError")) NotFound(Str);
}

class Probe {
  name(): str;
  get(key: u32): (u32, str) throws KvError;
}

export namespace app {
  find(k: u32): str throws KvError;
  label(p: Probe): str;
}
