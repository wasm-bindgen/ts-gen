// An interface read in a union with what it extends, as workers-types
// declares `R2Bucket#get(): Promise<R2ObjectBody | R2Object | null>`.
// Every value of the interface is one of what it extends, so it is told
// from that by the required properties it adds, and is tested first.
// Exercised against real JS in the integration tests, where `Parcel` is a
// class of the runtime and `Pallet` an interface, any object.

declare abstract class Parcel {
  readonly key: string;
  readonly size: number;
}

interface ParcelBody extends Parcel {
  readonly body: string;
  readonly bodyUsed: boolean;
  // Neither is required, so a value isn't tested for them.
  readonly note?: string;
  readonly range: string | null;
  text(): string;
}

// An interface that extends one with no test: `Pallet` is any object, and
// `PalletBody` one with a `body` and a `bodyUsed`.
interface Pallet {
  readonly key: string;
  readonly size: number;
}

interface PalletBody extends Pallet {
  readonly body: string;
  readonly bodyUsed: boolean;
  text(): string;
}

// Adds nothing a value can be tested for: it can't be told from its class,
// which is warned of.
interface ParcelNote extends Parcel {
  readonly note?: string;
}

// An interface told by a property of a literal type, as TypeScript narrows
// a union.
interface Sent {
  readonly status: "sent";
  readonly at: number;
}

interface Lost {
  readonly status: "lost";
  readonly reason: string;
}

// A class of another kind with the properties `ParcelBody` adds, as a
// `Response` has a `body` and a `bodyUsed`: read beside the interface, its
// arm is tested first.
declare class Reply {
  readonly body: string;
  readonly bodyUsed: boolean;
  readonly status: number;
}

// Told by properties an array, a function, a promise or a typed array has
// too, each of which is tested ahead of it.
interface ParcelRow extends Parcel {
  readonly length: number;
}

interface ParcelCall extends Parcel {
  readonly name: string;
  readonly length: number;
}

interface ParcelLater extends Parcel {
  readonly then: number;
}

interface ParcelBytes extends Parcel {
  readonly byteLength: number;
}

// A property named as a literal is written.
interface ParcelFlag extends Parcel {
  readonly true: boolean;
}

// A class that extends a standard one, and an interface told by a literal
// among its instances.
declare class ParcelError extends Error {
  readonly code: number;
}

interface ParcelDenied extends ParcelError {
  readonly reason: "denied";
}

declare abstract class Depot {
  get(key: string): ParcelBody | Parcel | null;
  // Written the other way round, the interface is still tested first.
  head(key: string): Parcel | ParcelBody;
  fetch(key: string): Promise<ParcelBody | Parcel | null>;
  // A primitive arm beside the two.
  find(key: string): ParcelBody | Parcel | string;
  load(key: string): Promise<PalletBody | Pallet | null>;
  // Written the other way round, as `head` is.
  peek(key: string): Pallet | PalletBody;
  note(key: string): ParcelNote | Parcel;
  track(key: string): Sent | Lost;
  // Interfaces told by a literal stay ahead of a class beside them, as written.
  trace(key: string): Sent | Lost | Parcel | number;
  // The interface is written first, and tested after the other arm.
  reply(key: string): ParcelBody | Reply;
  row(key: string): ParcelRow | string[];
  call(key: string): ParcelCall | (() => string);
  later(key: string): ParcelLater | Promise<string>;
  bytes(key: string): ParcelBytes | Uint8Array;
  // And still ahead of the class its own values are of.
  buffer(key: string): ParcelBytes | ArrayBuffer | Parcel;
  flag(key: string): ParcelFlag | Parcel;
  // A subclass stays ahead of the class it extends, whose arm takes its
  // values too.
  failed(key: string): ParcelDenied | ParcelError | Error;
}

declare function depot(): Depot;
