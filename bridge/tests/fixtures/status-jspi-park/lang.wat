;; A hand-written language that suspends under JSPI between an import that
;; reports a status and its read: what was reported, and an error set,
;; belong to the suspended call.
(module
  (import "tw:js/global" "Api#later()" (func $later (param externref) (result i32 externref)))
  (import "tw:js/global" "Api#size()" (func $size (param externref) (result i32 i32)))
  (import "tw:js/global" "Api#poke()" (func $poke (param externref) (result i32 i32)))
  (import "tw:future" "suspend" (func $suspend (param externref) (result i32)))
  (import "tw:future" "get<u32>" (func $get (param externref) (result i32 i32 i32)))
  (import "tw:future" "new" (func $new (result externref externref)))
  (import "tw:future" "resolve<u32>" (func $resolve (param externref i32)))
  (import "tw:err" "get:" (func $take (result externref)))
  (import "tw:err" "set:" (func $rethrow (param externref)))
{RUNTIME}
  (func $ready (param $v i32) (result externref)
    (local $fut externref) (local $res externref)
    (call $new)
    (local.set $res)
    (local.set $fut)
    (call $resolve (local.get $res) (local.get $v))
    (local.get $fut))

  ;; Suspends on `api.later()`, then reads it.
  (func $await (param $api externref) (result i32)
    (local $f externref) (local $v i32)
    (call $later (local.get $api))
    (local.set $f)
    (if (then unreachable))
    (if (i32.ne (call $suspend (local.get $f)) (i32.const 1)) (then unreachable))
    (call $get (local.get $f))
    (local.set $v)
    (if (i32.eqz) (then unreachable))
    (if (then unreachable))
    (local.get $v))

  ;; `size` before and after the suspension: the first failure is
  ;; rethrown, read once resumed.
  (func (export "app.run(Api)") (param $api externref) (result externref)
    (local $st i32) (local $v i32) (local $w i32) (local $st2 i32) (local $v2 i32)
    (call $size (local.get $api))
    (local.set $v)
    (local.set $st)
    (local.set $w (call $await (local.get $api)))
    (call $size (local.get $api))
    (local.set $v2)
    (local.set $st2)
    (if (local.get $st)
      (then (call $rethrow (call $take)) (return (ref.null extern))))
    (if (local.get $st2)
      (then (call $rethrow (call $take)) (return (ref.null extern))))
    (call $ready (i32.add (i32.add (local.get $v) (local.get $w)) (local.get $v2))))

  ;; The error is set before the suspension.
  (func (export "app.early(Api)") (param $api externref) (result externref)
    (local $st i32)
    (call $size (local.get $api))
    (drop)
    (local.set $st)
    (if (local.get $st) (then (call $rethrow (call $take))))
    (call $ready (call $await (local.get $api))))

  ;; A sync call that keeps the exception `size` reports, or sets it as its
  ;; error first (`pend`), while `poke` reenters a promising call that
  ;; suspends: either is still the sync call's once it's back.
  (func $failed (param $api externref)
    (call $size (local.get $api))
    (drop)
    (if (i32.eqz) (then unreachable)))
  (func $poked (param $api externref)
    (call $poke (local.get $api))
    (drop)
    (if (then unreachable)))
  (func (export "app.hold(Api)") (param $api externref) (result i32)
    (call $failed (local.get $api))
    (call $poked (local.get $api))
    (call $rethrow (ref.null extern))
    (i32.const 0))
  (func (export "app.pend(Api)") (param $api externref) (result i32)
    (call $failed (local.get $api))
    (call $rethrow (ref.null extern))
    (call $poked (local.get $api))
    (i32.const 0))
  ;; Rethrows the exception `size` reports.
  (func (export "app.fail(Api)") (param $api externref) (result i32)
    (call $failed (local.get $api))
    (call $rethrow (ref.null extern))
    (i32.const 0))
)
