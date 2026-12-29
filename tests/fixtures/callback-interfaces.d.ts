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

// A call signature beside another member, or inherited from a function type,
// lowers to an `@js(call)` method on the class-like interface.
export interface Labelled {
  (count: number): void;
  label: string;
}

export interface Tagged extends FrameCallback {
  tag: string;
}

// A signature reaching its own interface stays an interface with `@js(call)`.
// One with type parameters of its own is skipped.
export interface Visitor {
  (node: string, children: Visitor[]): void;
}

export interface Identity {
  <T>(value: T): T;
}

export declare class TickEvent {
  readonly count: number;
}

export declare class Ticker {
  constructor();
  requestFrame(callback: FrameCallback): number;
  onframe: FrameCallback | null;
  addListener(listener: Listener | ListenerObject): void;
  /** Read back, a function is told from an object. */
  listener(index: number): Listener | ListenerObject;
  log(logger: Logger): void;
  probe(probe: Probe, value: any): any;
  finish(done: Done): void;
  /** Runs what is registered, and returns the count of ticks. */
  tick(time: number): number;
}

export declare function fold(items: number[], reducer: Reducer<number, string>, initial: string): string;
export declare function labelled(): Labelled;
export declare function tagged(tag: string): Tagged;
/** A callable Proxy whose `get` trap intercepts arbitrary property lookups (including `.call`). */
export declare function proxied(tag: string): Tagged;
/** An object that counts the events it handles. */
export declare function counter(): ListenerObject;
export declare function counted(counter: ListenerObject): number;
