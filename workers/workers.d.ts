//! @ts-gen --input workers/workers-types-5.20261030.1/index.d.ts
//! @ts-gen --annotate workers/features.d.ts --annotate workers/throws.d.ts
//! @ts-gen --experimental-generic-mono
//! @ts-gen --export workers/workers-types-5.20261030.1/index.d.ts --export assets:* --export cloudflare:durable-objects --export cloudflare:email --export cloudflare:node --export cloudflare:pipelines --export cloudflare:sockets --export cloudflare:workflows --export cloudflare:workers

// The Workers runtime, as `@cloudflare/workers-types` declares it:
// `workers.tw` is its `index.d.ts`, with `workers-types.patch` applied,
// lowered against std by `tests/workers.rs`, under the feature
// `features.d.ts` states of each API and with what `throws.d.ts` states
// never to throw. Its bindings are the file's globals
// and the modules it declares, with generics per monomorphization.
