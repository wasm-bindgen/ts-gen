// `unknown` beside an empty is still the top type, inside another type as
// at the top: it stays a bare `JsValue`, as a lone `any` or `unknown`
// parameter admitting `undefined` does.

declare class Box<T> {}
declare function u1(): Promise<unknown | null>;
declare function u2(): (unknown | null)[];
declare function u3(): Box<unknown | null>;
declare function u4(cb: (x: unknown | null) => void): void;
declare function u5(cb: () => unknown | null): void;
declare function p1(x: any | undefined): void;
declare function p2(x: unknown | null | undefined): void;
