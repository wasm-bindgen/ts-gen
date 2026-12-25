//! @ts-gen --lib-name cancel --export cancel --export tests/fixtures/cancel.d.ts

// Fixture: a call that returns a promise and takes an `AbortSignal` in a
// dictionary is cancellable (IR.md §16), and dropping its future aborts it
// (compare `default.rs` and `mono.rs`).
// * `wait` and `Timer.wait`: the dictionary alone gives the call its
//   signal, so the call is passed a copy of it whose `signal` joins the
//   caller's with a controller's.
// * `run`: its input can be a `Job`, which carries a signal of its own that
//   the call follows where `init` gives none, as `fetch` follows a
//   `Request`'s. `Job` is made of the same parameters, so the call is
//   passed the `Job` they make, and the signal that job follows joined
//   with the controller's.
// * `send`: a `Message` carries a signal and nothing makes one of these
//   parameters, so the call isn't cancellable.

declare global {
  class AbortSignal {
    static any(signals: AbortSignal[]): AbortSignal;
    readonly aborted: boolean;
  }
  class AbortController {
    constructor();
    readonly signal: AbortSignal;
    abort(reason?: any): void;
  }
}

export interface WaitOptions {
  signal?: AbortSignal;
  label?: string;
}

/** Resolves with the label after `ms`, and rejects when its signal aborts. */
export declare function wait(ms: number, options?: WaitOptions): Promise<string>;

export declare class Timer<T> {
  constructor(value: T);
  /** Resolves with the timer's value after `ms`. */
  wait(ms: number, options?: WaitOptions): Promise<T>;
}

export interface JobInit {
  signal?: AbortSignal | null;
  name?: string;
}

/** A job follows the signal it is made with: `init`'s, else its input's. */
export declare class Job {
  constructor(input: Job | string, init?: JobInit);
  readonly signal: AbortSignal;
  readonly name: string;
}

/** Runs the job `new Job(input, init)` is, and resolves with its name. */
export declare function run(input: Job | string, init?: JobInit): Promise<string>;

export declare class Message {
  constructor(text: string);
  readonly signal: AbortSignal;
}

export declare function send(message: Message, options?: WaitOptions): Promise<string>;

/** How many of these calls were made. */
export declare function calls(): number;
/** The options the last call was given. */
export declare function lastOptions(): any;
/** The signal the last call follows. */
export declare function lastSignal(): AbortSignal | undefined;
