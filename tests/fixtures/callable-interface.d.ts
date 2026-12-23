//! @ts-gen --lib-name callable-interface --export callable-interface
// Hybrid callable interfaces: an interface declaring one or more call
// signatures beside methods, properties, or `extends` keeps its call
// signatures as `@js(call)` methods on the interface (unlike a lone
// non-recursive call signature, which becomes a function type alias).

export interface GreeterProps {
  prefix?: string;
}

export interface GreeterCallOptions {
  props?: GreeterProps;
}

export interface GreeterStub {
  greet(name: string): Promise<string>;
}

/** A hybrid callable loopback stub (methods via extends + call signature). */
export interface GreeterLoopback extends GreeterStub {
  (opts?: GreeterCallOptions): GreeterStub;
}

/** Overloaded call signatures beside a property. */
export interface Formatter {
  readonly locale: string;
  (value: number): string;
  (value: string, upper: boolean): string;
}

/** Variadic call signature beside a method. */
export interface Accumulator {
  reset(): void;
  (...parts: string[]): number;
}

/** An interface that already declares a `call` method renames its call signature. */
export interface HasCallMethod {
  call(tag: string): void;
  (count: number): string;
}

export declare function greeterLoopback(): GreeterLoopback;
export declare function formatter(): Formatter;
export declare function accumulator(): Accumulator;
export declare function hasCallMethod(): HasCallMethod;
