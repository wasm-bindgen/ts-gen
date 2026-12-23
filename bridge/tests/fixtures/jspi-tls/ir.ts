ir 1;

class Api {
  later(): future<u32>;
  poke(): u32;
  fail(): u32 throws;
}

export namespace app {
  work(id: u32, api: Api, n: u32): future<u32>;
  seq(id: u32, api: Api): future<u32>;
  hold(id: u32, api: Api): u32;
  stuck(api: Api): u32;
  leak(api: Api, n: u32): future<u32>;
  mark(v: u32);
  live(): u32;
  made(): u32;
  grow();
  boom();
}
