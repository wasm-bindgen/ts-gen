// The enum an `Exclude` leaves, in a namespace and at the root: each
// place has its own of one name, and the namespace's is read as the
// root's is, which it shares.
type Grade = 0 | 1 | 2 | "auto";

declare namespace Inner {
  type Value = string | number | string[];

  function grade(g: Exclude<Grade, "auto">): Exclude<Grade, "auto">;
  class Dial {
    constructor(g: Exclude<Grade, "auto">);
    turn(g: Exclude<Grade, "auto">): void;
    static start: Exclude<Grade, "auto">;
  }
  interface Graded {
    grade: Exclude<Grade, "auto">;
  }

  function value(v: Exclude<Value, string[]>): void;
  interface Valued {
    value: Exclude<Value, string[]>;
  }
}

declare function grade(g: Exclude<Grade, "auto">): Exclude<Grade, "auto">;
interface Graded {
  grade: Exclude<Grade, "auto">;
}
declare function value(v: Exclude<Inner.Value, string[]>): void;

// One of that name over other members is another enum, named by its
// namespace too.
declare namespace Fine {
  namespace Scale {
    type Grade = 0 | 5 | 10 | "auto";
  }
  function grade(g: Exclude<Scale.Grade, "auto">): Exclude<Scale.Grade, "auto">;
  interface Graded {
    grade: Exclude<Scale.Grade, "auto">;
  }
}

// So is one spelled as the root's is, over a namespace's own alias of
// the root's name: each place reads its own alias.
type Level = 0 | 1 | "top";
declare function level(l: Exclude<Level, "top">): Exclude<Level, "top">;
interface Levelled {
  level: Exclude<Level, "top">;
}
declare namespace Steep {
  type Level = 0 | 7 | "top";
  function level(l: Exclude<Level, "top">): Exclude<Level, "top">;
  interface Levelled {
    level: Exclude<Level, "top">;
  }
}

// A name is one enum's: the root's, else the first place's. Another
// place's of that name, over other members, is named by its path, with
// the number it has there.
declare namespace Coarse {
  namespace Scale {
    type Grade = 0 | 50 | "auto";
  }
  namespace Wide {
    type Grade = 0 | 100 | "auto";
  }
  function grade(): Exclude<Scale.Grade, "auto">;
  function wide(): Exclude<Wide.Grade, "auto">;
}
declare namespace Mixed {
  namespace Scale {
    type Grade = 0 | 9 | "auto";
  }
  function grade(): Exclude<Scale.Grade, "auto">;
  function root(): Exclude<Grade, "auto">;
  interface Graded {
    grade: Exclude<Grade, "auto">;
  }
}

// With no root enum of the name, the first place has it. Each place
// reads its own alias, though both spell the `Exclude` alike.
declare namespace Near {
  type Range = 0 | 1 | "any";
  function range(r: Exclude<Range, "any">): Exclude<Range, "any">;
}
declare namespace Far {
  type Range = 0 | 9 | "any";
  function range(r: Exclude<Range, "any">): Exclude<Range, "any">;
  interface Ranged {
    range: Exclude<Range, "any">;
  }
}

// A path that spells a name another enum or a declaration has is
// numbered past it.
declare namespace Fi {
  namespace ne {
    namespace Scale {
      type Grade = 0 | 3 | "auto";
    }
    function grade(): Exclude<Scale.Grade, "auto">;
    interface Graded {
      grade: Exclude<Scale.Grade, "auto">;
    }
  }
}
interface DeepExcludeGradeAuto {
  depth: number;
}
declare namespace Deep {
  namespace Scale {
    type Grade = 0 | 4 | "auto";
  }
  function grade(): Exclude<Scale.Grade, "auto">;
}

// A root declaration of the enum's name is none of the enum's, and
// leaves it its path too.
type Speed = 0 | 1 | "max";
interface ExcludeSpeedMax {
  limit: number;
}
declare namespace Engine {
  interface Geared {
    gear: Exclude<Speed, "max">;
  }
}
type Pace = 0 | 2 | "max";
type ExcludePaceMax = "slow" | "fast";
declare function pace(): ExcludePaceMax;
declare namespace Runner {
  interface Paced {
    pace: Exclude<Pace, "max">;
  }
}

// One of that name over other members in the same place is numbered:
// a parameter of each takes its own members.
declare namespace Other {
  type Value = string | boolean | string[];
}
declare function other(v: Exclude<Other.Value, string[]>): void;

// Literals it leaves beside a boolean are read as the utility's enum,
// though a write, of an enum of its own that Rust skips as it always
// has, comes first.
type Tone = "soft" | "loud" | true | "off";
declare function tone(t: Exclude<Tone, "off">): void;
declare function toned(): Exclude<Tone, "off">;
