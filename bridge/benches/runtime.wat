  ;; The benchmark runtime: the test runtime's exports over a bump allocator
  ;; with no poisoning, whose `free` does nothing. `bench:reset` rewinds the
  ;; bump to its `bench:mark`, between batches. Table slots come from the
  ;; bridge's allocator; `bench:*` drive it from the language, over a list of
  ;; held slots in a memory of their own.
  (import "tw:table" "table" (table $tab 0 externref))
  (import "tw:table" "alloc" (func $talloc (param i32) (result i32)))
  (import "tw:table" "free" (func $tfree (param i32 i32)))
  (memory (export "memory") {MEM} 1)
  (memory $held 0)
  (global $bump (mut {P}) ({P}.const 16))
  (global $mark (mut {P}) ({P}.const 16))
  (func $alloc (param $align {P}) (param $size {P}) (result {P})
    (local $p {P}) (local $end {P}) (local $have {P})
    (local.set $p ({P}.and ({P}.add (global.get $bump) ({P}.sub (local.get $align) ({P}.const 1))) ({P}.sub ({P}.const 0) (local.get $align))))
    (local.set $end ({P}.add (local.get $p) (local.get $size)))
    (local.set $have ({P}.shl (memory.size) ({P}.const 16)))
    (if ({P}.gt_u (local.get $end) (local.get $have))
      (then (drop (memory.grow ({P}.shr_u ({P}.add ({P}.sub (local.get $end) (local.get $have)) ({P}.const 65535)) ({P}.const 16))))))
    (global.set $bump (local.get $end))
    (local.get $p))
  (func $realloc (export "tw:realloc") (param $old {P}) (param $osize {P}) (param $align {P}) (param $size {P}) (result {P})
    (local $p {P})
    (if ({P}.eqz (local.get $old)) (then (return (call $alloc (local.get $align) (local.get $size)))))
    ;; Shrinking in place is what a real allocator does for the bridge's
    ;; over-allocated UTF-8 buffers.
    (if ({P}.le_u (local.get $size) (local.get $osize)) (then (return (local.get $old))))
    (local.set $p (call $alloc (local.get $align) (local.get $size)))
    (memory.copy (local.get $p) (local.get $old) (local.get $osize))
    (local.get $p))
  (func $free (export "tw:free") (param $p {P}) (param $size {P}) (param $align {P}))
  (func (export "test:alloc") (param $align {P}) (param $size {P}) (result {P})
    (call $alloc (local.get $align) (local.get $size)))
  (func (export "test:live") (result i32) (i32.const 0))
  (func (export "test:bytes") (result {P}) ({P}.const 0))
  (func $lput (export "bench:put") (param $v externref) (result i32)
    (local $s i32)
    (if (ref.is_null (local.get $v)) (then (return (i32.const 0))))
    (local.set $s (call $talloc (i32.const 1)))
    (table.set $tab (local.get $s) (local.get $v))
    (local.get $s))
  (func $ltake (param $s i32) (result externref)
    (local $v externref)
    (local.set $v (table.get $tab (local.get $s)))
    (call $tfree (local.get $s) (i32.const 1))
    (local.get $v))
  (func (export "bench:mark") (global.set $mark (global.get $bump)))
  (func (export "bench:reset") (global.set $bump (global.get $mark)))
  (export "bench:talloc" (func $talloc))
  (export "bench:tfree" (func $tfree))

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
