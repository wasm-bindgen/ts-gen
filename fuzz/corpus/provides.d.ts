// What the worker gives the runtime: its handlers, a Durable Object and
// an RPC entrypoint.

import { WorkerEntrypoint } from "cloudflare:workers";

/** @provides fetch, scheduled, queue */
declare const handler: ExportedHandler<Env>;
export default handler;

export declare class Counter {
  constructor(ctx: DurableObjectState, env: Env);
  fetch(request: Request): Promise<Response>;
  alarm(): Promise<void>;
  webSocketMessage(ws: WebSocket, message: string | ArrayBuffer): Promise<void>;
}

export declare class Greeter extends WorkerEntrypoint<Env> {
  constructor(ctx: ExecutionContext, env: Env);
  greet(name: string, style?: "plain" | "loud"): string;
  /** @tw-abi u32 */
  checksum(bytes: ArrayBufferView): number;
  divide(a: number, b: number): [number, number];
}
