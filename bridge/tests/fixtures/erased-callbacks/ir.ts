ir 1;

// The operations of a function type that names a type parameter are its
// erasure's, in name and in layout: a type parameter names nothing
// outside its member, even where a declaration has its name.
class Request {}

interface Env {
  get GREETING(): str;
}

type ExportedHandlerFetchHandler<Env = Any> = fn(Request, Env) -> f64;

interface ExportedHandler<Env = Any> {
  get fetch(): ExportedHandlerFetchHandler<Env>?;
  set fetch(value: ExportedHandlerFetchHandler<Env>);
}

class DurableObjectState {
  blockConcurrencyWhile<T>(callback: fn() -> future<T>): future<T>;
}

interface QueuingStrategy<T> {
  get size(): (fn(T) -> f64)?;
}

interface NodeListOf<TNode> {
  forEach(callbackfn: fn(TNode, f64, NodeListOf<TNode>));
}

// An enum's box takes a function arm as the language's handle.
enum TimerHandler {
  Str(str);
  Fn(fn() -> Any);
}

// A resolved future holds the language's function too.
namespace TailStream {
  class Onset {}
  class Outcome {}

  interface TailEvent<Event> {
    get event(): Event;
  }

  interface TailEventHandlerObject {}

  enum EventType {
    Onset(Onset);
    Outcome(Outcome);
  }

  type TailEventHandler<Event = EventType> = fn(TailEvent<Event>) -> future<unit>?;

  enum TailEventHandlerType {
    TailEventHandler(TailEventHandler);
    TailEventHandlerObject(TailEventHandlerObject);
  }
}

enum TailEventHandlerTypeOrFuture {
  TailEventHandlerType(TailStream.TailEventHandlerType);
  Future(future<TailStream.TailEventHandlerType>);
}

class WorkerEntrypoint {
  tailStream(event: TailStream.TailEvent<TailStream.Onset>): TailEventHandlerTypeOrFuture;
}

class Server {
  serve(handler: fn(Request, Env) -> f64);
  setTimeout(handler: TimerHandler): f64;
  tail(handler: future<TailStream.TailEventHandlerType>);
}
