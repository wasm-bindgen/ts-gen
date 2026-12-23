// Test fixture for Phase 1 fixes:
// - Numeric enums with negative values (1.1)
// - Multiple extends (1.2)
// - Heritage dotted paths (1.3)
// - Derived name collision (1.4)
// - Member dedup after merge (1.5)

// 1.1: Numeric enum with negative values → should use #[repr(i32)]
declare enum SignedEnum {
  Negative = -1,
  Zero = 0,
  Positive = 1,
}

// 1.1: Numeric enum with only positive values → should use #[repr(u32)]
declare enum UnsignedEnum {
  A = 0,
  B = 1,
  C = 2,
}

// 1.1: Const enum auto-incrementing from negative
declare const enum AutoIncrement {
  Start = -2,
  // auto-incremented to -1
  Next,
  // auto-incremented to 0
  Last,
}

// 1.2: Interface extending multiple parents
interface EventTarget {
  addEventListener(type: string, listener: Function): void;
}

interface Serializable {
  toJSON(): any;
}

interface EventEmitter extends EventTarget, Serializable {
  emit(event: string): boolean;
}

// 1.3: Namespace with dotted heritage path
declare namespace NodeJS {
  interface EventEmitter {
    on(event: string, listener: Function): this;
  }
}

// 1.3: Class extending a dotted namespace path
declare class Stream extends NodeJS.EventEmitter {
  pipe(destination: Stream): Stream;
}

// 1.4: derived name collision — class has both `load` and `load_promise`;
// the declared `load_promise` keeps its name
declare class Counter {
  load(): Promise<number>;
  load_promise(): number;
  reset(): void;
}

// 1.5: Member merge — two interface blocks with overlapping members
interface Duplex {
  read(): any;
  write(data: string): boolean;
}

interface Duplex {
  // A further overload of write, alongside the first block's
  write(data: ArrayBuffer): boolean;
  end(): void;
}

// 1.6: Namespace with interface, variable, and dictionary — all should get js_namespace
declare namespace Intl {
  interface Collator {
    compare(a: string, b: string): number;
  }

  interface CollatorOptions {
    usage?: string;
    sensitivity?: string;
  }

  const defaultLocale: string;
}
