ir 1;

enum FetchError extends err {
  @js(instance = DOMException[name = "AbortError"], args = ($payload, "AbortError")) Aborted(Str);
}

class AbortController {
  new();
  get signal(): AbortSignal;
  abort(): unit;
}

class AbortSignal {
  static any(signals: arr<AbortSignal>): AbortSignal;
}

interface Init {
  @js(object)
  new();
  get signal(): AbortSignal?;
  set signal(value: AbortSignal);
}

class Job {
  new(input: Any);
  new(input: Any, init: Init);
  get signal(): AbortSignal;
}

class Api {
  fetch(url: str): future<str, FetchError>;
  @js(let c = AbortController.new(), args = (url, c.signal), cancel = c.abort)
  slow(url: str): future<u32>;
  @js(
    let c = AbortController.new(),
    args = (url, init? { signal = AbortSignal.any([init.signal, c.signal]) }),
    cancel = c.abort,
  )
  joined(url: str, init: Init?): future<u32>;
  @js(
    name = "joined",
    let i = Init.new(),
    let c = AbortController.new(),
    args = (url, i? { signal = c.signal }),
    cancel = c.abort,
  )
  short(url: str): future<u32>;
  @js(
    let job = Job.new(input, init),
    let c = AbortController.new(),
    args = (job, { signal = AbortSignal.any([job.signal, c.signal]) }),
    cancel = c.abort,
  )
  run(input: Any, init: Init): future<u32>;
  @js(
    let job = Job.new(input),
    let c = AbortController.new(),
    args = (job, { signal = AbortSignal.any([job.signal, c.signal]) }),
    cancel = c.abort,
  )
  run(input: Any): future<u32>;
  number(): future<u32>;
  nothing(): future<unit>;
  forever(): future<never>;
  strict(): future<u32> throws;
  give(f: future<u32>);
  later(cb: fn(u32) -> future<u32>);
}

type Later = future<u32>;

export namespace app {
  run(x: u32): future<u32>;
  aliased(x: u32): Later;
  maybe(x: u32): future<u32>?;
  nulled(x: u32): future<u32>!;
  wait(p: future<str>): u32;
}
