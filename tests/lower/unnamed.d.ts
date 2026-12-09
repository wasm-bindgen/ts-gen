// A type lowering makes up is declared only where the IR names it: the
// stub of a lib type. A union declares nothing.

declare class Event {}
declare class CloseEvent extends Event {}
declare class MessageEvent extends Event {}
declare class HTMLElement {}
declare class HTMLAnchorElement extends HTMLElement {}
declare class HTMLDivElement extends HTMLElement {}

// The values of `Map[K]` have no declaration where the IR writes the
// lookup: what it reads as erased is the map's to say (IR.md §13).
interface HTMLElementTagNameMap {
  a: HTMLAnchorElement;
  div: HTMLDivElement;
}
interface WebSocketEventMap {
  close: CloseEvent;
  error: Event;
  message: MessageEvent;
}
interface Document {
  createElement<K extends keyof HTMLElementTagNameMap>(tagName: K): HTMLElementTagNameMap[K];
}
interface WebSocket {
  addEventListener<K extends keyof WebSocketEventMap>(
    type: K,
    listener: (this: WebSocket, ev: WebSocketEventMap[K]) => any,
    options?: boolean | AddEventListenerOptions,
  ): void;
}
interface AddEventListenerOptions {
  once?: boolean;
}

// A union over a lookup is an overload for each arm: no member writes
// the union, and none reads as it.
type EventListener<EventType extends Event = Event> = (event: EventType) => void;
interface EventListenerObject<EventType extends Event = Event> {
  handleEvent(event: EventType): void;
}
type EventListenerOrEventListenerObject<EventType extends Event = Event> =
  | EventListener<EventType>
  | EventListenerObject<EventType>;
declare function addEventListener<Type extends keyof WebSocketEventMap>(
  type: Type,
  handler: EventListenerOrEventListenerObject<WebSocketEventMap[Type]>,
): void;

// A type parameter's union bound, which the IR drops. `Int8Array` is named
// by nothing else, so it has no stub.
interface Crypto {
  getRandomValues<T extends Int8Array | Uint8Array>(buffer: T): T;
  digest(data: Uint8Array): Uint8Array;
}

// The result of an overload another replaces. The stub of `Response`,
// which only its union names, goes with it.
interface SearchResponse {
  response: string;
}
declare class Search {
  run(query: string): Promise<SearchResponse>;
  run(query: string): Promise<SearchResponse | Response>;
  all(query: string): Promise<SearchResponse>;
  all(query: string): Promise<(SearchResponse | Response)[] | CloseEvent>;
}

// The same unions where the IR writes them.
declare function dispatch(event: WebSocketEventMap[keyof WebSocketEventMap]): CloseEvent | MessageEvent;

// What the source declares stays, named or not: a class, and a union
// alias.
declare class Unused {}
type Either = Unused | Event;
declare function pick<T extends Either>(x: T): T;
