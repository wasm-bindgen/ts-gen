//! @ts-gen --lib-name type-param-defaults --export type-param-defaults

// A type parameter's default is the Rust default of its `pub type`. Under
// `--experimental-generic-mono` a `string`, `number` or `boolean` default
// is the native type a written argument is (`String`, `f64`, `bool`), so
// a written `Named<string>` is the bare `Named`, in one binding. Erased,
// the default is the handle (`JsString`), as one naming a class is in both.

export declare class Named<T = string> {
  value: T;
}
export declare class Counted<T = number> {
  value: T;
}
export declare class Flagged<T = boolean> {
  value: T;
}
export declare function named(value: string): Named;
export declare function counted(value: number): Counted;
export declare function flagged(value: boolean): Flagged;

// `extends` names it bare.
export declare class Label extends Named {
  readonly size: number;
}
export declare function label(value: string): Label;

// A written argument equal to the default is left to it; another is kept.
export declare function same(named: Named<string>): Named<string>;
export declare function numbered(value: number): Named<number>;
export declare function double(named: Named<number>): Named<number>;

// A default naming an earlier parameter is read with its argument.
export declare class Pair<A = string, B = A> {
  first: A;
  second: B;
}
export declare function pair(first: string, second: string): Pair;
export declare function numbers(first: number, second: number): Pair<number>;
export declare function mixed(first: string, second: number): Pair<string, number>;

// A default that is a handle type.
export declare class Stamped<T = Date> {
  value: T;
}
export declare function stamped(time: number): Stamped;
export declare function restamp(stamped: Stamped<Date>): Stamped<Date>;

// A dictionary's factory makes the bare name.
export interface Options<T = string> {
  label?: T;
}
export declare function describe(options: Options): string;
