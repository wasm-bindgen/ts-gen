;; A hand-written language whose entries are Wasm alone, so the stack one
;; is left decides only how far it gets: an export and a callback that
;; throw the language's tag, and ones that trap.
(module
  (import "tw:js/global" "Host#each(fn(u32))" (func $each (param externref i32)))
  (import "tw:tag" "err" (tag $err (param i32 externref)))
{RUNTIME}
  (global (export "tw:terminated") i32 (i32.const 8))
  ;; How often an entry that traps has run.
  (global $entered (mut i32) (i32.const 0))
  (func (export "test:entered") (result i32) (global.get $entered))
  (func (export "app.ping()") (result i32) (i32.const 7))
  (func (export "app.fail()") (result i32) (throw $err (i32.const 1) (ref.null extern)))
  (func (export "app.trap()") (result i32)
    (global.set $entered (i32.add (global.get $entered) (i32.const 1)))
    unreachable)
  ;; A callback throws the tag with environment 2, and traps with 1.
  (func (export "tw:call:fn(u32)") (param $env i32) (param $x i32)
    (if (i32.eq (local.get $env) (i32.const 2))
      (then (throw $err (i32.const 1) (ref.null extern))))
    (global.set $entered (i32.add (global.get $entered) (i32.const 1)))
    unreachable)
  (func (export "tw:drop:fn(u32)") (param $env i32))
  ;; Hands the host a callback: 1 once `each` returns, or 10 more than the
  ;; arm of the `err` it threw.
  (func (export "app.run(Host,u32)") (param $h externref) (param $env i32) (result i32)
    (block $caught (result i32 externref)
      (try_table (catch $err $caught)
        (call $each (local.get $h) (local.get $env)))
      (return (i32.const 1)))
    (drop)
    (i32.add (i32.const 10)))
)
