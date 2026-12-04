ir 1;

class Probe {
  bytes(): u8[];
  buf(): buffer;
}

module "some-package" {
  class Pkg {
    static bytes(): u8[];
    static buf(): buffer;
  }
  export { Pkg };
}

export namespace app {
  bytes(b: u8[]);
  buf(b: buffer);
}
