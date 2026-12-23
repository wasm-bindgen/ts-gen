//! @ts-gen --lib-name mixins --export mixins
// A class has one prototype chain, and an interface none: TypeScript
// writes both as `extends`. The class a class extends is the first of
// its parents that is one, and the rest it implements, their members its
// own. Exercised against a real JS module in the integration tests.

// A mixin: its members are installed on each class that includes it.
export interface Clickable {
  /** @throws {RangeError} */
  click(times?: number): number;
  onclick: ((count: number) => void) | null;
  on(event: "click", times: number): string;
  on(event: string): string;
}

export interface Labelled<T> {
  label: T;
  describe(): string;
  relabel(label: T): this;
}

// A mixin over a mixin.
export interface Titled extends Labelled<string> {
  readonly title: string;
}

export interface Hoverable {
  describe(): string;
  hover(): boolean;
}

export declare class Widget {
  constructor(id: string);
  readonly id: string;
}

// A class declaration's parent is its class, and those of the interface
// merged into it are mixins.
export declare class Button extends Widget {
  constructor(id: string);
}
export interface Button extends Clickable, Titled {}

// A second class of the same mixin, at another argument. Its own
// `describe` is the one it has.
export interface Link extends Widget, Clickable, Labelled<number> {
  readonly href: string;
  describe(): string;
}
export declare const Link: { prototype: Link; new (href: string): Link };

// The first parent is a mixin: the class is `Widget`.
export interface Toggle extends Clickable, Widget {
  readonly checked: boolean;
}
export declare const Toggle: { prototype: Toggle; new (id: string): Toggle };

// No parent is a class.
export interface Surface extends Clickable, Labelled<string> {}
export declare const Surface: { prototype: Surface; new (): Surface };

// What the class it extends implements, it has by that class.
export interface IconButton extends Button, Clickable, Hoverable {
  readonly icon: string;
}
export declare const IconButton: {
  prototype: IconButton;
  new (id: string, icon: string): IconButton;
};

// Two mixins of one member: the first to name it gives it.
export interface Chip extends Widget, Labelled<string>, Hoverable {}
export declare const Chip: { prototype: Chip; new (id: string): Chip };

// The chain of ancestors ends at a class whose parents the input doesn't
// state: what `RangeError` extends is its own crate's to say.
export declare class ClickError extends RangeError {
  constructor(clicks: number);
  readonly clicks: number;
}

export declare function clicks(target: Clickable): number;
