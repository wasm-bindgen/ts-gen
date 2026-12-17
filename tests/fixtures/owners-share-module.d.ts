// Owners whose names differ only in case share one Rust module, where
// their enums of one name are numbered. A module spelled as a type
// beside it is numbered too.
interface Connect {
  address: string | number;
  port: number | string;
}
declare function connect(address: string | boolean): string | number;
declare function Listen(port: number | string): void;
interface listen {
  port: number | boolean;
}
