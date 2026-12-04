// An interface written in several blocks merges with the `declare var`
// of its name into one class wherever the variable falls among the
// blocks, as `lib.dom.d.ts` splits `MessageEvent` and `ReadableStream`
// around theirs. The class keeps the parent its blocks give, and the
// construct signature's own type parameter binds the class's.

interface Event {
  readonly type: string;
}

interface MessageEventInit<T = any> {
  data?: T;
}

interface MessageEvent<T = any> extends Event {
  readonly data: T;
  readonly origin: string;
}

declare var MessageEvent: {
  prototype: MessageEvent;
  new <T>(type: string, eventInitDict?: MessageEventInit<T>): MessageEvent<T>;
};

interface MessageEvent<T = any> {
  initMessageEvent(type: string, bubbles?: boolean): void;
}

// A constructor returning the class at an argument is no parent either.
interface UnderlyingByteSource {
  type: "bytes";
}

interface UnderlyingSource<R = any> {
  pull?: (controller: R) => void;
}

interface ReadableStream<R = any> {
  readonly locked: boolean;
  tee(): [ReadableStream<R>, ReadableStream<R>];
}

declare var ReadableStream: {
  prototype: ReadableStream;
  new (underlyingSource: UnderlyingByteSource): ReadableStream<Uint8Array>;
  new <R = any>(underlyingSource?: UnderlyingSource<R>): ReadableStream<R>;
};

interface ReadableStream<R = any> {
  values(): ReadableStream<R>;
}

// The variable first, and three blocks with the parent on the last.
declare var Leading: {
  prototype: Leading;
  new <T>(value: T): Leading<T>;
  of<T>(value: T): Leading<T>;
};

interface Leading<T = any> {
  readonly value: T;
}

interface Leading<T = any> {
  reset(): void;
}

interface Leading<T = any> extends Event {
  close(): void;
}

// The construct signature may name its parameter differently.
interface Renamed<T = any> extends Event {
  readonly data: T;
}

declare var Renamed: {
  prototype: Renamed;
  new <U>(data: U): Renamed<U>;
};

interface Renamed<T = any> {
  more(): void;
}

// Without type parameters.
interface Plain extends Event {
  readonly id: number;
}

declare var Plain: {
  prototype: Plain;
  new (id: number): Plain;
};

interface Plain {
  more(): void;
}

// A named constructor interface between the blocks.
interface Named<T = any> extends Event {
  readonly data: T;
}

interface NamedConstructor {
  new <T>(data: T): Named<T>;
  readonly prototype: Named;
}

declare var Named: NamedConstructor;

interface Named<T = any> {
  more(): void;
}

declare namespace Streams {
  interface Chunk<T = any> extends Event {
    readonly data: T;
  }

  var Chunk: {
    prototype: Chunk;
    new <T>(data: T): Chunk<T>;
  };

  interface Chunk<T = any> {
    more(): void;
  }
}
