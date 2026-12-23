;; A hand-written language with a shadow stack as LLVM lays one out, which
;; it neither saves nor restores around a suspension: a frame is carved
;; under `__stack_pointer` and addressed from a local, and the pointer is
;; put back from that local on the way out.
(module
  (import "tw:js/global" "Api#later()" (func $later (param externref) (result externref)))
  (import "tw:js/global" "Api#poke()" (func $poke (param externref) (result i32)))
  (import "tw:js/global" "Api#fail()" (func $fail (param externref) (result i32)))
  (import "tw:future" "suspend" (func $suspend (param externref) (result i32)))
  (import "tw:future" "new" (func $new (result externref externref)))
  (import "tw:future" "resolve<u32>" (func $resolve (param externref i32)))
  (memory (export "memory") 1)
  (global $sp (export "__stack_pointer") (mut i32) (i32.const 65536))

  ;; A future of its own, resolved with `v`.
  (func $ready (param $v i32) (result externref)
    (local $fut externref) (local $res externref)
    (call $new)
    (local.set $res)
    (local.set $fut)
    (call $resolve (local.get $res) (local.get $v))
    (local.get $fut))

  ;; A frame of `n` bytes of `v` for the caller, which pops it.
  (func $frame (param $n i32) (param $v i32) (result i32)
    (local $fp i32)
    (local.set $fp (i32.sub (global.get $sp) (local.get $n)))
    (global.set $sp (local.get $fp))
    (memory.fill (local.get $fp) (local.get $v) (local.get $n))
    (local.get $fp))

  (func $sum (param $p i32) (param $n i32) (result i32)
    (local $s i32)
    (block $done
      (loop $next
        (br_if $done (i32.eqz (local.get $n)))
        (local.set $n (i32.sub (local.get $n) (i32.const 1)))
        (local.set $s (i32.add (local.get $s) (i32.load8_u (i32.add (local.get $p) (local.get $n)))))
        (br $next)))
    (local.get $s))

  ;; Writes over the 16 KiB under the pointer.
  (func $dirty (export "app.dirty()")
    (local $fp i32)
    (local.set $fp (call $frame (i32.const 16384) (i32.const 0xaa)))
    (global.set $sp (i32.add (local.get $fp) (i32.const 16384))))

  ;; A 4 KiB frame of `id`, held across `n` suspensions, each followed by
  ;; a deep call: ten times the frame's sum, plus the last suspension's
  ;; state. It pokes `api` before the first suspension and after each.
  (func $work (param $id i32) (param $api externref) (param $n i32) (result i32)
    (local $fp i32) (local $state i32) (local $sum i32)
    (local.set $fp (call $frame (i32.const 4096) (local.get $id)))
    (drop (call $poke (local.get $api)))
    (block $done
      (loop $next
        (br_if $done (i32.eqz (local.get $n)))
        (local.set $n (i32.sub (local.get $n) (i32.const 1)))
        (local.set $state (call $suspend (call $later (local.get $api))))
        (call $dirty)
        (drop (call $poke (local.get $api)))
        (br $next)))
    (local.set $sum (call $sum (local.get $fp) (i32.const 4096)))
    (global.set $sp (i32.add (local.get $fp) (i32.const 4096)))
    (i32.add (i32.mul (local.get $sum) (i32.const 10)) (local.get $state)))
  (func (export "app.work(u32,Api,u32)") (param $id i32) (param $api externref) (param $n i32) (result externref)
    (call $ready (call $work (local.get $id) (local.get $api) (local.get $n))))

  ;; A callback returning a future: its environment is its `id`.
  (func (export "app.cb(u32)") (param $id i32) (result i32) (local.get $id))
  (func (export "tw:call:fn(Api)->future<u32>") (param $env i32) (param $api externref) (result externref)
    (call $ready (call $work (local.get $env) (local.get $api) (i32.const 1))))
  (func (export "tw:drop:fn(Api)->future<u32>") (param $env i32))

  ;; A synchronous call with a 1 KiB frame, which pokes `api`: the frame's
  ;; sum.
  (func (export "app.outer(Api)") (param $api externref) (result i32)
    (local $fp i32) (local $sum i32)
    (local.set $fp (call $frame (i32.const 1024) (i32.const 0x11)))
    (drop (call $poke (local.get $api)))
    (local.set $sum (call $sum (local.get $fp) (i32.const 1024)))
    (global.set $sp (i32.add (local.get $fp) (i32.const 1024)))
    (local.get $sum))

  ;; A synchronous call whose suspension throws, into a handler: the sum
  ;; of its 1 KiB frame, or 0 where the pointer has moved.
  (func (export "app.stuck(Api)") (param $api externref) (result i32)
    (local $fp i32) (local $sum i32)
    (local.set $fp (call $frame (i32.const 1024) (i32.const 0x22)))
    (block $caught
      (try_table (catch_all $caught)
        (drop (call $suspend (call $later (local.get $api))))
        unreachable))
    (if (i32.eq (global.get $sp) (local.get $fp))
      (then (local.set $sum (call $sum (local.get $fp) (i32.const 1024)))))
    (global.set $sp (i32.add (local.get $fp) (i32.const 1024)))
    (local.get $sum))

  ;; A call unwound through its 4 KiB frame, which it doesn't pop, after
  ;; `n` suspensions.
  (func (export "app.leak(Api,u32)") (param $api externref) (param $n i32) (result externref)
    (drop (call $frame (i32.const 4096) (i32.const 0x33)))
    (block $done
      (loop $next
        (br_if $done (i32.eqz (local.get $n)))
        (local.set $n (i32.sub (local.get $n) (i32.const 1)))
        (drop (call $suspend (call $later (local.get $api))))
        (br $next)))
    (drop (call $fail (local.get $api)))
    unreachable)

  (func (export "app.grow()") (drop (memory.grow (i32.const 1))))
  (func (export "app.boom()") unreachable)
)
