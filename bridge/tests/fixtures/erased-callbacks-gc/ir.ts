ir 1;

// Under GC handles a type parameter is `anyref` in a member, and the
// operations of a function type that names one are still its erasure's:
// its trampoline and its call take `Any`, an `externref`.
class Request {}

interface Env {
  get GREETING(): str;
}

type ExportedHandlerFetchHandler<Env = Any> = fn(Request, Env) -> f64;

interface ExportedHandler<Env = Any> {
  get fetch(): ExportedHandlerFetchHandler<Env>?;
  set fetch(value: ExportedHandlerFetchHandler<Env>);
}

interface NodeListOf<TNode> {
  forEach(callbackfn: fn(TNode, f64, NodeListOf<TNode>));
  item(index: f64): TNode;
}

namespace WebAssembly {
  class Global {}
  class Memory {}
  class Table {}

  enum ExportValue {
    Fn(fn() -> Any);
    Global(Global);
    Memory(Memory);
    Table(Table);
  }
}

class Server {
  serve(handler: fn(Request, Env) -> f64);
  give(value: WebAssembly.ExportValue);
}
