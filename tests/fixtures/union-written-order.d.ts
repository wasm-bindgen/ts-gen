// Fixture: a union's enum lists its variants in the order the union is
// written, so the same members written in another order are another enum.

declare class Item {
  readonly id: number;
}

type Size = "auto" | Item;
type Count = number | Item;

interface Layout {
  /** The alias's own order. */
  readonly size: Size;
  /** Another order than the alias's is an enum of its own. */
  readonly swapped: Item | "auto";
  /** Two uses of one order share it, spelled by its variants. */
  readonly again: Item | "auto";
  readonly count: Count;
  /**
   * A number literal beside `number` is an arm of an open set, so this is
   * `1`, `Item` and every other number, and not `Count`.
   */
  readonly counted: 1 | Item | number;
  /** Literals of more than one kind are each a variant of their literal, in the order written. */
  readonly width: 2 | 4 | "auto";
}
