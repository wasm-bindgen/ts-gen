ir 1;

// An enum of two enums tests the first's arms, then the second's:
// `ZonedFields` (any object, in the first) takes a `Day` (a class, in the
// second).
class Zoned {
  get zone(): str;
}
class Day {
  get day(): f64;
}
interface ZonedFields {
  get zone(): str;
}
interface DayFields {
  get day(): f64;
}

enum DayLike {
  Day(Day);
  Zoned(Zoned);
  DayFields(DayFields);
  Str(str);
}
enum ZonedLike {
  Zoned(Zoned);
  ZonedFields(ZonedFields);
  Str(str);
}
enum ZonedLikeOrDayLike {
  ZonedLike(ZonedLike);
  DayLike(DayLike);
}

// A literal the nested enum holds too is the nested enum's, which is
// declared first.
enum Level {
  @js("low") Low;
  @js("high") High;
}
enum LevelOrOff {
  Level(Level);
  @js("off") Off;
  @js("low") Low;
}

relativeTo(): ZonedLikeOrDayLike;
level(): LevelOrOff;
