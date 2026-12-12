ir 1;

class Timer {
  setTimeout(handler: fn(...arr<f64>));
  onRest(cb: fn(str, ...arr<f64>));
  gather(first: str, ...rest: arr<f64>): str;
  gather(first: str, rest: arr<f64>): str;
  @js(name = "gather", args = ("fixed", ...rest))
  gatherFixed(...rest: arr<f64>): str;
}

export namespace app {
  sum(label: str, ...xs: arr<f64>): f64;
}
