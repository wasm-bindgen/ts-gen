// A lib's enum (LOWERING.md "Lib IRs", CONVENTIONS.md "External types").
// A union alias of the lib is the lib's enum, which the output declares
// itself where no crate declares it: once, at the top level, whichever
// module names it. One over type parameters is the enum at their
// defaults, so a use's arguments are dropped, each with a warning.

declare class Walker {
  // js-sys has a type for this one: `IteratorNext`.
  step(): IteratorResult<string>;
  feed(result: IteratorResult<number>): void;
  style: Intl.DurationFormatStyle;
  // The input's own union of the lib enum's strings is its own enum.
  written: "long" | "short" | "narrow" | "digital";
}

declare function format(
  style: Intl.DurationFormatStyle,
  display?: Intl.DurationFormatDisplayOption,
): void;

declare namespace Clock {
  function style(): Intl.DurationFormatStyle;
}
