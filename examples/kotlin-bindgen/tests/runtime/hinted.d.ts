// Lowered by the producer into the probe's IR: a `{@slice view}`
// parameter the callee writes into.

/** @param buf {@slice view} filled with random bytes */
declare function random(buf: Uint8Array<ArrayBuffer>): void;
