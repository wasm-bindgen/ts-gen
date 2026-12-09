ir 1;

// A union of two union aliases: `Day` (a class, in the second) is tested
// before `ZonedFields` (any object, in the first).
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

type DayLike = Day | Zoned | DayFields | str;
type ZonedLike = Zoned | ZonedFields | str;
type ZonedLikeOrDayLike = ZonedLike | DayLike;

// A union of literal aliases lists their literals, so an enum that holds
// one as an arm of its own stays declared.
enum Level {
  @js("low") Low;
  @js("high") High;
}
enum LevelOrOff {
  Level(Level);
  @js("off") Off;
  @js("low") Low;
}

relativeTo(): ZonedLike | (Day | Zoned | DayFields | str);
level(): LevelOrOff;
