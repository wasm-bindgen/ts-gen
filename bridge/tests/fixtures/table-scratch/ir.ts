ir 1;

class Request {}
class Probe {
  makeBytes(): u8[];
  seeBytes(v: u8[]);
  makeReqs(): arr<Request>;
}
