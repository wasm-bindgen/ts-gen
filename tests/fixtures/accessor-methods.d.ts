// A property is one field: its setter takes what its getter reads, less
// `undefined`. An accessor pair that is no field, a setter of another type
// or one without the getter's `null`, is two methods that read and write
// the JS property.
declare class DOMTokenList {
  add(token: string): void;
}

declare class Node {}

declare class Element {
  // `[PutForwards=value]` in WebIDL: the write sets the list's text.
  get classList(): DOMTokenList;
  set classList(value: string);
  // A read of `null` the setter doesn't take.
  get parent(): Node | null;
  set parent(value: Node);
  // One field, `null` and all.
  get owner(): Node | null;
  set owner(value: Node | null);
  // A wider setter is another type too.
  get title(): string;
  set title(value: string | number);
  static get level(): number;
  static set level(value: string);
  // A method of the name the getter's takes is numbered beside it.
  getTitle(): string;
}
