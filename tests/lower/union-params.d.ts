//! @ts-gen --provides Handler

// A union parameter is one payload enum, named for a named union, also
// beside `null`, and for its arms otherwise. It's `union`, to expand, but
// for a named one of primitives and classes without type parameters,
// passed whole. A union the bridge can't tell apart is only a named one's
// enum, and an anonymous one expands into overloads, as an export's union
// always does where it can't.

declare class Blob {}
declare class Stream {}
interface Chunk {
  size: number;
}
interface Part {
  name: string;
}
type Body = string | Blob | Stream;
type Piece = Chunk | Part;
declare function send(body: Body): void;
declare function sendMaybe(body?: Body | null): void;
declare function sendAny(body: string | Blob): void;
declare function sendPiece(piece: Piece): void;

// An alias of an alias, and a union the alias already holds, are the
// alias. A generic alias is named for the arguments its union reads.
type Payload = Body;
type Wrapped<T = Chunk> = T | Part;
type Tagged<M = unknown> = Blob | Stream;
declare function sendPayload(body: Payload): void;
declare function sendLoose(body: Body | string): void;
declare function wrapDefault(w: Wrapped): void;
declare function wrapBlob(w: Wrapped<Blob>): void;
declare function tagged(t: Tagged<string>): void;
interface Handler {
  receive(body: Body): void;
  take(piece: Piece): void;
}

// `Exclude` filters a union alias's values, and passes an object whole.
type Value = string | number | string[];
declare function scalar(v: Exclude<Value, string[]> | null): void;
// What it leaves of `Body | number` is `Body`'s enum, as a union
// parameter.
declare function sendRest(body: Exclude<Body | number, number>): void;
interface Settings { id: string; cache?: boolean }
type Universal = Exclude<Settings, "id"> & { extra?: string };
declare function configure(s: Universal): void;

// A property is written as the enum it reads as, the one named for the
// `Exclude`, though an anonymous union of the same members came first.
declare function compare(operand: string | number | boolean): void;
type Scalar = string | number | boolean | string[];
interface Filter {
  eq?: Exclude<Scalar, string[]> | null;
  ne?: Exclude<Scalar, string[]>;
}

// An `Exclude` spelled as another, over other members, is its own enum.
declare namespace Flag {
  type Value = string | boolean | string[];
}
interface Flagged {
  flag?: Exclude<Flag.Value, string[]>;
}
declare function flagged(flag: Exclude<Flag.Value, string[]>): void;

// `ArrayBuffer` beside `ArrayBufferView` is a `buffer`, whatever else the
// union holds and however it's named. As a type argument the two stay an
// enum. `{@slice view}` writes it by arm, beside its view, the one a
// `u8[]` arm has.
type BufferSource = ArrayBufferView | ArrayBuffer;
declare class Box<T> {
  value: T;
}
declare function digest(data: BufferSource): ArrayBuffer;
declare function store(key: string, value: string | ArrayBuffer | ArrayBufferView): void;
declare function storeBlob(value: Blob | BufferSource | string): void;
declare function load(): ArrayBuffer | ArrayBufferView | null;
declare function loadText(): BufferSource | string;
declare function join(parts: BufferSource[]): Promise<BufferSource>;
declare function boxed(): Box<BufferSource>;
/** @param data {@slice view} */
declare function hash(data: BufferSource): void;
/** @param data {@slice view} */
declare function hashText(data: string | BufferSource): void;
/** @param data {@slice view} */
declare function hashBytes(data: BufferSource | Uint8Array): void;
interface Frame {
  payload: ArrayBuffer | ArrayBufferView;
  tag?: ArrayBufferView | ArrayBuffer | string;
}
