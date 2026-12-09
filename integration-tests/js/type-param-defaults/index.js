class Held {
  constructor(value) {
    this.value = value;
  }
}
export class Named extends Held {}
export class Counted extends Held {}
export class Flagged extends Held {}
export class Stamped extends Held {}
export class Label extends Named {
  get size() {
    return this.value.length;
  }
}
export class Pair {
  constructor(first, second) {
    this.first = first;
    this.second = second;
  }
}
export const named = (value) => new Named(value);
export const counted = (value) => new Counted(value);
export const flagged = (value) => new Flagged(value);
export const label = (value) => new Label(value);
export const same = (named) => named;
export const numbered = named;
export const double = (named) => new Named(named.value * 2);
export const pair = (first, second) => new Pair(first, second);
export const numbers = pair;
export const mixed = pair;
export const stamped = (time) => new Stamped(new Date(time));
export const restamp = (stamped) => new Stamped(new Date(stamped.value.getTime() + 1));
export const describe = (options) => `${typeof options.label}:${options.label}`;
