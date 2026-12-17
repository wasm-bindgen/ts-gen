// An interface that extends a class, read in a union with it, as
// workers-types declares `R2Bucket#get(): Promise<R2ObjectBody | R2Object | null>`.
// Every value of the interface is an instance of the class, so it is told
// from the class by the required properties it adds, and is tested first.
// Exercised against real JS in the integration tests, where `Parcel` is a
// class of the runtime and `Ghost` is one the runtime never defines, as
// workerd has no `R2Object`.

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

declare abstract class Ghost {
  readonly key: string;
}

interface GhostBody extends Ghost {
  readonly body: string;
  readonly bodyUsed: boolean;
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

declare abstract class Depot {
  get(key: string): ParcelBody | Parcel | null;
  // Written the other way round, the interface is still tested first.
  head(key: string): Parcel | ParcelBody;
  fetch(key: string): Promise<ParcelBody | Parcel | null>;
  // A primitive arm beside the two.
  find(key: string): ParcelBody | Parcel | string;
  ghost(key: string): GhostBody | Ghost | null;
  haunt(key: string): Promise<GhostBody | Ghost | null>;
  note(key: string): ParcelNote | Parcel;
  track(key: string): Sent | Lost;
  // A class beside interfaces that are tested takes what they don't.
  trace(key: string): Sent | Lost | Parcel | number;
}

declare function depot(): Depot;
