//! @ts-gen --lib-name dictionary-polish --export tests/fixtures/dictionary-polish.d.ts

// Generic alias instantiations take short names when the argument fills the
// alias's role, reuse a declaration they are structurally identical to,
// all-optional dictionaries implement `Default`, and literal factories keep
// a builder.

declare global {
  namespace Polish {
    type PartialShapeLike<T extends object> = {
      [P in Exclude<keyof T, "id">]?: T[P] | undefined;
    };

    // Mapping over `keyof` a utility is no declared interface to reuse,
    // and adds only its own dictionary.
    type PartialOmitLike<T extends object> = {
      [P in keyof Omit<T, "id">]?: T[P];
    };

    interface BoxLikeObject {
      id: string;
      width?: number | undefined;
      height: number;
    }

    // Every member already optional, with no `id` to drop:
    // `PartialShapeLike<TimeLikeObject>` is this type.
    interface TimeLikeObject {
      hour?: number | undefined;
      minute?: number | undefined;
    }

    type TimeUnit = "hour" | "minute";
    type PluralizeUnit<T extends "day" | TimeUnit> =
      | T
      | { day: "days"; hour: "hours"; minute: "minutes" }[T];

    interface Options {
      box?: PartialShapeLike<BoxLikeObject>;
      time?: PartialShapeLike<TimeLikeObject>;
      omitted?: PartialOmitLike<BoxLikeObject>;
      unit?: PluralizeUnit<TimeUnit>;
    }

    interface Holder<T> {
      value?: T;
    }

    // A required field of a type parameter that admits `undefined` is an
    // `Option<T>` factory argument, where the setter takes `&T`.
    interface Outcome<T> {
      done: true;
      value: T | undefined;
    }

    interface Transition {
      direction: "next" | "previous";
    }

    // A literal-only type parameter reads at its bound by default. Under
    // `--experimental-generic-mono` it stays generic, each type varying
    // with it an associated type: a child passing it on inherits its
    // parent's members alike, one instantiating its parent derefs to that
    // instantiation, and an alias of one is it. A constraint written as
    // literals is literal-only too, and the parameter alone reads as its
    // argument.
    interface Rounding<U extends "day" | TimeUnit> {
      smallestUnit?: PluralizeUnit<U>;
      largestUnit?: "auto" | PluralizeUnit<U>;
      increment?: number;
    }

    interface Stepped<S extends "hour" | "minute"> extends Rounding<S> {
      step?: S;
    }

    interface MinuteStepping extends Stepped<"minute"> {}

    type HourStepping = Stepped<"hour">;

    // Under mono the parameter is bounded by a trait per family: an
    // interface passing it on through `extends`, even a flattened `Pick`,
    // shares its parent's trait, and one reading a function of it its
    // parent doesn't extends that trait.
    interface Bounded<U extends "day" | TimeUnit> extends Rounding<U> {
      maximumUnit?: "none" | PluralizeUnit<U>;
    }

    interface PickedRounding<U extends "day" | TimeUnit>
      extends Pick<Rounding<U>, "smallestUnit" | "increment"> {}

    interface TimePicking extends PickedRounding<TimeUnit> {}

    // An associated type is named within its family, so another family
    // reading an inline `largestUnit` keeps its own, at the same argument.
    interface Spanning<U extends "hour" | "week"> {
      largestUnit?: "auto" | U;
    }

    interface HourSpanning extends Spanning<"hour"> {}

    // An argument enum is its declaration, not its name: `Spans.Unit` and
    // `Steps.Unit` are two arguments of `Span`.
    namespace Spans {
      type Unit = "hour" | "hours";
      interface Span<U extends Unit | "day"> {
        largestUnit?: "auto" | U;
      }
      interface HourSpan extends Span<Unit> {}
      interface Mid<U extends Unit | "day"> extends Span<U> {}
      interface Spanned<U extends Unit = Unit> {
        largestUnit?: "auto" | U;
      }
    }

    // Through `Mid` too, the argument resolving where it is written.
    namespace Steps {
      type Unit = "day" | "hours";
      interface DaySpan extends Spans.Span<Unit> {}
      interface DaySpan2 extends Spans.Mid<Unit> {}
      // A default resolves where the parent declares it.
      interface AnySpan extends Spans.Spanned {}
    }

    // An interface with methods reads its associated types through the
    // trait too.
    interface Clock<U extends TimeUnit> {
      now(): PluralizeUnit<U>;
    }

    interface Rounder {
      round(options: Rounding<"day" | TimeUnit>): void;
      roundTime(options: Rounding<TimeUnit>): void;
      roundAgain(options: Rounding<Exclude<"day" | TimeUnit, "day">>): void;
      step(options: Stepped<"hour">): void;
      bound(options: Bounded<"day" | "hour">): void;
      clock(): Clock<"hour">;
      // An overload taking an instantiation is named for the generic base.
      snap(to: PluralizeUnit<TimeUnit>): void;
      snap(to: Rounding<TimeUnit>): void;
      nudge(options: Rounding<TimeUnit>): void;
      nudge(options: Rounding<"hour">): void;
    }

    // An interface merged into a class erases its literal-only parameter,
    // and the class's instantiations are the class.
    interface Gauge<S extends "low" | "high"> {
      level(): S;
    }
    var Gauge: {
      new (): Gauge<"low">;
    };

    // A reference in a type the parse can't evaluate keeps its literal
    // arguments, ahead of a defaulted parameter too, and so does a
    // variable's construct signature.
    interface Defaulted<S extends "a" | "b", T = Approximate> {
      side?: S;
      extra?: T;
    }
    interface Approximate {
      fuzzy<T>(options: Rounding<"hour"> | keyof T): void;
      defaulted<T>(options: Defaulted<"a"> | keyof T): void;
    }
    // The enum of `builder` is `Plan`'s own, beside the dictionary's builder.
    interface Plan {
      builder?: "make" | "ninja";
      jobs?: number;
    }
    type Maker = Approximate;
    const Maker: {
      new (options: Rounding<"hour">): Approximate;
    };
  }
}

export {};
