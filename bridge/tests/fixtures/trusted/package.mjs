export class Pkg {
  static u8() {
    return Pkg.next;
  }
  static mixed(cb) {
    Pkg.cb = cb;
  }
}
