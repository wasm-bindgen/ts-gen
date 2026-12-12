declare class Workflow {
  createBatch(batch: string[]): void;
}
//! @added
interface Workflow {
  createBatch(batch: string[], options: object): void;
  create(id: string): void;
}
