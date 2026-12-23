// Doc comments: JSDoc tags render as Markdown, a property's setter shares
// its getter's doc, and a field of a nested inline object type keeps its
// own doc on the dictionary made of it. A made-up declaration says where
// its type is written.

interface Options {
  /**
   * Which backend to use.
   * @default "vector"
   * @example "hybrid"
   * @see https://example.com/backends
   */
  backend?: string;
  /** @deprecated Use {@link backend} instead. */
  index?: string;
  /** Retrieval settings. */
  retrieval?: {
    /** How many results to return. */
    limit?: number;
    /** Score filters. */
    filters?: {
      /** The lowest score kept. */
      min?: number;
    };
  };
}

declare class Search {
  run(options: Options): void;
  query(input: { /** The text searched for. */ text: string }): void;
}

// A field's union is a value of the field, though the object constructor
// made up for `Log` takes it first.
interface Log {
  readonly level: "debug" | "error";
}

// A written constructor's union is an argument of `new Stream`.
declare class Stream {
  constructor(format: "gzip" | "deflate");
}
