// An inline union of literals beside an empty reads as its enum in the
// empty's carrier. Where the literals are a declared alias's (`c` as `a`)
// the enum is the alias's; otherwise it is named by its literals (`d`).

type L = "low" | "medium" | "high";
interface O {
  a: L | null;
  c: "low" | "medium" | "high" | null;
  d: "low" | "medium" | null;
}
