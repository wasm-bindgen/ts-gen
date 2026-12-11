// A dictionary's constructors state what it requires (IR.md §7): each
// required property is a parameter, in declaration order and a parent's
// first, and an optional one stays a setter. One that holds a single
// literal is a constant of the fill, and one that holds no value leaves
// no constructor.

interface Keep {
  a: string;
  b: string | undefined;
  c?: number;
  d: string | null;
}

interface Init {
  status?: number;
}

interface Base {
  id: number;
  note?: string;
}
interface Mid<T> extends Base {
  value: T;
}
interface Leaf extends Mid<string> {
  note: string;
}
// A parent named through an alias is the interface the alias names.
type Middle = Mid<string>;
interface Twig extends Middle {
  tip: boolean;
}

interface Reader {
  mode: "byob";
  size: number;
}

interface Sealed {
  label: string;
  seal: never;
}

// A union is a parameter as the property's setter takes it: its enum, or
// a constructor per overload.
interface Address {
  email: string;
}
interface Email {
  from: string | Address;
  to: string | string[];
  subject: string;
}
interface Cost {
  cost: { per?: number } | { total?: number } | string;
  at: number;
}

// A required property of literals is a parameter of their union, written
// in place or named by an alias, however many there are and whatever
// each would be named.
interface AgentMemoryMessage {
  role: "system" | "user" | "assistant";
  content: string;
  timestamp?: Date;
}
interface Scale {
  by: -1 | 2;
  unit: Size;
}
type Size = "px" | "em";
interface Digit {
  digit: "d0" | "d1" | "d2" | "d3" | "d4" | "d5" | "d6" | "d7" | "d8" | "d9";
}
interface Corner {
  side: "left" | "right";
  edge: "top" | "bottom";
}
interface Sep {
  sep: "a-b" | "a b";
}
// A literal beside other values is its setter's: one parameter, or a
// constant of the overload that passes it.
interface Disposition {
  disposition: "inline" | string;
}
interface Either {
  to: Address | Email | "all";
}
// So is a part of the union its getter reads: some of its literals beside
// one the getter widens, an arm that is an alias, a typed array as its
// copy too, and `null` where it holds nothing else.
interface Mixed {
  mode: true | "x" | "y";
}
interface Sized {
  size: Size | number;
}
interface Bytes {
  bytes: Uint8Array;
}
interface Cleared {
  label: string | null;
  cleared: null | undefined;
}

// `readonly` forbids assigning a property, not filling it: a required
// read-only property is a parameter with a getter and no setter, and an
// optional one is neither.
interface AlarmInvocationInfo {
  readonly isRetry: boolean;
  readonly retryCount: number;
  readonly scheduledTime: number;
}
interface Entry {
  readonly id: string;
  name: string;
  readonly note?: string;
}

// A discriminated union is one interface of its branches' properties,
// with a constructor per branch, named for the literal its discriminant
// holds. Each takes its own branch's required properties, a property the
// branch narrows as that arm and its literals as a parameter, and a branch
// that can't be built has none.
type Disc = { kind: "a"; id: string } | { kind: "b" };
type Attachment =
  | { disposition: "inline"; contentId: string; content: string | ArrayBuffer }
  | { disposition: "attachment"; contentId?: undefined; content: string | ArrayBuffer };
type ReadResult<R = any> = { done: false; value: R } | { done: true; value?: undefined };
type Status = { code: 200; body: string } | { code: 404; reason: string };
type Part =
  | { type: "text"; data: string }
  | { type: "bytes"; data: ArrayBuffer }
  | { type: "none"; data: never };
type Shape = { kind: "a"; level: "low" | "high" } | { kind: "b" };

// An index signature states nothing of what the object is built with:
// the properties beside it are required as any dictionary's, each as it's
// declared and not as the index's value.
interface Open {
  name: string;
  [key: string]: unknown;
}
interface Indexed {
  length: number;
  [index: number]: string;
}
type Req = { messages: string[]; model?: string; [key: string]: unknown };
// A parent with an index signature is a dictionary still: its required
// properties come first, and a constant of the intersection is filled.
type Params = Req & { stream: true };
interface Multi extends Open {
  ids: string[];
}
// A parent that is an index signature alone, `Record` over every string
// or number, adds no property: the dictionary requires its own.
interface Colo extends Record<string, unknown> {
  colo: string;
  asn?: number;
}

// A required property that is no identifier is a parameter named by its
// words, one no property of the dictionary has, and the fill's field is
// still the JS property. A name that would read as a literal is escaped.
interface Header {
  "content-type": string;
}
interface Models {
  "@cf/a-b": string;
  cfAB: number;
  null: boolean;
  "x-id"?: string;
}
type Tag = { "tag-name": "a"; "the id": string } | { "tag-name": "b" };

// What IR.md leaves open is the empty object: a parent whose properties
// the IR doesn't list, a setter that writes what the getter doesn't read,
// and two properties that tell branches apart.
interface Lettered extends Record<"a" | "b", string> {
  c: string;
}
interface Styled {
  get style(): Address;
  set style(text: string);
}
type Tagged = { kind: "a"; type: "x" } | { kind: "b"; type: "y" };
