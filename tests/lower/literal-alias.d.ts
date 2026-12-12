// An alias of one literal is the enum of it (IR.md §13), in every
// position a value crosses.

// A parameter takes the enum, and an optional one is an overload.
type WakeLockType = "screen";
interface WakeLockSentinel {
  readonly type: WakeLockType;
}
interface WakeLock {
  request(type?: WakeLockType): Promise<WakeLockSentinel>;
  held(type: WakeLockType): boolean;
}

// A property reads and writes the enum, and a required one is a parameter
// of the constructor.
type PublicKeyCredentialType = "public-key";
interface PublicKeyCredentialDescriptor {
  id: ArrayBuffer;
  type: PublicKeyCredentialType;
  hint?: PublicKeyCredentialType;
}

// Beside another type it is a union's arm, an enum nested or its literal.
type AutoKeyword = "auto";
interface Cue {
  line: number | AutoKeyword;
  snap: AutoKeyword | PublicKeyCredentialType;
}

// Nested in another type it is the enum too.
declare function kinds(): WakeLockType[];
declare function later(): Promise<WakeLockType>;
declare function each(callback: (type: WakeLockType) => AutoKeyword): void;

// An alias of the alias is the enum.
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
