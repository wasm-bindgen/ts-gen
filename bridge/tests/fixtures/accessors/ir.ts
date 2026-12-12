ir 1;

class Probe {
  @js(getter, name = "classList")
  getClassList(): str;
  @js(setter, name = "classList")
  setClassList(value: f64);
  @js(getter, name = "level")
  static getLevel(): f64;
  @js(setter, name = "level")
  static setLevel(value: f64);
}

@js(getter)
version(): f64;
@js(setter, name = "version")
setVersion(value: f64);
