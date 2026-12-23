;; `jspi-tls`'s arena under memory64: its statics and their address are
;; `i64`s.
(module
  (import "tw:js/global" "Api#later()" (func $later (param externref) (result externref)))
  (import "tw:future" "suspend" (func $suspend (param externref) (result i32)))
  (import "tw:future" "new" (func $new (result externref externref)))
  (import "tw:future" "resolve<u32>" (func $resolve (param externref i32)))
  (memory (export "memory") i64 1)
  (global (export "__stack_pointer") (mut i64) (i64.const 65536))
  (global $arena (export "arena") i64 (i64.const 1024))
  (global $heap (mut i64) (i64.const 4096))

  (func $wm (result i64) (i64.load offset=8 (global.get $arena)))
  (func $set_wm (param $v i64) (i64.store offset=8 (global.get $arena) (local.get $v)))
  (func $alloc (param $n i64) (param $v i32) (result i64)
    (local $p i64)
    (local.set $p (call $wm))
    (call $set_wm (i64.add (local.get $p) (local.get $n)))
    (memory.fill (local.get $p) (local.get $v) (local.get $n))
    (local.get $p))

  ;; A scope with 64 bytes of `id`, held across a suspension and an
  ;; allocation above it: their sum.
  (func (export "app.work(u32,Api)") (param $id i32) (param $api externref) (result externref)
    (local $mark i64) (local $p i64) (local $n i64) (local $sum i32) (local $fut externref) (local $res externref)
    (if (i64.eqz (i64.load (global.get $arena)))
      (then
        (i64.store (global.get $arena) (global.get $heap))
        (call $set_wm (global.get $heap))
        (global.set $heap (i64.add (global.get $heap) (i64.const 1024))))
      (else (local.set $mark (call $wm))))
    (local.set $p (call $alloc (i64.const 64) (local.get $id)))
    (drop (call $suspend (call $later (local.get $api))))
    (drop (call $alloc (i64.const 256) (i32.const 0xaa)))
    (call $set_wm (i64.sub (call $wm) (i64.const 256)))
    (block $done
      (loop $next
        (br_if $done (i64.eq (local.get $n) (i64.const 64)))
        (local.set $sum (i32.add (local.get $sum) (i32.load8_u (i64.add (local.get $p) (local.get $n)))))
        (local.set $n (i64.add (local.get $n) (i64.const 1)))
        (br $next)))
    (call $set_wm (local.get $mark))
    (if (i64.eqz (local.get $mark)) (then (i64.store (global.get $arena) (i64.const 0))))
    (call $new)
    (local.set $res)
    (local.set $fut)
    (call $resolve (local.get $res) (local.get $sum))
    (local.get $fut))
)
