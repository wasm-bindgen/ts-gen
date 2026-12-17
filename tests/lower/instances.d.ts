// An interface that declares a property of a literal type is told from
// another object by it. Its `instance` is that property on the first
// parent a value can be tested as: a class, or an interface with an
// `instance`. A union of such interfaces is then discriminated, and
// beside the class it narrows the interface is tested first. A property
// of several literals makes an alternative of each. An optional property,
// or one of no literal, tests nothing, but for a required one an
// interface adds to what it extends, which it is told from by having it.

interface Ok {
  readonly kind: "ok";
  value: string;
}
interface Fail {
  readonly kind: "fail";
  reason: string;
}
interface Pending {
  readonly kind: "queued" | "running";
  readonly done: false;
}
/** Told from the `Fail` it extends by the `code` it adds. */
interface Fatal extends Fail {
  code: number;
}
/** No literal a value must have: any object. */
interface Plain {
  kind?: "plain";
  label: string;
}
declare class Shape {
  readonly sides: number;
}
interface Square extends Shape {
  readonly sides: 4;
}

/** A discriminated union is one dictionary, tested by each branch. */
type Reply = { ok: true; value: string } | { ok: false; error: string };

declare function reply(): Reply;
declare function result(): Ok | Fail;
declare function poll(): Ok | Pending | Plain;
declare function fatal(): Ok | Fatal;
declare function shape(): Shape | Square;
declare function send(outcome: Ok | Fail): void;
