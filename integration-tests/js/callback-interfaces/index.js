// Runtime for tests/fixtures/callback-interfaces.d.ts: each callback is
// called, as a function or as an object's `handleEvent`.
export class TickEvent {
  constructor(count) {
    this.count = count;
  }
}

export class Ticker {
  onframe = null;
  #count = 0;
  #frames = [];
  #listeners = [];

  requestFrame(callback) {
    return this.#frames.push(callback);
  }

  addListener(listener) {
    this.#listeners.push(listener);
  }

  listener(index) {
    return this.#listeners[index];
  }

  log(logger) {
    logger("tick", String(this.#count));
  }

  probe(probe, value) {
    return probe(value);
  }

  finish(done) {
    done(this.#count);
  }

  tick(time) {
    const event = new TickEvent(++this.#count);
    for (const frame of this.#frames.splice(0)) frame(time);
    if (this.onframe) this.onframe(time);
    for (const listener of this.#listeners) {
      if (typeof listener === "function") listener.call(this, event);
      else listener.handleEvent(event);
    }
    return this.#count;
  }
}

export function fold(items, reducer, initial) {
  return items.reduce((acc, item) => reducer(acc, item), initial);
}

export function labelled() {
  const fn = (count) => {
    fn.label = `labelled:${count}`;
  };
  fn.label = "labelled";
  return fn;
}

export function tagged(tag) {
  const fn = (time) => {
    fn.tag = `${tag}:${time}`;
  };
  fn.tag = tag;
  return fn;
}

export function proxied(tag) {
  const fn = () => {};
  fn.tag = tag;
  return new Proxy(fn, {
    get: (t, k) =>
      k === "tag"
        ? t.tag
        : () => {
            throw new Error(`stub ${String(k)}`);
          },
    apply: (t, thisArg, args) => {
      if (args[0] < 0) throw new RangeError("negative");
      t.tag = `proxy:${args.join(",")}:${thisArg === undefined}`;
    },
  });
}

export function counter() {
  return {
    count: 0,
    handleEvent() {
      this.count++;
    },
  };
}

export function counted(counter) {
  return counter.count;
}
