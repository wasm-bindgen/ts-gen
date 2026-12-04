ir 1;

class Request {}

class Probe {
  pair(): (u32, Request);
  both(): (Request, Request?);
}

export namespace app {
  pair(r: Request): (u32, Request);
  both(r: Request): (Request, Request?);
}
