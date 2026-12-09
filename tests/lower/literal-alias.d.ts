// A literal type is a key, never a value's type (IR.md §13), so an alias
// of one string literal declares nothing: each use is the literal in its
// place, as it is written out.

// A parameter is a constant of the call, and an optional one an overload.
type WakeLockType = "screen";
interface WakeLockSentinel {
  readonly type: WakeLockType;
}
interface WakeLock {
  request(type?: WakeLockType): Promise<WakeLockSentinel>;
  held(type: WakeLockType): boolean;
}

// A property reads as its primitive, and is written by a constant setter.
// A required one is a constant of the constructor's fill.
type PublicKeyCredentialType = "public-key";
interface PublicKeyCredentialDescriptor {
  id: ArrayBuffer;
  type: PublicKeyCredentialType;
  hint?: PublicKeyCredentialType;
}

// Beside another type it is a union's arm.
type AutoKeyword = "auto";
interface Cue {
  line: number | AutoKeyword;
  snap: AutoKeyword | PublicKeyCredentialType;
}

// Nested in another type it is its primitive.
declare function kinds(): WakeLockType[];
declare function later(): Promise<WakeLockType>;
declare function each(callback: (type: WakeLockType) => AutoKeyword): void;

// An alias of the alias is the literal too.
type Lock = WakeLockType;
declare function lock(type: Lock): Lock;

// As a literal-only type parameter's argument it stays an enum of one
// arm, which the parameter's bound and the rows of its associated types
// name.
type Hour = "hour";
type Minute = "minute";
interface Rounding<U extends Hour | Minute> {
  smallest?: U;
}
declare function toHour(options: Rounding<Hour>): void;
declare function toMinute(options: Rounding<"minute">): void;
type Hourly = Hour;
declare function toHourly(options: Rounding<Hourly>): void;

// A TypeScript `enum` of one member is the enum the source declares.
declare enum Only {
  One = "one",
}
declare function only(value: Only): Only;
