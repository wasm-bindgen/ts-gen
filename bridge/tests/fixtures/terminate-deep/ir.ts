ir 1;

class Host {
  each(cb: fn(u32)) throws;
}

export namespace app {
  ping(): u32;
  fail(): u32 throws err;
  trap(): u32;
  run(h: Host, env: u32): u32;
}
