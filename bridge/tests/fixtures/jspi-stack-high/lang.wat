;; A stack and a per-thread static above 2 GiB of a 32-bit memory, where
;; a pointer read as an `i32` is negative.
(module
  (import "tw:js/global" "Api#later()" (func $later (param externref) (result externref)))
  (import "tw:future" "suspend" (func $suspend (param externref) (result i32)))
  (import "tw:future" "new" (func $new (result externref externref)))
  (import "tw:future" "resolve<u32>" (func $resolve (param externref i32)))
  (memory (export "memory") 32784)
  (global $sp (export "__stack_pointer") (mut i32) (i32.const 0x80100000))
  (global $seq (export "seq") i32 (i32.const 0x80000400))
  (data (i32.const 0x80000400) "\07\00\00\00")

  ;; A 4 KiB frame of `id`, held across a suspension and a deep call: its
  ;; sum, where the static is the 7 it found, then the `id` it left.
  (func (export "app.work(u32,Api)") (param $id i32) (param $api externref) (result externref)
    (local $fp i32) (local $n i32) (local $sum i32) (local $ok i32) (local $fut externref) (local $res externref)
    (local.set $fp (i32.sub (global.get $sp) (i32.const 4096)))
    (global.set $sp (local.get $fp))
    (memory.fill (local.get $fp) (local.get $id) (i32.const 4096))
    (local.set $ok (i32.eq (i32.load (global.get $seq)) (i32.const 7)))
    (i32.store (global.get $seq) (local.get $id))
    (drop (call $suspend (call $later (local.get $api))))
    (memory.fill (i32.sub (global.get $sp) (i32.const 16384)) (i32.const 0xaa) (i32.const 16384))
    (local.set $ok (i32.and (local.get $ok) (i32.eq (i32.load (global.get $seq)) (local.get $id))))
    (block $done
      (loop $next
        (br_if $done (i32.eq (local.get $n) (i32.const 4096)))
        (local.set $sum (i32.add (local.get $sum) (i32.load8_u (i32.add (local.get $fp) (local.get $n)))))
        (local.set $n (i32.add (local.get $n) (i32.const 1)))
        (br $next)))
    (global.set $sp (i32.add (local.get $fp) (i32.const 4096)))
    (call $new)
    (local.set $res)
    (local.set $fut)
    (call $resolve (local.get $res) (i32.mul (local.get $sum) (local.get $ok)))
    (local.get $fut))
)
