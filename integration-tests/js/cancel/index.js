let made = 0;
let options;
let signal;

// Settles after `ms` with `value`, and rejects when `followed` aborts.
function pending(ms, value, given, followed) {
  made += 1;
  options = given;
  signal = followed;
  return new Promise((resolve, reject) => {
    if (followed?.aborted) return reject(followed.reason);
    const timer = setTimeout(() => resolve(value), ms);
    followed?.addEventListener("abort", () => {
      clearTimeout(timer);
      reject(followed.reason);
    });
  });
}

export const wait = (ms, options) => pending(ms, options?.label ?? "waited", options, options?.signal);

export class Timer {
  constructor(value) {
    this.value = value;
  }
  wait(ms, options) {
    return pending(ms, this.value, options, options?.signal);
  }
}

export class Job {
  constructor(input, init) {
    if (input === "") throw new TypeError("a job has a name");
    const from = input instanceof Job ? input : undefined;
    this.name = init?.name ?? from?.name ?? input;
    // `signal: null` drops the input's, and no `signal` keeps it.
    const given = init?.signal === undefined ? from?.signal : init.signal;
    this.signal = given ?? new AbortController().signal;
  }
}

export function run(input, init) {
  const job = new Job(input, init);
  return pending(20, job.name, init, job.signal);
}

export class Message {
  constructor(text) {
    this.text = text;
    this.signal = new AbortController().signal;
  }
}

export const send = (message, options) => pending(20, message.text, options, options?.signal);

export const calls = () => made;
export const lastOptions = () => options;
export const lastSignal = () => signal;
