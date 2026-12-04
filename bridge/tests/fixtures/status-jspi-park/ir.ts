ir 1;

class Api {
  later(): future<u32>;
  size(): u32;
  poke(): u32;
}

export namespace app {
  run(api: Api): future<u32>;
  early(api: Api): future<u32>;
  hold(api: Api): u32;
  pend(api: Api): u32;
  fail(api: Api): u32;
}
