//! @ts-gen --no-type-interfaces

// `--no-type-interfaces` states none: a map only `keyof` and an index
// name is the dictionary it is written as.

interface Event {
  readonly type: string;
}

interface SocketEventMap {
  open: Event;
  close: Event;
}

declare class Socket {
  on<K extends keyof SocketEventMap>(
    type: K,
    listener: (event: SocketEventMap[K]) => void,
  ): void;
}
