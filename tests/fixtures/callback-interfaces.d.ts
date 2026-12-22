//! @ts-gen --lib-name callback-interfaces --export callback-interfaces
// WebIDL declares a callback as a function, and TypeScript writes one as
// an interface whose only member is a call signature. That interface is
// the function type it writes, an alias of it generic as the interface is,
// so a parameter, a property and a union arm of it take a closure. `this`
// is no argument, and a rest parameter or an all-`any` signature is the
// untyped `Function`, as for a function type written inline. Exercised
// against a real JS module in the integration tests.

/** Called with the time of a frame. */
export interface FrameCallback {
  (time: number): void;
}

export interface Reducer<T, A> {
  (acc: A, item: T): A;
}

export interface Listener {
  (this: Ticker, event: TickEvent): void;
}

export interface ListenerObject {
  handleEvent(event: TickEvent): void;
}

export interface Logger {
  (...parts: string[]): void;
}

export interface Probe {
  (value: any): any;
}

// The object type of a literal is the same function type.
export type Done = { (count: number): void };

// A call signature beside another member is skipped: the interface has
// more to it than a function type says.
export interface Labelled {
  (count: number): void;
  label: string;
}

export declare class TickEvent {
  readonly count: number;
}

export declare class Ticker {
  constructor();
  requestFrame(callback: FrameCallback): number;
  onframe: FrameCallback | null;
  addListener(listener: Listener | ListenerObject): void;
  log(logger: Logger): void;
  probe(probe: Probe, value: any): any;
  finish(done: Done): void;
  /** Runs what is registered, and returns the count of ticks. */
  tick(time: number): number;
}

export declare function fold(items: number[], reducer: Reducer<number, string>, initial: string): string;
export declare function labelled(): Labelled;
