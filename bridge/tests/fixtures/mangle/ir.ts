ir 1;

class Timer {
  set_timeout(handler: fn(u32));
  label(v: str): str;
}

module "./host.mjs" {
  stamp(): u32;

  export { stamp };
}

export namespace app {
  echo(v: str): str;
}
