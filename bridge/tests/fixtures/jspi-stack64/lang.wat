;; `jspi-stack`'s language under memory64: its stack pointer is an `i64`.
(module
  (import "tw:js/global" "Api#later()" (func $later (param externref) (result externref)))
  (import "tw:future" "suspend" (func $suspend (param externref) (result i32)))
  (import "tw:future" "new" (func $new (result externref externref)))
  (import "tw:future" "resolve<u32>" (func $resolve (param externref i32)))
  (memory (export "memory") i64 1)
  (global $sp (export "__stack_pointer") (mut i64) (i64.const 65536))

  (func $frame (param $n i64) (param $v i32) (result i64)
    (local $fp i64)
    (local.set $fp (i64.sub (global.get $sp) (local.get $n)))
    (global.set $sp (local.get $fp))
    (memory.fill (local.get $fp) (local.get $v) (local.get $n))
    (local.get $fp))

  (func $dirty (export "app.dirty()")
    (local $fp i64)
    (local.set $fp (call $frame (i64.const 16384) (i32.const 0xaa)))
    (global.set $sp (i64.add (local.get $fp) (i64.const 16384))))

  ;; A 4 KiB frame of `id`, held across a suspension and a deep call: its
  ;; sum.
  (func (export "app.work(u32,Api)") (param $id i32) (param $api externref) (result externref)
    (local $fp i64) (local $n i64) (local $sum i32) (local $fut externref) (local $res externref)
    (local.set $fp (call $frame (i64.const 4096) (local.get $id)))
    (drop (call $suspend (call $later (local.get $api))))
    (call $dirty)
    (block $done
      (loop $next
        (br_if $done (i64.eq (local.get $n) (i64.const 4096)))
        (local.set $sum (i32.add (local.get $sum) (i32.load8_u (i64.add (local.get $fp) (local.get $n)))))
        (local.set $n (i64.add (local.get $n) (i64.const 1)))
        (br $next)))
    (global.set $sp (i64.add (local.get $fp) (i64.const 4096)))
    (call $new)
    (local.set $res)
    (local.set $fut)
    (call $resolve (local.get $res) (local.get $sum))
    (local.get $fut))
)
