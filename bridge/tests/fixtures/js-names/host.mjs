class In {
  static make() {
    return new In();
  }
}
export const Unit = { h: () => 4, in: In };
export const Item = 9;
export const pick = (k) => (k === "a" ? 10 : 11);
