ir 1;

enum KvError extends err {
  @js(instance = DOMException[name = "NotFoundError"], new = DOMException, args = ($payload, "NotFoundError")) NotFound(Str);
  @js(instance = RangeError[code = 7], new = RangeError) Coded(Str);
}

class Kv {
  get(key: str): str throws KvError;
  plain(key: str): str throws;
  raw(key: str): str;
  list(): arr<str> throws;
  count(): u8 throws KvError;
}
