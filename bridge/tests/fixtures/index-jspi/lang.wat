;; `jspi` under `refs = index`: the language suspends on futures it holds as
;; table slots, and returns one of its own.
(module
  (import "tw:js/global" "Api#later()" (func $later (param i32) (result i32)))
  (import "tw:future" "suspend" (func $suspend (param i32) (result i32)))
  (import "tw:future" "get<u32>" (func $get (param i32) (result i32 i32)))
  (import "tw:future" "new" (func $new (result i32 i32)))
  (import "tw:future" "resolve<u32>" (func $resolve (param i32 i32)))
{RUNTIME}
  (global (export "test:index") i32 (i32.const 1))

  ;; Suspends until `f` is fulfilled, reads it, and frees its slot.
  (func $await (param $f i32) (result i32)
    (local $v i32)
    (if (i32.ne (call $suspend (local.get $f)) (i32.const 1)) (then unreachable))
    (call $get (local.get $f))
    (local.set $v)
    (if (i32.eqz) (then unreachable))
    (call $tfree (local.get $f) (i32.const 1))
    (local.get $v))

  ;; The argument's slot is the language's, and the result's the bridge's.
  (func (export "app.run(Api)") (param $api i32) (result i32)
    (local $a i32) (local $b i32) (local $fut i32) (local $res i32) (local $v i32)
    (local.set $a (call $later (local.get $api)))
    (local.set $b (call $later (local.get $api)))
    (call $tfree (local.get $api) (i32.const 1))
    (local.set $v (i32.add (call $await (local.get $a)) (call $await (local.get $b))))
    (call $new)
    (local.set $res)
    (local.set $fut)
    (call $resolve (local.get $res) (local.get $v))
    (call $tfree (local.get $res) (i32.const 1))
    (local.get $fut)))
