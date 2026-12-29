//! @ts-gen --lib-name callable-interface --export callable-interface
// Hybrid callable interfaces: an interface declaring one or more call
// signatures beside methods, properties, or `extends` keeps its call
// signatures as `@js(call)` methods on the interface (unlike a lone
// non-recursive call signature, which becomes a function type alias).

/** @tw-struct */
export interface GreeterProps {
  prefix?: string;
  count?: number;
}

/** @tw-struct */
export interface GreeterCallOptions {
  props: GreeterProps;
}

export interface GreeterStub {
  greet(name: string): Promise<string>;
}

/** A hybrid callable loopback stub (methods via extends + call signature with `@tw-struct` opts). */
export interface GreeterLoopback extends GreeterStub {
  (opts: GreeterCallOptions): GreeterStub;
}

/** A by-value exports struct holding a hybrid callable stub. */
/** @tw-struct */
export interface LoopbackExports {
  readonly Greeter: GreeterLoopback;
  readonly Plain: GreeterStub;
  readonly Typed: Getter<string>;
  readonly Scoped: Scoped.Loopback;
}

export declare namespace Scoped {
  /** @tw-struct */
  export interface Options {
    props: GreeterProps;
  }

  export interface Loopback {
    readonly label: string;
    (options: Options): GreeterStub;
  }
}

/** A generic hybrid callable interface. */
export interface Getter<T> {
  readonly label: string;
  (key: string): T;
}

/** Overloaded call signatures beside a property, including typed `@throws`. */
export interface Formatter {
  readonly locale: string;
  /** @throws {TypeError} if `value` is not finite */
  (value: number): string;
  (value: string, upper: boolean): string;
}

/** Variadic call signature beside a method. */
export interface Accumulator {
  reset(): void;
  (...parts: string[]): number;
}

/** Call signatures whose result a wrapper reads: a `@tw-struct`, and bytes. */
export interface Describer {
  readonly label: string;
  (name: string): GreeterProps;
}
export interface Loader {
  readonly path: string;
  (size: number): ArrayBuffer | ArrayBufferView;
}

/** An interface that already declares a `call` method keeps both methods. */
export interface HasCallMethod {
  call(tag: string): void;
  (count: number): string;
}

/** Inherited call signatures substitute type arguments and keep the parent's scope. */
export type Cb<T> = (x: T) => void;
export interface ExtCb extends Cb<string> {
  readonly tag: string;
}

export declare namespace NS {
  export interface Ev {
    readonly a: string;
  }
  export type Handler = (e: Ev) => void;
}
export interface ScopedHandler extends NS.Handler {
  readonly tag: string;
}

export declare function greeterLoopback(): GreeterLoopback;
export declare function loopbackExports(): LoopbackExports;
export declare function getter<T>(): Getter<T>;
export declare function formatter(): Formatter;
export declare function accumulator(): Accumulator;
export declare function describer(): Describer;
export declare function loader(): Loader;
export declare function hasCallMethod(): HasCallMethod;
export declare function extCb(): ExtCb;
export declare function scopedHandler(): ScopedHandler;
