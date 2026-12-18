// Two interfaces of a union that share a discriminator's literals, as
// workers-types declares `ResponseInputItemMessage` and `EasyInputMessage`
// in `ResponseInputItem`. The one of fewer literals is tested first, and
// would take each value of the other that has one of them, so its arm is
// told from the other's by the kind of value a property holds.
// Exercised against real JS in the integration tests.

interface InputPart {
  readonly text: string;
}

interface InputMessage {
  readonly role: "user" | "system";
  readonly content: InputPart[];
  readonly status?: string;
}

interface EasyMessage {
  readonly role: "user" | "system" | "assistant";
  readonly content: string | InputPart[];
}

// Each is told from those after it by what `value` holds: a boolean, a
// number and a bigint. The last takes what is left.
interface Flag {
  readonly tag: "a";
  readonly value: boolean;
}

interface Size {
  readonly tag: "a" | "b";
  readonly value: number;
}

interface Big {
  readonly tag: "a" | "b" | "c";
  readonly value: bigint;
}

interface Label {
  readonly tag: "a" | "b" | "c" | "d";
  readonly value: string;
}

// Told by a property the later one doesn't declare.
interface Titled {
  readonly kind: "note";
  readonly title: string;
}

interface Counted {
  readonly kind: "note" | "tally";
  readonly count: number;
}

// No property tells the two apart, as both hold a string: the first takes
// each `mail` of the second, which is warned of.
interface Signed {
  readonly kind: "mail";
  readonly by: string;
}

interface Posted {
  readonly kind: "mail" | "card";
  readonly by: string;
}

// An accessor whose setter takes more than its getter gives is two
// methods, and its getter still reads the property that tells the arm.
interface Draft {
  readonly kind: "draft";
  get title(): string;
  set title(value: string | number);
}

interface Sheet {
  readonly kind: "draft" | "sheet";
  readonly title: number;
}

declare abstract class Inbox {
  next(key: string): InputMessage | EasyMessage;
  // Written the other way round, the arms are tested the same.
  last(key: string): EasyMessage | InputMessage;
  find(key: string): InputMessage | EasyMessage | null;
  load(key: string): Promise<InputMessage | EasyMessage>;
  all(): (InputMessage | EasyMessage)[];
  // Written, each arm is passed as it is.
  send(item: InputMessage | EasyMessage): string;
  value(key: string): Flag | Size | Big | Label;
  note(key: string): Titled | Counted;
  mail(key: string): Signed | Posted;
  draft(key: string): Draft | Sheet;
}

declare function inbox(): Inbox;
