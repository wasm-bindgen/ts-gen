//! @ts-gen --export tests/fixtures/type-reach.d.ts --root RootedMap

// A declaration binds by how what exists at runtime reaches it. A class,
// a function and a variable are real, and what their signatures name
// crosses as a value. `keyof M` and the `M` of `M[K]` name a map, and no
// value of it crosses: an interface reached only so is a `type
// interface`, with no constructor, no setter and no import, and in Rust
// the bare type a `_typed` twin is over.

interface Event {
  readonly type: string;
}

interface CloseEvent extends Event {
  readonly code: number;
}

// Only `keyof` and an index name it. What the index reads is a value.
interface WireEventMap {
  close: CloseEvent;
  open: Event;
}

// A map that extends a map has its keys.
interface TaskEventMap extends WireEventMap {
  task: Event;
}

declare class Wire {
  constructor();
  addEventListener<K extends keyof WireEventMap>(
    type: K,
    listener: (event: WireEventMap[K]) => void,
  ): void;
  dispatch(type: string): void;
}

declare class TaskWire extends Wire {
  constructor();
  on<K extends keyof TaskEventMap>(type: K, listener: (event: TaskEventMap[K]) => void): void;
}

// A map a signature takes too is a value: it stays the dictionary it is.
interface ListenOptions {
  once?: boolean;
  label?: string;
}

declare class Tuner {
  constructor(options: ListenOptions);
  set<K extends keyof ListenOptions>(key: K, value: ListenOptions[K]): void;
  readonly options: ListenOptions;
}

// A dictionary a value extends is a value, however its keys are named.
interface BaseBag {
  base?: string;
}

interface Bag extends BaseBag {
  own?: string;
}

declare function takeBag(bag: Bag): void;
declare function hasBase<K extends keyof BaseBag>(key: K): boolean;

// A map a keyed result indexes is the map of a twin too: its marker
// gives the key, and the result is that marker's value, bare, under an
// empty, as a type argument and awaited. The overload of any string has
// none, and is the plain binding where it takes what the keyed one does:
// a selector that is no key finds a `Part` that is no `Tag`.
interface Part {
  readonly kind: string;
}

interface Tag extends Part {
  readonly name: string;
}

interface Anchor extends Tag {
  href: string;
  visit(): string;
}

interface Canvas extends Tag {
  draw(): number;
}

interface TagMap {
  a: Anchor;
  canvas: Canvas;
}

interface TagList<T> {
  readonly length: number;
  item(index: number): T;
}

declare class Page {
  constructor();
  createElement<K extends keyof TagMap>(tag: K): TagMap[K];
  createElement(tag: string): Tag;
  querySelector<K extends keyof TagMap>(selectors: K): TagMap[K] | null;
  querySelector<E extends Part = Part>(selectors: string): E | null;
  querySelectorAll<K extends keyof TagMap>(selectors: K): TagList<TagMap[K]>;
  querySelectorAll<E extends Part = Part>(selectors: string): TagList<E>;
  closest<K extends keyof TagMap>(selector: K): TagMap[K] | null;
  closest<E extends Part = Part>(selectors: string): E | null;
  load<K extends keyof TagMap>(tag: K): Promise<TagMap[K]>;
  // A literal beside the key leaves it a key, and the overload of any
  // string after it another call: the plain binding of that literal.
  createElementNS<K extends keyof TagMap>(namespace: "tag", name: K): TagMap[K];
  createElementNS(namespace: "tag", name: string): Part;
  createElementNS(namespace: string, name: string): Part;
}

declare function createElement<K extends keyof TagMap>(tag: K): TagMap[K];

// An open map and a generic one. The index reads `T`, so the argument is
// a value.
interface AnyEvents {
  [type: string]: Event;
}

interface Slots<T> {
  first: T;
  last: T;
}

interface Item {
  id: number;
}

declare function onAny<K extends keyof AnyEvents>(type: K, listener: (event: AnyEvents[K]) => void): void;
declare function setSlot<K extends keyof Slots<Item>>(slot: K, item: Slots<Item>[K]): void;

// A map that is a class, or that a `declare var` gives a value, is real.
declare class ClassMap {
  open: Event;
}

interface VarMap {
  open: Event;
}

declare var VarMap: { prototype: VarMap; new (): VarMap };

declare function onClass<K extends keyof ClassMap>(type: K): void;
declare function onVar<K extends keyof VarMap>(type: K): void;

// A dictionary only a map's property names: `Read` is a value where the
// map is indexed, and nothing reaches `Unread`, which stays as declared.
interface Read {
  depth: number;
}

interface Unread {
  depth: number;
}

interface IndexedMap {
  detail: Read;
}

interface KeyedMap {
  detail: Unread;
}

declare function indexed<K extends keyof IndexedMap>(type: K, value: IndexedMap[K]): void;
declare function keyed<K extends keyof KeyedMap>(type: K): boolean;

// What nothing reaches stays as declared, and what it names with it:
// `Holder` makes a value of `HeldMap`.
interface Alone {
  a: string;
}

interface HeldMap {
  open: Event;
}

interface Holder {
  held: HeldMap;
}

declare function onHeld<K extends keyof HeldMap>(type: K): void;

// An interface a class implements is a parent, and a value.
interface Handlers {
  onopen: Event;
}

interface Jack extends Handlers {}

declare var Jack: { prototype: Jack; new (): Jack };

declare function onHandler<K extends keyof Handlers>(type: K): void;

// One named a root (`--root`) is a value whatever reaches it.
interface RootedMap {
  open: Event;
}

declare function onRooted<K extends keyof RootedMap>(type: K, listener: (event: RootedMap[K]) => void): void;

// In a namespace, and in a module.
declare namespace Feeds {
  interface FeedMap {
    tick: Event;
  }
  function onFeed<K extends keyof FeedMap>(type: K, listener: (event: FeedMap[K]) => void): void;
}

// A type the IR reads as none of its own names a value all the same: a
// predicate, a conditional type and a `this` parameter.
interface GuardedMap {
  open: Event;
}

declare function onGuarded<K extends keyof GuardedMap>(type: K): void;
declare function isGuarded(value: unknown): value is GuardedMap;

interface ChosenMap {
  open: Event;
}

declare function onChosen<K extends keyof ChosenMap>(type: K): void;
declare function chosen(): ChosenMap extends object ? ChosenMap : never;

// A generic that passes its parameter on to itself names it as its
// members do, and one that maps over it names a value.
interface ChainMap {
  open: Event;
}

declare class Chain<M extends Record<string, Event>> {
  on<K extends keyof M>(type: K, listener: (event: M[K]) => void): Chain<M>;
}

declare const chain: Chain<ChainMap>;

interface StoredMap {
  open: Event;
}

declare class Store<T extends Record<string, Event>> {
  has<K extends keyof T>(key: K): boolean;
  all(): { [P in keyof T]: T[P] };
}

declare const store: Store<StoredMap>;

// A map that had methods is warned of, and one a class `implements` is
// a value.
interface ApiMap {
  open: Event;
  close(): void;
}

declare function onApi<K extends keyof ApiMap>(type: K): void;

interface PlugMap {
  open: Event;
}

declare class Plug implements PlugMap {
  open: Event;
}

declare function onPlug<K extends keyof PlugMap>(type: K): void;
