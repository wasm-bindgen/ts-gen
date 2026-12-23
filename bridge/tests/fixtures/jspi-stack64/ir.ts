ir 1;

class Api {
  later(): future<u32>;
}

export namespace app {
  work(id: u32, api: Api): future<u32>;
  dirty();
}
