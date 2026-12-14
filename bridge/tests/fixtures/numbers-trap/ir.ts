ir 1;

enum Small: i8 {
  Neg = -1;
  Pos = 1;
}

class Probe {
  bool(v: bool): bool;
  i8(v: i8): i8;
  u8(v: u8): u8;
  i16(v: i16): i16;
  u16(v: u16): u16;
  i32(v: i32): i32;
  u32(v: u32): u32;
  i53(v: i53): i53;
  u53(v: u53): u53;
  i64(v: i64): i64;
  u64(v: u64): u64;
  f32(v: f32): f32;
  f64(v: f64): f64;
  optBool(v: bool?): bool?;
  optU8(v: u8?): u8?;
  optI16(v: i16?): i16?;
  optU32(v: u32?): u32?;
  optI53(v: i53?): i53?;
  optF64(v: f64?): f64?;
  optI64(v: i64?): i64?;
  small(v: Small): Small;
  optSmall(v: Small?): Small?;
}
