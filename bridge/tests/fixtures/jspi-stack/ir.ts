ir 1;

class Api {
  later(): future<u32>;
  poke(): u32;
  fail(): u32 throws;
}

export namespace app {
  work(id: u32, api: Api, n: u32): future<u32>;
  outer(api: Api): u32;
  stuck(api: Api): u32;
  leak(api: Api, n: u32): future<u32>;
  dirty();
  grow();
  boom();
  cb(id: u32): fn(Api) -> future<u32>;
}
