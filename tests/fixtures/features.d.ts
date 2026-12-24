//! @ts-gen --annotate tests/fixtures/side/features.d.ts
//! @ts-gen --attr tail=feature(tail),Tail.size=feature(sized),Store.MAX_KEY=feature(sized)
//! @ts-gen --cargo-features features.toml
//! @ts-gen --error-enum

// `@tw-feature <name>` names a group of API a declaration or a member is
// part of, `@feature("name")` in the IR. Nothing is inferred: a use of a
// featured type has no feature of its own, and the IR states it as it is.

/**
 * A stream.
 * @tw-feature streams
 */
interface Stream {
  read(): string;
}

// A featured parent in another feature.
/** @tw-feature r2 */
interface R2Object extends Stream {
  key: string;
  size: number;
}

// A dictionary.
/** @tw-feature r2 */
interface R2Options {
  prefix?: string;
  limit?: number;
}

/** @tw-feature queues */
declare class Message {
  constructor(id: string);
  readonly id: string;
  // A member naming a type of another feature: as a result, in a union
  // parameter, in a union that is read, as a generic argument.
  body(): R2Object;
  attach(to: R2Object | string): void;
  payload(): R2Object | Message | string;
  all(): Promise<R2Object[]>;
  list(options?: R2Options): string[];
  // An inner feature adds to the outer one.
  /** @tw-feature retries */
  retry(delay: number): void;
  // One overload of two, a property's getter and setter, a static.
  ack(): void;
  /** @tw-feature batch */
  ack(all: boolean): void;
  /**
   * Seconds before redelivery.
   * @tw-feature retries
   */
  delay: number;
  /** @tw-feature batch */
  static of(ids: string[]): Message[];
  // A constant is its class's, and one with a feature adds to it.
  /** The longest an id is. */
  static readonly MAX_ID: 64;
  /**
   * @tw-feature retries
   * @tw-abi u8
   */
  static readonly MAX_RETRIES: 3;
}

// No feature, with a featured parent, and an alias with a featured target.
interface Unfeatured extends R2Object {
  extra: number;
}
type Body = R2Object | string;

/** @tw-feature queues */
type Batch = Message[];

interface Holder<T> {
  value: T;
}
declare function held(): Holder<R2Object>;
// Names two features.
declare function send(m: Message, to: R2Object, body: Body): Batch;

/** @tw-feature d1 */
declare function query(sql: string): string;
/** @tw-feature d1 */
declare const version: string;
// A constant of the top level, with a feature and with none.
/** @tw-feature d1 */
declare const D1_VERSION: 1;
declare const API_VERSION: 2;

// A namespace's feature is on the namespace alone, which covers what it
// declares.
/** @tw-feature d1 */
declare namespace D1 {
  interface Db {
    run(sql: string): void;
  }
  function open(): Db;
  const MAX_PARAMS: 100;
  /** @tw-feature batch */
  const MAX_BATCH: 50;
}

// A keyed member.
interface EventMap {
  message: Message;
  object: R2Object;
  plain: string;
}
declare class Target {
  on<K extends keyof EventMap>(type: K, listener: (event: EventMap[K]) => void): void;
}

/** @tw-feature kv */
declare enum Consistency {
  Strong = "strong",
  Eventual = "eventual",
}
// A constant among an enum's statics is there with the enum.
declare namespace Consistency {
  const LEVELS: 2;
}

// An object of constants is a namespace of them, with the variable's
// feature.
/** @tw-feature kv */
declare var Limits: {
  readonly MAX_KEY: 512;
  /** @tw-feature cache */
  readonly MAX_TTL: 86400;
};

// Merged blocks state the features of each, once.
/** @tw-feature kv */
interface Namespace {
  get(key: string): string;
}
/**
 * @tw-feature cache
 * @tw-feature kv
 */
interface Namespace {
  put(key: string, value: string): void;
}

// A namespace merged into its class leaves its feature on its members.
declare class Cache {
  match(key: string): string;
  static readonly MAX_AGE: 300;
}
/** @tw-feature cache */
declare namespace Cache {
  function open(name: string): Cache;
  const SHARDS: 8;
}

// A class has the members of an interface it implements, each under the
// interface's features and its own. One is beside the class's constant of
// its name, which is under the constant's.
/** @tw-feature streams */
interface Closable {
  close(): void;
  /** @tw-feature retries */
  reopen(): void;
  /** @tw-feature retries */
  readonly ATTEMPTS: 3;
}
/** @tw-feature r2 */
interface R2Upload extends Closable {
  part(n: number): void;
}
declare var R2Upload: {
  prototype: R2Upload;
  new (): R2Upload;
  /** @tw-feature batch */
  readonly ATTEMPTS: 3;
};

// Features stated outside the declarations: `Tail`, `Tail.flush`,
// `Tail.filter`, `TailEvent` and `Store.MAX_VALUE` by the side file,
// `tail`, `Tail.size` and `Store.MAX_KEY` by `--attr`.
interface Tail {
  flush(): void;
  readonly size: number;
  // What the side file's feature of a member is on, too.
  filter(by: { level: "debug" | "error" }): void;
}
type TailEvent = "log" | "trace";
declare function tail(event: TailEvent): Tail;

// What bindings call and no user does: a buffer is read through a helper,
// here by two features, and a `readonly` property is set by the factory
// alone.
/** @tw-feature r2 */
interface R2Body {
  bytes(): ArrayBuffer | ArrayBufferView;
}
/** @tw-feature d1 */
interface D1Blob {
  bytes(): ArrayBuffer | ArrayBufferView;
}
interface Checksums {
  readonly key: string;
  readonly body: R2Body;
}

// The errors of every feature are the arms of the one `--error-enum`.
/** @tw-feature r2 */
declare class R2Error extends Error {
  readonly code: number;
}
/** @tw-feature d1 */
declare class D1Error extends Error {
  readonly code: number;
}
declare class Store {
  /** @throws {R2Error} when the bucket is gone */
  put(key: string): void;
  /** @throws {D1Error | TypeError} on a bad statement */
  run(sql: string): void;
  /** @throws {TypeError} */
  check(): void;
  size(): number;
  static readonly MAX_KEY: 1024;
  static readonly MAX_VALUE: 4096;
}

// What the producer makes up for a type written in place is part of what
// names it, and has the features every use of it is under: the interface
// of an object type, the enum of a union, the dictionary of a utility
// type.
/** @tw-feature queues */
interface Producer {
  // An object in an object, with the enum of its literals.
  send(batch: { messages: { body: string; contentType: "text" | "json" }[] }): void;
  // Under the member's feature too.
  /** @tw-feature retries */
  schedule(options: { delay: number; backoff: "linear" | "exponential" }): void;
  // One dictionary that two members of a feature name.
  /** @tw-feature batch */
  defaults(): Partial<SendOptions>;
  /** @tw-feature batch */
  configure(options: Partial<SendOptions>): void;
}
interface SendOptions {
  delay: number;
  page: Page;
}
interface Page {
  cursor: string;
  size: number;
}
// One that two features name has neither, and one that a use with no
// feature names has none.
/** @tw-feature kv */
interface ListOptions {
  page: Pick<Page, "cursor">;
  size: Pick<Page, "size">;
}
/** @tw-feature cache */
interface PurgeOptions {
  page: Pick<Page, "cursor">;
}
declare function paged(size: Pick<Page, "size">): void;
