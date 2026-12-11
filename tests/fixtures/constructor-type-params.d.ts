// `declare var X: { new <T>(…): X<T> }` merged with `interface X<T>`:
// the construct signature's own `<T>` binds the class parameter of the
// same name, and the interface's body scope (where `T` is declared)
// carries over to the merged class so member types resolve. A named
// constructor interface (`Slot`) behaves the same.
//
// A constructor whose arguments leave a class parameter open returns it at
// its default (`Holder::new()`), beside a `_typed` twin binding every
// class parameter (`Holder::<Value>::new_typed()`).

interface Holder<Value = unknown> {
  readonly value?: Value;
  reset(): Holder<Value>;
}

declare var Holder: {
  prototype: Holder;
  new <Value = unknown>(initial?: Value): Holder<Value>;
};

interface Pair<A, B> {
  readonly first: A;
  readonly second: B;
}

declare var Pair: {
  prototype: Pair<unknown, unknown>;
  new <A, B>(first: A, second: B): Pair<A, B>;
  swap<A, B>(pair: Pair<A, B>): Pair<B, A>;
};

interface Slot<T = string> {
  value: T;
}

interface SlotConstructor {
  new <T>(value: T): Slot<T>;
  readonly prototype: Slot;
}

declare var Slot: SlotConstructor;

declare class Channel<I = string, O = I> {
  constructor(capacity?: number);
  constructor(source: I, capacity: number);
  send(item: I): O;
}

// A constructor variable with no instance interface is a class of its own,
// which has no type parameters: the signature's `<T>` reads as it does in
// the constructor wherever the result names it, in the parent or in an
// inline instance's members.
declare const Sealed: { new <T>(value: T): Slot<T> };
declare const Boxed: {
  new <T extends Channel>(value: T): { readonly value: T };
};
