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

// Told by a literal, in a test that doesn't name the class it extends
// through `ParcelNote`: each of its values is still a `Parcel`.
interface ParcelSigned extends ParcelNote {
  readonly kind: "signed";
}

// Extends a class and an interface with a test, and has the interface's:
// the class written ahead of it doesn't hide it.
interface ParcelSent extends Parcel, Sent {}

interface ParcelStamped extends ParcelSent {
  readonly stamp: string;
}

// A union of object types that two properties tell apart: its test is
// an alternative for each, as no one object type takes both.
type Verdict =
  | { readonly ok: true; readonly code: 0 }
  | { readonly ok: false; readonly code: -1 };

// A class of a namespace heads a test by its path, and the literals of
// the one property that tells its interface are one type.
declare namespace store {
  class Crate {
    readonly key: string;
  }
}

interface CrateSealed extends store.Crate {
  readonly seal: "wax" | "lead";
}

// Shares a literal with `CrateSealed`, whose arm it is told from by the
// list it holds.
interface CrateListed extends store.Crate {
  readonly seal: "wax";
  readonly contents: string[];
}

// Properties whose names are no identifiers in Rust.
interface Tagged {
  readonly $ref: "tag";
  readonly _: 1;
  readonly "ünï": "é";
}

// Narrows the tag of the interface it extends: its test is that
// interface's with its own literal, and the alternative of the other
// literal, which asks the tag to be two things, is no part of it.
interface Graded {
  readonly grade: "pass" | "fail";
}

interface Passed extends Graded {
  readonly grade: "pass";
  readonly score: number;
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
  // The class is written first, and the interface told by a literal is
  // tested ahead of it: its arm would never be read after the class's.
  signed(key: string): Parcel | ParcelSigned;
  // Each is tested ahead of what it extends.
  stamped(key: string): Parcel | ParcelSent | ParcelStamped;
  // A buffer is tested ahead of the interface, and the interface ahead of
  // its class, however the three are written.
  view(key: string): Parcel | ArrayBuffer | ArrayBufferView | ParcelBytes;
  window(key: string): ParcelBytes | ArrayBuffer | ArrayBufferView | Parcel;
  chunk(key: string): ArrayBuffer | ArrayBufferView | Parcel | ParcelBytes;
  verdict(key: string): Verdict | Parcel;
  sealed(key: string): CrateSealed | store.Crate;
  listed(key: string): CrateListed | CrateSealed | store.Crate;
  tagged(key: string): Tagged | Parcel;
  graded(key: string): Passed | Graded;
}

declare function depot(): Depot;
