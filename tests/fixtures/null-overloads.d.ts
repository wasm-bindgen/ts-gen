// Two overloads that differ only by `| null` bind as the wider one alone
// does: the value arm and a `null` arm.

declare class A {}
declare function p1(a: A | null): void;
declare function p1(a: A): void;
