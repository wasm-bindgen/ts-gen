//! @ts-gen --annotate tests/fixtures/side/features.d.ts
//! @ts-gen --attr tail=feature(tail),Tail.size=feature(sized)
//! @ts-gen --cargo-features features.toml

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

// A namespace's feature is on the namespace alone, which covers what it
// declares.
/** @tw-feature d1 */
declare namespace D1 {
  interface Db {
    run(sql: string): void;
  }
  function open(): Db;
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
}
/** @tw-feature cache */
declare namespace Cache {
  function open(name: string): Cache;
}

// Features stated outside the declarations: `Tail`, `Tail.flush` and
// `TailEvent` by the side file, `tail` and `Tail.size` by `--attr`.
interface Tail {
  flush(): void;
  readonly size: number;
}
type TailEvent = "log" | "trace";
declare function tail(event: TailEvent): Tail;
