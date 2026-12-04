;; Before: the language owns the table and its allocator, go-bindgen's
;; (`refAlloc` / `refFree`): a LIFO of at most 256 freed single slots, then a
;; scan for `n` unused slots from a hint that a free lowers.
(module
  (table $tab 132 externref)
  ;; [0, 1024) the freed-slot LIFO, then a byte per heap slot: used or not.
  (memory $m 1)
  (memory $held 0)
  (global $hint (mut i32) (i32.const 0))
  (global $nfree (mut i32) (i32.const 0))
  (global $cap (mut i32) (i32.const 0))
  (func $ensure (param $need i32)
    (local $g i32)
    (if (i32.gt_u (local.get $need) (global.get $cap))
      (then
        (local.set $g (i32.sub (local.get $need) (global.get $cap)))
        (if (i32.lt_u (local.get $g) (i32.const 64)) (then (local.set $g (i32.const 64))))
        (drop (table.grow $tab (ref.null extern) (local.get $g)))
        (global.set $cap (i32.add (global.get $cap) (local.get $g)))
        (if (i32.gt_u (i32.add (global.get $cap) (i32.const 1024)) (i32.shl (memory.size $m) (i32.const 16)))
          (then (drop (memory.grow $m (memory.size $m))))))))
  (func $talloc (export "alloc") (param $n i32) (result i32)
    (local $i i32) (local $k i32)
    (if (i32.eqz (local.get $n)) (then (return (i32.const 0))))
    (if (i32.and (i32.eq (local.get $n) (i32.const 1)) (i32.ne (global.get $nfree) (i32.const 0)))
      (then
        (global.set $nfree (i32.sub (global.get $nfree) (i32.const 1)))
        (return (i32.load $m (i32.shl (global.get $nfree) (i32.const 2))))))
    (local.set $i (global.get $hint))
    (block $found
      (loop $search
        (call $ensure (i32.add (local.get $i) (local.get $n)))
        (local.set $k (local.get $i))
        (loop $scan
          (if (i32.lt_u (local.get $k) (i32.add (local.get $i) (local.get $n)))
            (then
              (if (i32.load8_u $m (i32.add (i32.const 1024) (local.get $k)))
                (then
                  (local.set $i (i32.add (local.get $k) (i32.const 1)))
                  (br $search)))
              (local.set $k (i32.add (local.get $k) (i32.const 1)))
              (br $scan))))))
    (memory.fill $m (i32.add (i32.const 1024) (local.get $i)) (i32.const 1) (local.get $n))
    (if (i32.eq (local.get $i) (global.get $hint))
      (then (global.set $hint (i32.add (local.get $i) (local.get $n)))))
    (i32.add (i32.const 132) (local.get $i)))
  (func $tfree (export "free") (param $b i32) (param $n i32)
    (local $i i32)
    (if (i32.or (i32.lt_s (local.get $b) (i32.const 132)) (i32.le_s (local.get $n) (i32.const 0))) (then (return)))
    (table.fill $tab (local.get $b) (ref.null extern) (local.get $n))
    (local.set $i (i32.sub (local.get $b) (i32.const 132)))
    (if (i32.and (i32.eq (local.get $n) (i32.const 1)) (i32.lt_u (global.get $nfree) (i32.const 256)))
      (then
        (i32.store $m (i32.shl (global.get $nfree) (i32.const 2)) (local.get $b))
        (global.set $nfree (i32.add (global.get $nfree) (i32.const 1)))
        (return)))
    (memory.fill $m (i32.add (i32.const 1024) (local.get $i)) (i32.const 0) (local.get $n))
    (if (i32.lt_u (local.get $i) (global.get $hint)) (then (global.set $hint (local.get $i)))))

  (global $nheld (mut i32) (i32.const 0))
  (func $held (param $i i32) (result i32) (i32.load $held (i32.shl (local.get $i) (i32.const 2))))
  (func $set_held (param $i i32) (param $s i32) (i32.store $held (i32.shl (local.get $i) (i32.const 2)) (local.get $s)))
  ;; Holds `n` more single slots, in allocation order.
  (func (export "bench:hold") (param $n i32)
    (local $end i32)
    (local.set $end (i32.add (global.get $nheld) (local.get $n)))
    (if (i32.gt_u (i32.shl (local.get $end) (i32.const 2)) (i32.shl (memory.size $held) (i32.const 16)))
      (then (drop (memory.grow $held (i32.add (i32.shr_u (i32.shl (local.get $end) (i32.const 2)) (i32.const 16)) (i32.const 1))))))
    (loop $l
      (if (i32.lt_u (global.get $nheld) (local.get $end))
        (then
          (call $set_held (global.get $nheld) (call $talloc (i32.const 1)))
          (global.set $nheld (i32.add (global.get $nheld) (i32.const 1)))
          (br $l)))))
  (func (export "bench:release")
    (loop $l
      (if (global.get $nheld)
        (then
          (global.set $nheld (i32.sub (global.get $nheld) (i32.const 1)))
          (call $tfree (call $held (global.get $nheld)) (i32.const 1))
          (br $l)))))
  ;; `k` times, a run of `n` slots allocated and freed.
  (func (export "bench:run") (param $k i32) (param $n i32)
    (loop $l
      (if (local.get $k)
        (then
          (call $tfree (call $talloc (local.get $n)) (local.get $n))
          (local.set $k (i32.sub (local.get $k) (i32.const 1)))
          (br $l)))))
  ;; `k` rounds of a collection: `batch` held slots spread across the held
  ;; list freed one at a time, then `batch` single slots allocated in their
  ;; place.
  (func (export "bench:churn") (param $k i32) (param $batch i32)
    (local $gap i32) (local $off i32) (local $t i32)
    (local.set $gap (i32.div_u (global.get $nheld) (local.get $batch)))
    (loop $round
      (if (local.get $k)
        (then
          (local.set $off (i32.rem_u (i32.mul (local.get $k) (i32.const 31)) (local.get $gap)))
          (local.set $t (i32.const 0))
          (loop $f
            (if (i32.lt_u (local.get $t) (local.get $batch))
              (then
                (call $tfree (call $held (i32.add (local.get $off) (i32.mul (local.get $t) (local.get $gap)))) (i32.const 1))
                (local.set $t (i32.add (local.get $t) (i32.const 1)))
                (br $f))))
          (local.set $t (i32.const 0))
          (loop $a
            (if (i32.lt_u (local.get $t) (local.get $batch))
              (then
                (call $set_held (i32.add (local.get $off) (i32.mul (local.get $t) (local.get $gap))) (call $talloc (i32.const 1)))
                (local.set $t (i32.add (local.get $t) (i32.const 1)))
                (br $a))))
          (local.set $k (i32.sub (local.get $k) (i32.const 1)))
          (br $round)))))
)
