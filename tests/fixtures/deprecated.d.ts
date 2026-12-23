// A JSDoc `@deprecated` is `@deprecated` in the IR, with the tag's text as
// its note, on the declaration, member or enum arm it is written on and on
// nothing else.

/**
 * A connection to a socket.
 * @deprecated Use `Channel` instead.
 */
declare class Socket {
  /** @deprecated Sockets are opened by `connect`. */
  constructor(url: string);
  /**
   * Closes it.
   * @deprecated
   */
  close(): void;
  /** @deprecated Use `connect`. */
  static open(url: string): Socket;
  // One overload of two.
  /**
   * Sends text.
   * @deprecated Send bytes: text is encoded
   *   as UTF-8 either way.
   */
  send(data: string): void;
  send(data: Uint8Array): void;
  /** @deprecated */
  readonly state: number;
  /**
   * The subprotocol.
   * @deprecated It is negotiated.
   *
   * It is empty until the socket opens.
   */
  protocol: string;
  readonly url: string;
}

// Neither a use of a deprecated class nor a child of one is deprecated.
declare function connect(url: string): Socket;
declare class Channel extends Socket {
  readonly id: number;
}

// A dictionary, with one deprecated field.
/** @deprecated */
interface SocketOptions {
  protocol?: string;
  /** @deprecated Use `protocol`. */
  protocols?: string[];
  timeout?: number;
}

/** @deprecated Use `Channel.id`. */
declare namespace Sockets {
  function count(): number;
}

declare enum ReadyState {
  Connecting = 0,
  Open = 1,
  /** @deprecated A socket closes at once. */
  Closing = 2,
  Closed = 3,
}

/** @deprecated */
declare enum BinaryType {
  Blob = "blob",
  /** @deprecated Use `Blob`. */
  ArrayBuffer = "arraybuffer",
}

/**
 * Opens a socket.
 * @deprecated Use `connect`.
 * @param url - where to
 */
declare function open(url: string): Socket;

/** @deprecated */
declare const defaultTimeout: number;

/** @deprecated Use `string`. */
type Url = string;
declare function parse(url: Url): string;

// A declaration of several blocks is deprecated when each of them is.
/** @deprecated */
interface Legacy {
  a: string;
}
/** @deprecated Gone in 2.0. */
interface Legacy {
  b: string;
}
/** @deprecated */
interface Current {
  a: string;
}
interface Current {
  b: string;
}

// A union, which Rust reads as an enum, and one that holds a class of a
// deprecated namespace.
declare class Frame {
  readonly id: number;
}
/** @deprecated Use `Frame`. */
type Packet = Frame | string;
declare function receive(): Packet;

/** @deprecated */
declare namespace Wire {
  class Header {
    readonly length: number;
  }
}
type Part = Wire.Header | string;
declare function part(): Part;
