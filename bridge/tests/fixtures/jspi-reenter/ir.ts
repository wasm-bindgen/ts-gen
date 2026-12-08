ir 1;

enum KvError extends err {
  @js(instance = DOMException[name = "NotFoundError"], new = DOMException, args = ($payload, "NotFoundError")) NotFound(Str);
}

class Api {
  later(): future<u32>;
  poke(): u32;
}

export namespace app {
  run(api: Api): future<u32> throws KvError;
  hold(api: Api): u32 throws KvError;
  late(api: Api): future<u32> throws KvError;
}
