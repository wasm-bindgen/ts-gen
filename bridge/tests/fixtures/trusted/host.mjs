export class Env {
  static u8() {
    return Env.next;
  }
  static on(cb) {
    Env.cb = cb;
  }
}
