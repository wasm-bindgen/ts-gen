;; A hand-written language with per-thread state it keeps in statics, as
;; `thread_local` compiles without atomics, and saves nowhere: a bump
;; arena used as a stack, its base and its watermark at `arena`, and a
;; counter at `seq`. A scope that finds no arena makes one, and releases
;; it on its way out.
(module
  (import "tw:js/global" "Api#later()" (func $later (param externref) (result externref)))
  (import "tw:js/global" "Api#poke()" (func $poke (param externref) (result i32)))
  (import "tw:js/global" "Api#fail()" (func $fail (param externref) (result i32)))
  (import "tw:future" "suspend" (func $suspend (param externref) (result i32)))
  (import "tw:future" "new" (func $new (result externref externref)))
  (import "tw:future" "resolve<u32>" (func $resolve (param externref i32)))
  (memory (export "memory") 4)
  (global (export "__stack_pointer") (mut i32) (i32.const 262144))
  (global $arena (export "arena") i32 (i32.const 1024))
  (global $seq (export "seq") i32 (i32.const 1040))
  (data (i32.const 1040) "\07\00\00\00")

  ;; The heap the arenas are cut from, 1 KiB each, which no thread owns.
  (global $heap (mut i32) (i32.const 4096))
  (global $live (mut i32) (i32.const 0))
  (global $made (mut i32) (i32.const 0))
  (func (export "app.live()") (result i32) (global.get $live))
  (func (export "app.made()") (result i32) (global.get $made))

  (func $base (result i32) (i32.load (global.get $arena)))
  (func $wm (result i32) (i32.load offset=4 (global.get $arena)))
  (func $set_wm (param $v i32) (i32.store offset=4 (global.get $arena) (local.get $v)))

  ;; A scope's mark: the watermark it found, or 0 where it made the arena.
  (func $enter (result i32)
    (if (call $base) (then (return (call $wm))))
    (i32.store (global.get $arena) (global.get $heap))
    (call $set_wm (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (i32.const 1024)))
    (global.set $live (i32.add (global.get $live) (i32.const 1)))
    (global.set $made (i32.add (global.get $made) (i32.const 1)))
    (i32.const 0))
  (func $exit (param $mark i32)
    (call $set_wm (local.get $mark))
    (if (i32.eqz (local.get $mark))
      (then
        (i32.store (global.get $arena) (i32.const 0))
        (global.set $live (i32.sub (global.get $live) (i32.const 1))))))

  ;; `n` bytes of `v` off the arena.
  (func $alloc (param $n i32) (param $v i32) (result i32)
    (local $p i32)
    (local.set $p (call $wm))
    (call $set_wm (i32.add (local.get $p) (local.get $n)))
    (memory.fill (local.get $p) (local.get $v) (local.get $n))
    (local.get $p))

  ;; Writes over the 256 bytes above the watermark.
  (func $scribble
    (drop (call $alloc (i32.const 256) (i32.const 0xaa)))
    (call $set_wm (i32.sub (call $wm) (i32.const 256))))

  (func $sum (param $p i32) (param $n i32) (result i32)
    (local $s i32)
    (block $done
      (loop $next
        (br_if $done (i32.eqz (local.get $n)))
        (local.set $n (i32.sub (local.get $n) (i32.const 1)))
        (local.set $s (i32.add (local.get $s) (i32.load8_u (i32.add (local.get $p) (local.get $n)))))
        (br $next)))
    (local.get $s))

  (func $ready (param $v i32) (result externref)
    (local $fut externref) (local $res externref)
    (call $new)
    (local.set $res)
    (local.set $fut)
    (call $resolve (local.get $res) (local.get $v))
    (local.get $fut))

  ;; A scope with 64 bytes of `id`, held across `n` suspensions, each
  ;; followed by an allocation above it: ten times their sum, plus the
  ;; last suspension's state. It pokes `api` before the first suspension
  ;; and after each.
  (func (export "app.work(u32,Api,u32)") (param $id i32) (param $api externref) (param $n i32) (result externref)
    (local $mark i32) (local $p i32) (local $state i32) (local $sum i32)
    (local.set $mark (call $enter))
    (local.set $p (call $alloc (i32.const 64) (local.get $id)))
    (drop (call $poke (local.get $api)))
    (block $done
      (loop $next
        (br_if $done (i32.eqz (local.get $n)))
        (local.set $n (i32.sub (local.get $n) (i32.const 1)))
        (local.set $state (call $suspend (call $later (local.get $api))))
        (call $scribble)
        (drop (call $poke (local.get $api)))
        (br $next)))
    (local.set $sum (call $sum (local.get $p) (i32.const 64)))
    (call $exit (local.get $mark))
    (call $ready (i32.add (i32.mul (local.get $sum) (i32.const 10)) (local.get $state))))

  ;; The counter it found, times 1000, plus the one it reads back once
  ;; resumed, its `id`.
  (func (export "app.seq(u32,Api)") (param $id i32) (param $api externref) (result externref)
    (local $found i32)
    (local.set $found (i32.load (global.get $seq)))
    (i32.store (global.get $seq) (local.get $id))
    (drop (call $suspend (call $later (local.get $api))))
    (call $ready (i32.add (i32.mul (local.get $found) (i32.const 1000)) (i32.load (global.get $seq)))))

  ;; Sets the counter of whatever thread it runs on.
  (func (export "app.mark(u32)") (param $v i32) (i32.store (global.get $seq) (local.get $v)))

  ;; A synchronous scope with 64 bytes of `id`, which pokes `api` and
  ;; allocates above them: their sum.
  (func (export "app.hold(u32,Api)") (param $id i32) (param $api externref) (result i32)
    (local $mark i32) (local $p i32) (local $sum i32)
    (local.set $mark (call $enter))
    (local.set $p (call $alloc (i32.const 64) (local.get $id)))
    (drop (call $poke (local.get $api)))
    (call $scribble)
    (local.set $sum (call $sum (local.get $p) (i32.const 64)))
    (call $exit (local.get $mark))
    (local.get $sum))

  ;; A synchronous scope whose suspension throws, into a handler: the sum
  ;; of its 64 bytes, or 0 where the watermark has moved.
  (func (export "app.stuck(Api)") (param $api externref) (result i32)
    (local $mark i32) (local $p i32) (local $wm i32) (local $sum i32)
    (local.set $mark (call $enter))
    (local.set $p (call $alloc (i32.const 64) (i32.const 0x22)))
    (local.set $wm (call $wm))
    (block $caught
      (try_table (catch_all $caught)
        (drop (call $suspend (call $later (local.get $api))))
        unreachable))
    (if (i32.eq (call $wm) (local.get $wm))
      (then (local.set $sum (call $sum (local.get $p) (i32.const 64)))))
    (call $exit (local.get $mark))
    (local.get $sum))

  ;; A scope unwound after `n` suspensions, which its arena is lost with.
  (func (export "app.leak(Api,u32)") (param $api externref) (param $n i32) (result externref)
    (drop (call $enter))
    (drop (call $alloc (i32.const 64) (i32.const 0x33)))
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
