// Lowered by the producer into the probe's IR: a `{@slice mut view}`
// parameter the callee writes into.

/** @param buf {@slice mut view} filled with random bytes */
declare function random(buf: Uint8Array<ArrayBuffer>): void;
