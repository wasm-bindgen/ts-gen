// A setter over a literal enum and more literals takes the one enum of
// them all, which is what the IR reads such a property as.
type Code = "a" | "b";

declare class Coded {
  get code(): Code;
  set code(value: Code | "z");
}

// A literal the enum already holds adds nothing to it: the setter keeps
// the enum beside the literal. The getter is skipped, as it was before
// the setter took the merged enum.
interface Repeated {
  code: Code | "a";
}

// The same where another enum has those literals too, which is then the
// one the IR reads the property as.
type Pitch = "low" | "mid";
type Tone = "low" | "mid";
interface Twinned {
  tone: Tone | "low";
}

// An alias of the enum is the enum: the setter takes the one enum of its
// literals, and a factory passes that enum's variant.
type Alias = Code;
interface Aliased {
  code: Alias | "a";
}

// So is a namespace's alias of its own enum, of a name the root has too.
declare namespace Inner {
  type Code = "x" | "y";
  type Alias = Code;
  interface Aliased {
    code: Alias | "x";
  }
  class Kept {
    code: Alias | "x";
    static last: Alias | "y";
  }

  // The enum keeps its name through a generic alias, where the setter
  // takes it beside a number: also beside `null`, as an optional or a
  // static property, and beside one more literal.
  type Box<T> = T;
  type Maybe<T> = T | null;
  interface Boxed {
    code: Box<Code> | 1;
    maybe: Maybe<Code> | 1;
    last?: Box<Code> | 1;
    more?: Box<Code> | "z" | 1;
  }
  class Held {
    code: Box<Code> | 1;
    static last: Maybe<Code> | 2;
  }
}

// A nested namespace's enum, of a name a root namespace has too, is the
// path the property spells.
declare namespace Deep {
  type Code = "p" | "q";
}
declare namespace Inner {
  namespace Deep {
    type Code = "r" | "s";
  }
  interface Nested {
    code: Box<Deep.Code> | 1;
  }
}
