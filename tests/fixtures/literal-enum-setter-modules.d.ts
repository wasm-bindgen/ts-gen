//! @ts-gen --export codes --export uses

// A setter takes another module's enum that it reads through a generic
// alias, as the import the property spells.
declare module "codes" {
  export type Code = "x" | "y";
}

declare module "uses" {
  import * as codes from "codes";
  type Maybe<T> = T | null;
  export interface Held {
    code: Maybe<codes.Code> | 1;
  }
}
