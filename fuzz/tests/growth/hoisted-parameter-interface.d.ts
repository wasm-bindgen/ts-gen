declare function connect(options: { port: number }): void;
//! @added
declare namespace connect {
  function secure(options: { cert: string }): void;
}
