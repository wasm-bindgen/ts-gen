(module
  (type $d0 (array (mut i16)))
  (type $d1 (array (mut (ref null $d0))))
  (import "tw:glue" "g0" (func $g0 (param externref) (result externref)))
  (import "tw:glue" "g1" (func $g1 (param externref externref)))
  (import "tw:glue" "g2" (func $g2 (param externref) (result externref)))
  (import "tw:glue" "g3" (func $g3 (param externref externref)))
  (import "tw:glue" "g4" (func $g4 (param externref) (result i32)))
  (import "tw:glue" "g5" (func $g5 (param externref i32 i32)))
  (import "tw:glue" "g6" (func $g6 (param externref) (result externref)))
  (import "tw:glue" "g7" (func $g7 (param externref i32 externref)))
  (import "tw:glue" "g8" (func $g8 (param externref) (result externref)))
  (import "tw:glue" "g9" (func $g9 (param externref i32 i32 externref)))
  (import "tw:glue" "g10" (func $g10 (param externref) (result externref)))
  (import "tw:glue" "g11" (func $g11 (param externref i32 externref f64)))
  (import "tw:glue" "g12" (func $g12 (param externref externref)))
  (import "tw:glue" "g14" (func $g14 (param externref externref) (result externref)))
  (import "wasm:js-string" "length" (func $js_length (param externref) (result i32)))
  (import "wasm:js-string" "fromCharCodeArray" (func $js_from (param (ref null $d0)) (param i32 i32) (result (ref extern))))
  (import "wasm:js-string" "intoCharCodeArray" (func $js_into (param externref) (param (ref null $d0)) (param i32) (result i32)))
  (memory $m (export "memory") 1)
  (table $st (export "table") 0 externref)
  (global (export "hdr") i32 (i32.const 0))
  (data (i32.const 0) "\48\00\00\00")
  (func $sp (result i32) (i32.load (i32.const 0)))
  (func $tsp (result i32) (i32.load offset=4 (i32.const 0)))
  (func $set_sp (param $v i32) (i32.store (i32.const 0) (local.get $v)))
  (func $set_tsp (param $v i32) (i32.store offset=4 (i32.const 0) (local.get $v)))
  ;; Grows the memory to `end`.
  (func $mgrow (param $end i32)
    (local $have i32)
    (local.set $have (i32.shl (memory.size) (i32.const 16)))
    (if (i32.gt_u (local.get $end) (local.get $have))
      (then (if (i32.eq (memory.grow (i32.shr_u (i32.add (i32.sub (local.get $end) (local.get $have)) (i32.const 65535)) (i32.const 16))) (i32.const -1)) (then unreachable)))))
  ;; Makes room for the scratch stack up to `end`, and returns its limit:
  ;; the table allocator's records, or the memory's end.
  (func $sreserve (export "sreserve") (param $end i32) (result i32)
    (if (i32.gt_u (local.get $end) (global.get $rb))
      (then (call $rmove (local.get $end))))
    (global.get $rb))
  (func $salloc (param $size i32) (param $align i32) (result i32)
    (local $p i32) (local $end i32)
    (local.set $p (i32.and (i32.add (call $sp) (i32.sub (local.get $align) (i32.const 1))) (i32.sub (i32.const 0) (local.get $align))))
    (local.set $end (i32.add (local.get $p) (local.get $size)))
    (if (i32.gt_u (local.get $end) (global.get $rb))
      (then (drop (call $sreserve (local.get $end)))))
    (call $set_sp (local.get $end))
    (local.get $p))
  (func $stalloc (param $n i32) (result i32)
    (local $b i32) (local $end i32)
    (local.set $b (call $tsp))
    (local.set $end (i32.add (local.get $b) (local.get $n)))
    (if (i32.gt_u (local.get $end) (table.size $st))
      (then (if (i32.eq (table.grow $st (ref.null extern) (i32.sub (local.get $end) (table.size $st))) (i32.const -1)) (then unreachable))))
    (call $set_tsp (local.get $end))
    (local.get $b))
  (func $restore (param $sp i32) (param $tsp i32)
    (table.fill $st (local.get $tsp) (ref.null extern) (i32.sub (call $tsp) (local.get $tsp)))
    (call $set_tsp (local.get $tsp))
    (call $set_sp (local.get $sp)))
  (table $tw (export "ttable") 132 externref)
  (global (export "stack_base") i32 (i32.const 1))
  (global (export "const_base") i32 (i32.const 128))
  (global (export "heap_base") i32 (i32.const 132))
  (global $rb (mut i32) (i32.const 65536))
  (global $rlen (mut i32) (i32.const 0))
  (global $tcap (mut i32) (i32.const 132))
  (func $rec (param $s i32) (result i32)
    (i32.add (global.get $rb) (i32.mul (local.get $s) (i32.const 12))))
  ;; Moves the records up past `end`, the scratch stack's new end. Only the
  ;; allocator points into them, and it isn't running. Each move copies
  ;; them, so past 64 KiB of records the memory grows by up to twice their
  ;; size more than it needs, or the memory's size if that's less, and by
  ;; what it needs when that fails.
  (func $rmove (param $end i32)
    (local $top i32) (local $pages i32) (local $need i32) (local $more i32) (local $to i64)
    (local.set $top (i32.add (local.get $end) (global.get $rlen)))
    (if (i32.lt_u (local.get $top) (local.get $end)) (then unreachable))
    (local.set $pages (i32.add (i32.shr_u (local.get $top) (i32.const 16))
      (i32.ne (i32.and (local.get $top) (i32.const 65535)) (i32.const 0))))
    (if (i32.gt_u (local.get $pages) (memory.size))
      (then
        (local.set $need (i32.sub (local.get $pages) (memory.size)))
        (local.set $more (local.get $need))
        (if (i32.ge_u (global.get $rlen) (i32.const 65536))
          (then
            (local.set $more (i32.shr_u (global.get $rlen) (i32.const 15)))
            (if (i32.gt_u (local.get $more) (memory.size)) (then (local.set $more (memory.size))))
            (if (i32.lt_u (local.get $more) (local.get $need)) (then (local.set $more (local.get $need))))))
        (if (i32.eq (memory.grow (local.get $more)) (i32.const -1))
          (then
            (if (i32.eq (local.get $more) (local.get $need)) (then unreachable))
            (if (i32.eq (memory.grow (local.get $need)) (i32.const -1)) (then unreachable))))))
    ;; The memory's end can be 4 GiB, past an `i32`.
    (local.set $to (i64.sub (i64.shl (i64.extend_i32_u (memory.size)) (i64.const 16))
      (i64.extend_i32_u (global.get $rlen))))
    (if (i64.gt_u (local.get $to) (i64.const 0xfffffffc)) (then (local.set $to (i64.const 0xfffffffc))))
    (if (i64.lt_u (local.get $to) (i64.extend_i32_u (local.get $end))) (then unreachable))
    (memory.copy (i32.wrap_i64 (local.get $to)) (global.get $rb) (global.get $rlen))
    (global.set $rb (i32.wrap_i64 (local.get $to))))
  (global $qhead (mut i32) (i32.const 0))
  (global $mask (mut i32) (i32.const 0))
  (global $tlive (mut i32) (i32.const 0))
  (func $tag (param $s i32) (result i32) (i32.load (call $rec (local.get $s))))
  (func $set_tag (param $s i32) (param $v i32) (i32.store (call $rec (local.get $s)) (local.get $v)))
  (func $next (param $s i32) (result i32) (i32.load offset=4 (call $rec (local.get $s))))
  (func $set_next (param $s i32) (param $v i32) (i32.store offset=4 (call $rec (local.get $s)) (local.get $v)))
  (func $prev (param $s i32) (result i32) (i32.load offset=8 (call $rec (local.get $s))))
  (func $set_prev (param $s i32) (param $v i32) (i32.store offset=8 (call $rec (local.get $s)) (local.get $v)))
  (func $class (param $size i32) (result i32) (i32.sub (i32.const 31) (i32.clz (local.get $size))))
  (func $head (param $c i32) (result i32) (i32.load (i32.add (global.get $rb) (i32.shl (local.get $c) (i32.const 2)))))
  (func $set_head (param $c i32) (param $s i32) (i32.store (i32.add (global.get $rb) (i32.shl (local.get $c) (i32.const 2))) (local.get $s)))
  (func $link (param $s i32) (param $size i32)
    (local $c i32) (local $h i32)
    (local.set $c (call $class (local.get $size)))
    (local.set $h (call $head (local.get $c)))
    (call $set_tag (local.get $s) (local.get $size))
    (call $set_tag (i32.sub (i32.add (local.get $s) (local.get $size)) (i32.const 1)) (local.get $size))
    (call $set_next (local.get $s) (local.get $h))
    (call $set_prev (local.get $s) (i32.const 0))
    (if (local.get $h) (then (call $set_prev (local.get $h) (local.get $s))))
    (call $set_head (local.get $c) (local.get $s))
    (global.set $mask (i32.or (global.get $mask) (i32.shl (i32.const 1) (local.get $c)))))
  (func $unlink (param $s i32) (param $size i32)
    (local $c i32) (local $n i32) (local $p i32)
    (local.set $c (call $class (local.get $size)))
    (local.set $n (call $next (local.get $s)))
    (local.set $p (call $prev (local.get $s)))
    (if (local.get $p)
      (then (call $set_next (local.get $p) (local.get $n)))
      (else
        (call $set_head (local.get $c) (local.get $n))
        (if (i32.eqz (local.get $n))
          (then (global.set $mask (i32.and (global.get $mask) (i32.xor (i32.shl (i32.const 1) (local.get $c)) (i32.const -1))))))))
    (if (local.get $n) (then (call $set_prev (local.get $n) (local.get $p)))))
  ;; Frees `[b, e)`, whose tags are already 0, merging it with a free block
  ;; on either side.
  (func $merge (param $b i32) (param $e i32)
    (local $t i32)
    (if (i32.gt_u (local.get $b) (i32.const 132))
      (then
        (local.set $t (call $tag (i32.sub (local.get $b) (i32.const 1))))
        (if (i32.gt_s (local.get $t) (i32.const 0))
          (then
            (call $set_tag (i32.sub (local.get $b) (i32.const 1)) (i32.const 0))
            (local.set $b (i32.sub (local.get $b) (local.get $t)))
            (call $unlink (local.get $b) (local.get $t))))))
    (if (i32.lt_u (local.get $e) (global.get $tcap))
      (then
        (local.set $t (call $tag (local.get $e)))
        (if (i32.gt_s (local.get $t) (i32.const 0))
          (then
            (call $unlink (local.get $e) (local.get $t))
            (call $set_tag (local.get $e) (i32.const 0))
            (local.set $e (i32.add (local.get $e) (local.get $t)))))))
    (call $link (local.get $b) (i32.sub (local.get $e) (local.get $b))))
  ;; Merges the quick list into the blocks.
  (func $drain
    (local $s i32)
    (block $done (loop $l
      (local.set $s (global.get $qhead))
      (br_if $done (i32.eqz (local.get $s)))
      (global.set $qhead (call $next (local.get $s)))
      (call $set_tag (local.get $s) (i32.const 0))
      (call $merge (local.get $s) (i32.add (local.get $s) (i32.const 1)))
      (br $l))))
  ;; Grows the allocator's slots by at least `n`, doubling them, and
  ;; returns the free block at their end, which the new slots join.
  (func $grow (param $n i32) (result i32)
    (local $old i32) (local $end i32)
    (local.set $old (global.get $tcap))
    (local.set $end (i32.add (local.get $old)
      (select (local.get $n) (local.get $old) (i32.gt_u (local.get $n) (local.get $old)))))
    (if (i32.lt_u (local.get $end) (local.get $old)) (then unreachable))
    (if (i32.gt_u (local.get $end) (table.size $tw))
      (then
        (if (i32.eq (table.grow $tw (ref.null extern) (i32.sub (local.get $end) (table.size $tw))) (i32.const -1))
          (then unreachable))))
    ;; The records are the end of `$m`, and the memory past them is zero,
    ;; so they extend in place.
    (global.set $rlen (i32.mul (local.get $end) (i32.const 12)))
    (if (i32.lt_u (i32.add (global.get $rb) (global.get $rlen)) (global.get $rb)) (then unreachable))
    (call $mgrow (i32.add (global.get $rb) (global.get $rlen)))
    (global.set $tcap (local.get $end))
    (call $merge (local.get $old) (local.get $end))
    (i32.sub (local.get $end) (call $tag (i32.sub (local.get $end) (i32.const 1)))))
  ;; Takes `n` slots from the end of the free block at `s`.
  (func $carve (param $s i32) (param $n i32) (result i32)
    (local $size i32) (local $out i32) (local $i i32) (local $z i32)
    (local.set $size (call $tag (local.get $s)))
    (call $unlink (local.get $s) (local.get $size))
    (if (i32.gt_u (local.get $size) (local.get $n))
      (then (call $link (local.get $s) (i32.sub (local.get $size) (local.get $n)))))
    (local.set $out (i32.add (local.get $s) (i32.sub (local.get $size) (local.get $n))))
    (local.set $i (i32.add (global.get $rb) (i32.mul (local.get $out) (i32.const 12))))
    (local.set $z (i32.add (global.get $rb) (i32.mul (i32.add (local.get $out) (local.get $n)) (i32.const 12))))
    (block $done (loop $l
      (br_if $done (i32.ge_u (local.get $i) (local.get $z)))
      (i32.store (local.get $i) (i32.const -1))
      (local.set $i (i32.add (local.get $i) (i32.const 12)))
      (br $l)))
    (global.set $tlive (i32.add (global.get $tlive) (local.get $n)))
    (local.get $out))
  (func $talloc (export "talloc") (param $n i32) (result i32)
    (local $s i32) (local $a i32) (local $c i32) (local $m i32)
    (if (i32.eq (local.get $n) (i32.const 1))
      (then
    (local.set $s (global.get $qhead))
    (if (local.get $s)
      (then
        (local.set $a (i32.add (global.get $rb) (i32.mul (local.get $s) (i32.const 12))))
        (global.set $qhead (i32.load offset=4 (local.get $a)))
        (i32.store (local.get $a) (i32.const -1))
        (global.set $tlive (i32.add (global.get $tlive) (i32.const 1)))))
        (if (local.get $s) (then (return (local.get $s))))))
    (if (i32.eqz (local.get $n)) (then (return (i32.const 0))))
    ;; The smallest class whose every block fits `n`.
    (local.set $c (i32.sub (i32.const 32) (i32.clz (i32.sub (local.get $n) (i32.const 1)))))
    (loop $retry
      ;; The head of the class below it may fit too.
      (if (i32.and (i32.ne (local.get $c) (call $class (local.get $n)))
            (i32.ne (i32.and (global.get $mask) (i32.shl (i32.const 1) (i32.sub (local.get $c) (i32.const 1)))) (i32.const 0)))
        (then
          (local.set $s (call $head (i32.sub (local.get $c) (i32.const 1))))
          (if (i32.ge_u (call $tag (local.get $s)) (local.get $n))
            (then (return (call $carve (local.get $s) (local.get $n)))))))
      (local.set $m
        (if (result i32) (i32.lt_u (local.get $c) (i32.const 32))
          (then (i32.and (global.get $mask) (i32.shl (i32.const -1) (local.get $c))))
          (else (i32.const 0))))
      (if (local.get $m)
        (then (return (call $carve (call $head (i32.ctz (local.get $m))) (local.get $n)))))
      (if (global.get $qhead) (then (call $drain) (br $retry))))
    (call $carve (call $grow (local.get $n)) (local.get $n)))
  (func $tfree (export "tfree") (param $b i32) (param $n i32)
    (local $e i32) (local $i i32) (local $a i32) (local $z i32)
    (if (i32.eq (local.get $n) (i32.const 1))
      (then
    (if (i32.ge_u (local.get $b) (i32.const 132))
      (then
        (if (i32.ge_u (local.get $b) (global.get $tcap)) (then unreachable))
        (local.set $a (i32.add (global.get $rb) (i32.mul (local.get $b) (i32.const 12))))
        (if (i32.ne (i32.load (local.get $a)) (i32.const -1)) (then unreachable))
        (table.set $tw (local.get $b) (ref.null extern))
        (global.set $tlive (i32.sub (global.get $tlive) (i32.const 1)))
        (i32.store (local.get $a) (i32.const -2))
        (i32.store offset=4 (local.get $a) (global.get $qhead))
        (global.set $qhead (local.get $b))))
        (return)))
    (if (i32.eqz (local.get $n)) (then (return)))
    ;; Null and the constants are static.
    (if (i32.lt_u (local.get $b) (i32.const 132))
      (then
        (if (i32.gt_u (local.get $n) (i32.sub (i32.const 132) (local.get $b))) (then unreachable)) (return)))
    (local.set $e (i32.add (local.get $b) (local.get $n)))
    (if (i32.or (i32.lt_u (local.get $e) (local.get $b)) (i32.gt_u (local.get $e) (global.get $tcap)))
      (then unreachable))
    (local.set $a (i32.add (global.get $rb) (i32.mul (local.get $b) (i32.const 12))))
    (local.set $z (i32.add (global.get $rb) (i32.mul (local.get $e) (i32.const 12))))
    (block $ok (loop $c
      (br_if $ok (i32.ge_u (local.get $a) (local.get $z)))
      (if (i32.ne (i32.load (local.get $a)) (i32.const -1)) (then unreachable))
      (local.set $a (i32.add (local.get $a) (i32.const 12)))
      (br $c)))
    (if (i32.le_u (local.get $n) (i32.const 64))
      (then
        (local.set $i (local.get $b))
        (block $done (loop $l
          (br_if $done (i32.ge_u (local.get $i) (local.get $e)))
          (table.set $tw (local.get $i) (ref.null extern))
          (local.set $i (i32.add (local.get $i) (i32.const 1)))
          (br $l))))
      (else (table.fill $tw (local.get $b) (ref.null extern) (local.get $n))))
    (global.set $tlive (i32.sub (global.get $tlive) (local.get $n)))
    (local.set $a (i32.add (global.get $rb) (i32.mul (local.get $b) (i32.const 12))))
    (local.set $z (i32.add (global.get $rb) (i32.mul (local.get $e) (i32.const 12))))
    (block $done (loop $l
      (br_if $done (i32.ge_u (local.get $a) (local.get $z)))
      (i32.store (local.get $a) (i32.const 0))
      (local.set $a (i32.add (local.get $a) (i32.const 12)))
      (br $l)))
    (call $merge (local.get $b) (local.get $e)))
  (func (export "tlive") (result i32) (global.get $tlive))
  ;; A reference into a new slot the receiver owns; null is slot 0.
  (func $tput (export "tput") (param $v externref) (result i32)
    (local $s i32) (local $a i32)
    (if (ref.is_null (local.get $v)) (then (return (i32.const 0))))
    (local.set $s (global.get $qhead))
    (if (local.get $s)
      (then
        (local.set $a (i32.add (global.get $rb) (i32.mul (local.get $s) (i32.const 12))))
        (global.set $qhead (i32.load offset=4 (local.get $a)))
        (i32.store (local.get $a) (i32.const -1))
        (global.set $tlive (i32.add (global.get $tlive) (i32.const 1)))))
    (if (i32.eqz (local.get $s)) (then (local.set $s (call $talloc (i32.const 1)))))
    (table.set $tw (local.get $s) (local.get $v))
    (local.get $s))
  ;; `tw:table` `dup` and `is_null`, for a language that can't reach the
  ;; table (§14).
  (func (export "tdup") (param $b i32) (result i32)
    (call $tput (table.get $tw (local.get $b))))
  (func (export "tisnull") (param $b i32) (result i32)
    (ref.is_null (table.get $tw (local.get $b))))
  ;; `copy`: `src`'s `n` references into `dst`'s, which are the language's.
  (func (export "tcopy") (param $d i32) (param $s i32) (param $n i32)
    (local $a i32) (local $z i32)
    (if (i32.eqz (local.get $n)) (then (return)))
    (if (i32.or (i32.lt_u (local.get $d) (i32.const 132)) (i32.gt_u (local.get $d) (global.get $tcap))) (then unreachable))
    (if (i32.gt_u (local.get $n) (i32.sub (global.get $tcap) (local.get $d))) (then unreachable))
    (local.set $a (i32.add (global.get $rb) (i32.mul (local.get $d) (i32.const 12))))
    (local.set $z (i32.add (local.get $a) (i32.mul (local.get $n) (i32.const 12))))
    (block $ok (loop $c
      (br_if $ok (i32.ge_u (local.get $a) (local.get $z)))
      (if (i32.ne (i32.load (local.get $a)) (i32.const -1)) (then unreachable))
      (local.set $a (i32.add (local.get $a) (i32.const 12)))
      (br $c)))
    (if (i32.eq (local.get $n) (i32.const 1))
      (then (table.set $tw (local.get $d) (table.get $tw (local.get $s))))
      (else (table.copy $tw $tw (local.get $d) (local.get $s) (local.get $n)))))
  ;; A slot's reference, freeing the slot.
  (func $ttake (export "ttake") (param $b i32) (result externref)
    (local $v externref) (local $a i32)
    (local.set $v (table.get $tw (local.get $b)))
    (if (i32.ge_u (local.get $b) (i32.const 132))
      (then
        (if (i32.ge_u (local.get $b) (global.get $tcap)) (then unreachable))
        (local.set $a (i32.add (global.get $rb) (i32.mul (local.get $b) (i32.const 12))))
        (if (i32.ne (i32.load (local.get $a)) (i32.const -1)) (then unreachable))
        (table.set $tw (local.get $b) (ref.null extern))
        (global.set $tlive (i32.sub (global.get $tlive) (i32.const 1)))
        (i32.store (local.get $a) (i32.const -2))
        (i32.store offset=4 (local.get $a) (global.get $qhead))
        (global.set $qhead (local.get $b))))
    (local.get $v))
  (func (export "a16get") (param $a (ref null $d0)) (param $i i32) (result i32) (array.get_u $d0 (local.get $a) (local.get $i)))
  (func (export "a16set") (param $a (ref null $d0)) (param $i i32) (param $v i32) (array.set $d0 (local.get $a) (local.get $i) (local.get $v)))
  (func $h1 (param $p0 externref) (result (ref null $d0))
    (local $l1 (ref null $d0))
    (if (ref.is_null (local.get $p0)) (then (return (ref.null $d0))))
    (local.set $l1 (array.new_default $d0 (call $js_length (local.get $p0))))
    (drop (call $js_into (local.get $p0) (local.get $l1) (i32.const 0)))
    local.get $l1
  )
  (func $f0 (export "f0") (param $p0 externref) (result (ref $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 externref)
    (local $l102 (ref null $d0))
    (local $l103 (ref $d0))
    (local $l104 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g0
      local.set $l101
      local.get $l101
      call $h1
      local.set $l102
      (local.set $l103 (ref.as_non_null (local.get $l102)))
      (local.set $l104 (local.get $l103))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    (ref.as_non_null (local.get $l104))
  )
  (func $h2 (param $p0 (ref null $d0)) (result externref)
    (if (result externref) (ref.is_null (local.get $p0)) (then (ref.null extern)) (else (call $js_from (local.get $p0) (i32.const 0) (array.len (local.get $p0)))))
  )
  (func $f1 (export "f1") (param $p0 externref) (param $p1 (ref $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      call $h2
      local.set $l101
      local.get $p0
      local.get $l101
      call $g1
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h3 (param $p0 externref) (result (ref null $d0))
    (local $l1 (ref null $d0))
    (if (ref.is_null (local.get $p0)) (then (return (ref.null $d0))))
    (local.set $l1 (array.new_default $d0 (call $js_length (local.get $p0))))
    (drop (call $js_into (local.get $p0) (local.get $l1) (i32.const 0)))
    local.get $l1
  )
  (func $f2 (export "f2") (param $p0 externref) (result (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 externref)
    (local $l102 (ref null $d0))
    (local $l103 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g2
      local.set $l101
      local.get $l101
      call $h3
      local.set $l102
      (local.set $l103 (local.get $l102))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l103
  )
  (func $h4 (param $p0 (ref null $d0)) (result externref)
    (if (result externref) (ref.is_null (local.get $p0)) (then (ref.null extern)) (else (call $js_from (local.get $p0) (i32.const 0) (array.len (local.get $p0)))))
  )
  (func $f3 (export "f3") (param $p0 externref) (param $p1 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      call $h4
      local.set $l101
      local.get $p0
      local.get $l101
      call $g3
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h5 (param $p0 i32) (param $p1 i32) (result (ref null $d1))
    (local $l1 (ref null $d1))
    (local $l2 i32)
    (local $l3 i32)
    (local $l4 i32)
    (local $l5 externref)
    (local $l6 (ref null $d0))
    (local $l7 (ref $d0))
    (local $l8 (ref null $d0))
    (if (i32.eq (local.get $p1) (i32.const -1)) (then (return (ref.null $d1))))
    (if (i32.eqz (local.get $p1)) (then (return (array.new_fixed $d1 0))))
    (block $b (loop $l
    (br_if $b (i32.ge_u (local.get $l2) (local.get $p1)))
    (local.set $l3 (i32.add (i32.const 0) (i32.mul (local.get $l2) (i32.const 0))))
    (local.set $l4 (i32.add (local.get $p0) (i32.mul (local.get $l2) (i32.const 1))))
    (local.set $l5 (table.get $st (i32.add (local.get $l4) (i32.const 0))))
    local.get $l5
    call $h1
    local.set $l6
    (local.set $l7 (ref.as_non_null (local.get $l6)))
    local.get $l7
    local.set $l8
    (if (i32.eqz (local.get $l2)) (then (local.set $l1 (array.new $d1 (local.get $l8) (local.get $p1)))) (else (array.set $d1 (local.get $l1) (local.get $l2) (local.get $l8))))
    (local.set $l2 (i32.add (local.get $l2) (i32.const 1)))
    (br $l)))
    local.get $l1
  )
  (func $f4 (export "f4") (param $p0 externref) (result (ref $d1))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l103 (ref null $d1))
    (local $l104 (ref $d1))
    (local $l105 (ref null $d1))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g4
      local.set $l101
      (local.set $l102 (i32.load offset=8 (i32.const 0)))
      local.get $l101
      local.get $l102
      call $h5
      local.set $l103
      (local.set $l104 (ref.as_non_null (local.get $l103)))
      (local.set $l105 (local.get $l104))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    (ref.as_non_null (local.get $l105))
  )
  (func $h6 (param $p0 (ref null $d1)) (result i32 i32)
    (local $l1 i32)
    (local $l2 i32)
    (local $l3 i32)
    (local $l4 i32)
    (local $l5 i32)
    (local $l6 i32)
    (local $l7 (ref null $d0))
    (local $l8 externref)
    (if (ref.is_null (local.get $p0)) (then (return (i32.const 0) (i32.const -1))))
    (local.set $l1 (array.len (local.get $p0)))
    (local.set $l3 (call $stalloc (i32.mul (local.get $l1) (i32.const 1))))
    (block $b (loop $l
    (br_if $b (i32.ge_u (local.get $l4) (local.get $l1)))
    (local.set $l5 (i32.add (local.get $l2) (i32.mul (local.get $l4) (i32.const 0))))
    (local.set $l6 (i32.add (local.get $l3) (i32.mul (local.get $l4) (i32.const 1))))
    (array.get $d1 (local.get $p0) (local.get $l4))
    local.set $l7
    local.get $l7
    call $h2
    local.set $l8
    (table.set $st (i32.add (local.get $l6) (i32.const 0)) (local.get $l8))
    (local.set $l4 (i32.add (local.get $l4) (i32.const 1)))
    (br $l)))
    local.get $l3
    local.get $l1
  )
  (func $f5 (export "f5") (param $p0 externref) (param $p1 (ref $d1))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      call $h6
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      call $g5
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h7 (param $p0 i32) (param $p1 externref) (result i32 (ref null $d0))
    (local $l1 (ref null $d0))
    (local $l2 (ref $d0))
    local.get $p1
    call $h1
    local.set $l1
    (local.set $l2 (ref.as_non_null (local.get $l1)))
    local.get $p0
    local.get $l2
  )
  (func $f6 (export "f6") (param $p0 externref) (result i32 (ref $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 externref)
    (local $l103 i32)
    (local $l104 (ref null $d0))
    (local $l105 (ref $d0))
    (local $l106 i32)
    (local $l107 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g6
      local.set $l102
      (local.set $l101 (i32.load offset=8 (i32.const 0)))
      local.get $l101
      local.get $l102
      call $h7
      local.set $l104
      local.set $l103
      (local.set $l105 (ref.as_non_null (local.get $l104)))
      (local.set $l106 (local.get $l103))
      (local.set $l107 (local.get $l105))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l106
    (ref.as_non_null (local.get $l107))
  )
  (func $h8 (param $p0 i32) (param $p1 (ref null $d0)) (result i32 externref)
    (local $l1 externref)
    local.get $p1
    call $h2
    local.set $l1
    local.get $p0
    local.get $l1
  )
  (func $f7 (export "f7") (param $p0 externref) (param $p1 i32) (param $p2 (ref $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      call $h8
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      call $g7
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h9 (param $p0 i32) (param $p1 i32) (param $p2 externref) (result i32 i32 (ref null $d0))
    (local $l1 (ref null $d0))
    (local $l2 (ref $d0))
    local.get $p2
    call $h1
    local.set $l1
    (local.set $l2 (ref.as_non_null (local.get $l1)))
    local.get $p0
    local.get $p1
    local.get $l2
  )
  (func $f8 (export "f8") (param $p0 externref) (result i32 i32 (ref $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l103 externref)
    (local $l104 i32)
    (local $l105 i32)
    (local $l106 (ref null $d0))
    (local $l107 (ref $d0))
    (local $l108 i32)
    (local $l109 i32)
    (local $l110 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g8
      local.set $l103
      (local.set $l101 (i32.load offset=8 (i32.const 0)))
      (local.set $l102 (i32.load offset=16 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      call $h9
      local.set $l106
      local.set $l105
      local.set $l104
      (local.set $l107 (ref.as_non_null (local.get $l106)))
      (local.set $l108 (local.get $l104))
      (local.set $l109 (local.get $l105))
      (local.set $l110 (local.get $l107))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l108
    local.get $l109
    (ref.as_non_null (local.get $l110))
  )
  (func $h10 (param $p0 i32) (param $p1 i32) (param $p2 (ref null $d0)) (result i32 i32 externref)
    (local $l1 externref)
    local.get $p2
    call $h2
    local.set $l1
    local.get $p0
    local.get $p1
    local.get $l1
  )
  (func $f9 (export "f9") (param $p0 externref) (param $p1 i32) (param $p2 i32) (param $p3 (ref $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l103 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      local.get $p3
      call $h10
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      call $g9
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h11 (param $p0 i32) (param $p1 externref) (param $p2 f64) (result i32 (ref null $d0) f64)
    (local $l1 (ref null $d0))
    (local $l2 f64)
    (local $l3 (ref null $d0))
    (local $l4 (ref $d0))
    (if (i32.eq (local.get $p0) (i32.const 1)) (then
    local.get $p1
    call $h1
    local.set $l3
    (local.set $l4 (ref.as_non_null (local.get $l3)))
    (local.set $l1 (local.get $l4))
    ))
    (if (i32.eq (local.get $p0) (i32.const 2)) (then
    (local.set $l2 (local.get $p2))
    ))
    local.get $p0
    local.get $l1
    local.get $l2
  )
  (func $f10 (export "f10") (param $p0 externref) (result i32 (ref null $d0) f64)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 externref)
    (local $l103 f64)
    (local $l104 i32)
    (local $l105 (ref null $d0))
    (local $l106 f64)
    (local $l107 i32)
    (local $l108 (ref null $d0))
    (local $l109 f64)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g10
      local.set $l102
      (local.set $l101 (i32.load offset=8 (i32.const 0)))
      (local.set $l103 (f64.load offset=16 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      call $h11
      local.set $l106
      local.set $l105
      local.set $l104
      (local.set $l107 (local.get $l104))
      (local.set $l108 (local.get $l105))
      (local.set $l109 (local.get $l106))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l107
    local.get $l108
    local.get $l109
  )
  (func $h12 (param $p0 i32) (param $p1 (ref null $d0)) (param $p2 f64) (result i32 externref f64)
    (local $l1 i32)
    (local $l2 externref)
    (local $l3 f64)
    (local $l4 externref)
    (local.set $l1 (local.get $p0))
    (if (i32.eq (local.get $p0) (i32.const 1)) (then
    local.get $p1
    call $h2
    local.set $l4
    (local.set $l2 (local.get $l4))
    ))
    (if (i32.eq (local.get $p0) (i32.const 2)) (then
    (local.set $l3 (local.get $p2))
    ))
    local.get $l1
    local.get $l2
    local.get $l3
  )
  (func $f11 (export "f11") (param $p0 externref) (param $p1 i32) (param $p2 (ref null $d0)) (param $p3 f64)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 externref)
    (local $l103 f64)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      local.get $p3
      call $h12
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      call $g11
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $f12 (export "f12") (param $p0 externref) (param $p1 (ref $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      call $h2
      local.set $l101
      local.get $p0
      local.get $l101
      call $g12
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $f14 (export "f14") (param $p0 externref) (param $p1 (ref $d0)) (result (ref $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 externref)
    (local $l102 externref)
    (local $l103 (ref null $d0))
    (local $l104 (ref $d0))
    (local $l105 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      call $h2
      local.set $l101
      local.get $p0
      local.get $l101
      call $g14
      local.set $l102
      local.get $l102
      call $h1
      local.set $l103
      (local.set $l104 (ref.as_non_null (local.get $l103)))
      (local.set $l105 (local.get $l104))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    (ref.as_non_null (local.get $l105))
  )
)
