(module
  (type $d0 (array (mut i16)))
  (type $d1 (array (mut i8)))
  (type $d2 (struct (field f64) (field f64) (field (ref null $d0))))
  (type $d3 (array (mut (ref null $d2))))
  (type $d4 (struct (field i32) (field f64) (field f64) (field (ref null $d0))))
  (type $d5 (array (mut (ref null $d4))))
  (type $d6 (struct (field f64) (field f64) (field (ref null $d0)) (field i32) (field f64) (field f64) (field (ref null $d0)) (field i32) (field (ref $d0)) (field (ref null $d0)) (field (ref null $d1)) (field externref) (field i32) (field i32)))
  (type $d7 (array (mut (ref null $d6))))
  (type $d8 (struct (field i32) (field f64) (field f64) (field (ref null $d0)) (field i32)))
  (type $d9 (array (mut (ref null $d8))))
  (import "tw:glue" "g0" (func $g0 (param externref) (result externref)))
  (import "tw:glue" "g1" (func $g1 (param externref f64 f64 externref)))
  (import "tw:glue" "g2" (func $g2 (param externref) (result externref)))
  (import "tw:glue" "g3" (func $g3 (param externref i32 f64 f64 externref)))
  (import "tw:glue" "g4" (func $g4 (param externref) (result externref)))
  (import "tw:glue" "g5" (func $g5 (param externref i32 f64 f64 externref)))
  (import "tw:glue" "r6" (func $r6 (param externref) (result i32)))
  (import "tw:glue" "g8" (func $g8 (param externref) (result i32 externref externref i32 i32 externref)))
  (import "tw:glue" "g9" (func $g9 (param externref i32 externref externref i32 i32 externref)))
  (import "tw:glue" "g10" (func $g10 (param externref) (result f64 f64 externref i32 f64 f64 externref i32 externref externref i32 i32 externref i32 i32)))
  (import "tw:glue" "g11" (func $g11 (param externref f64 f64 externref i32 f64 f64 externref i32 externref externref i32 i32 externref i32 i32)))
  (import "tw:glue" "g12" (func $g12 (param externref) (result i32 i32 externref externref i32 i32 externref)))
  (import "tw:glue" "g13" (func $g13 (param externref i32 i32 externref externref i32 i32 externref)))
  (import "tw:glue" "g14" (func $g14 (param externref) (result externref)))
  (import "tw:glue" "g15" (func $g15 (param externref i32 externref)))
  (import "tw:glue" "g16" (func $g16 (param externref) (result externref)))
  (import "tw:glue" "g17" (func $g17 (param externref externref i32)))
  (import "tw:glue" "g18" (func $g18 (param externref) (result externref)))
  (import "tw:glue" "g19" (func $g19 (param externref i32 f64 f64 externref)))
  (import "tw:glue" "g20" (func $g20 (param externref) (result i32)))
  (import "tw:glue" "g21" (func $g21 (param externref i32 i32 i32)))
  (import "tw:glue" "g22" (func $g22 (param externref) (result i32)))
  (import "tw:glue" "g23" (func $g23 (param externref i32 i32 i32)))
  (import "tw:glue" "g24" (func $g24 (param externref) (result i32)))
  (import "tw:glue" "g25" (func $g25 (param externref i32 i32 i32)))
  (import "tw:glue" "g26" (func $g26 (param externref) (result i32 f64 f64 externref externref i32)))
  (import "tw:glue" "g27" (func $g27 (param externref i32 f64 f64 externref externref i32)))
  (import "tw:glue" "g28" (func $g28 (param externref f64 f64 externref)))
  (import "tw:glue" "g29" (func $g29 (param externref externref)))
  (import "tw:glue" "g31" (func $g31 (param externref) (result i32)))
  (import "tw:glue" "g32" (func $g32 (param externref i32 i32 i32)))
  (import "tw:glue" "g35" (func $g35 (param externref externref)))
  (import "tw:glue" "g36" (func $g36 (param f64 f64 externref) (result externref)))
  (import "tw:glue" "g37" (func $g37 (param i32 f64 f64 externref) (result externref)))
  (import "tw:glue" "g38" (func $g38 (param externref) (result externref)))
  (import "tw:glue" "g39" (func $g39 (param externref) (result externref)))
  (import "tw:glue" "g40" (func $g40 (param externref) (result externref)))
  (import "tw:glue" "g41" (func $g41 (param externref i32) (result externref)))
  (import "tw:glue" "g42" (func $g42 (param externref f64 f64 externref) (result externref)))
  (import "tw:glue" "g45" (func $g45 (param externref) (result externref)))
  (import "tw:glue" "g46" (func $g46 (param externref f64 f64 externref)))
  (import "tw:glue" "throw_value" (func $throw_value (param externref)))
  (import "wasm:js-string" "length" (func $js_length (param externref) (result i32)))
  (import "wasm:js-string" "fromCharCodeArray" (func $js_from (param (ref null $d0)) (param i32 i32) (result (ref extern))))
  (import "wasm:js-string" "intoCharCodeArray" (func $js_into (param externref) (param (ref null $d0)) (param i32) (result i32)))
  (type $ft0 (func (param anyref f64 f64 (ref null $d0)) (result f64 f64 (ref null $d0))))
  (type $ft1 (func (param f64 f64 (ref null $d0)) (result f64 f64 (ref null $d0))))
  (type $ft2 (func (param f64 f64 (ref null $d0) i32 f64 f64 (ref null $d0) i32 (ref $d0) (ref null $d0) (ref null $d1) externref i32 i32) (result f64 f64 (ref null $d0) i32 f64 f64 (ref null $d0) i32 (ref $d0) (ref null $d0) (ref null $d1) externref i32 i32)))
  (type $ft3 (func (param i32 i32 (ref $d0) (ref null $d0) (ref null $d1) externref) (result i32 i32 (ref $d0) (ref null $d0) (ref null $d1) externref)))
  (type $ft4 (func (param (ref $d3)) (result (ref $d3))))
  (type $ft5 (func (param i32 f64 f64 (ref null $d0) i32) (result i32 f64 f64 (ref null $d0) i32)))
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
  (func (export "rethrow_uncatchable") (param $e externref)
    (block $caught (try_table (catch_all $caught) (call $throw_value (local.get $e)))))
  (table $entries (export "entries") 6 funcref)
  (func (export "a16get") (param $a (ref null $d0)) (param $i i32) (result i32) (array.get_u $d0 (local.get $a) (local.get $i)))
  (func (export "a16set") (param $a (ref null $d0)) (param $i i32) (param $v i32) (array.set $d0 (local.get $a) (local.get $i) (local.get $v)))
  (func $h2 (param $p0 externref) (result (ref null $d0))
    (local $l1 (ref null $d0))
    (if (ref.is_null (local.get $p0)) (then (return (ref.null $d0))))
    (local.set $l1 (array.new_default $d0 (call $js_length (local.get $p0))))
    (drop (call $js_into (local.get $p0) (local.get $l1) (i32.const 0)))
    local.get $l1
  )
  (func $h1 (param $p0 f64) (param $p1 f64) (param $p2 externref) (result f64 f64 (ref null $d0))
    (local $l1 (ref null $d0))
    local.get $p2
    call $h2
    local.set $l1
    local.get $p0
    local.get $p1
    local.get $l1
  )
  (func $f0 (export "f0") (param $p0 externref) (result f64 f64 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 f64)
    (local $l102 f64)
    (local $l103 externref)
    (local $l104 f64)
    (local $l105 f64)
    (local $l106 (ref null $d0))
    (local $l107 f64)
    (local $l108 f64)
    (local $l109 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g0
      local.set $l103
      (local.set $l101 (f64.load offset=8 (i32.const 0)))
      (local.set $l102 (f64.load offset=16 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      call $h1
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
  (func $h4 (param $p0 (ref null $d0)) (result externref)
    (if (result externref) (ref.is_null (local.get $p0)) (then (ref.null extern)) (else (call $js_from (local.get $p0) (i32.const 0) (array.len (local.get $p0)))))
  )
  (func $h3 (param $p0 f64) (param $p1 f64) (param $p2 (ref null $d0)) (result f64 f64 externref)
    (local $l1 externref)
    local.get $p2
    call $h4
    local.set $l1
    local.get $p0
    local.get $p1
    local.get $l1
  )
  (func $f1 (export "f1") (param $p0 externref) (param $p1 f64) (param $p2 f64) (param $p3 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 f64)
    (local $l102 f64)
    (local $l103 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      local.get $p3
      call $h3
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      call $g1
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h5 (param $p0 i32) (param $p1 f64) (param $p2 f64) (param $p3 externref) (result i32 f64 f64 (ref null $d0))
    (local $l1 (ref null $d0))
    local.get $p3
    call $h2
    local.set $l1
    local.get $p0
    local.get $p1
    local.get $p2
    local.get $l1
  )
  (func $f2 (export "f2") (param $p0 externref) (result i32 f64 f64 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 f64)
    (local $l103 f64)
    (local $l104 externref)
    (local $l105 i32)
    (local $l106 f64)
    (local $l107 f64)
    (local $l108 (ref null $d0))
    (local $l109 i32)
    (local $l110 f64)
    (local $l111 f64)
    (local $l112 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g2
      local.set $l104
      (local.set $l101 (i32.load offset=8 (i32.const 0)))
      (local.set $l102 (f64.load offset=16 (i32.const 0)))
      (local.set $l103 (f64.load offset=24 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      call $h5
      local.set $l108
      local.set $l107
      local.set $l106
      local.set $l105
      (local.set $l109 (local.get $l105))
      (local.set $l110 (local.get $l106))
      (local.set $l111 (local.get $l107))
      (local.set $l112 (local.get $l108))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l109
    local.get $l110
    local.get $l111
    local.get $l112
  )
  (func $h6 (param $p0 i32) (param $p1 f64) (param $p2 f64) (param $p3 (ref null $d0)) (result i32 f64 f64 externref)
    (local $l1 externref)
    local.get $p3
    call $h4
    local.set $l1
    local.get $p0
    local.get $p1
    local.get $p2
    local.get $l1
  )
  (func $f3 (export "f3") (param $p0 externref) (param $p1 i32) (param $p2 f64) (param $p3 f64) (param $p4 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 f64)
    (local $l103 f64)
    (local $l104 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      local.get $p3
      local.get $p4
      call $h6
      local.set $l104
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      call $g3
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $f4 (export "f4") (param $p0 externref) (result i32 f64 f64 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 f64)
    (local $l103 f64)
    (local $l104 externref)
    (local $l105 i32)
    (local $l106 f64)
    (local $l107 f64)
    (local $l108 (ref null $d0))
    (local $l109 i32)
    (local $l110 f64)
    (local $l111 f64)
    (local $l112 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g4
      local.set $l104
      (local.set $l101 (i32.load offset=8 (i32.const 0)))
      (local.set $l102 (f64.load offset=16 (i32.const 0)))
      (local.set $l103 (f64.load offset=24 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      call $h5
      local.set $l108
      local.set $l107
      local.set $l106
      local.set $l105
      (local.set $l109 (local.get $l105))
      (local.set $l110 (local.get $l106))
      (local.set $l111 (local.get $l107))
      (local.set $l112 (local.get $l108))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l109
    local.get $l110
    local.get $l111
    local.get $l112
  )
  (func $f5 (export "f5") (param $p0 externref) (param $p1 i32) (param $p2 f64) (param $p3 f64) (param $p4 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 f64)
    (local $l103 f64)
    (local $l104 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      local.get $p3
      local.get $p4
      call $h6
      local.set $l104
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      call $g5
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $f6 (export "f6") (param $p0 externref) (result i32 i32)
    (local $l1 i32)
    (local.set $l1 (call $r6 (local.get $p0)))
    local.get $l1
    (i32.load offset=8 (i32.const 0))
  )
  (func $h8 (param $p0 externref) (result (ref null $d0))
    (local $l1 (ref null $d0))
    (if (ref.is_null (local.get $p0)) (then (return (ref.null $d0))))
    (local.set $l1 (array.new_default $d0 (call $js_length (local.get $p0))))
    (drop (call $js_into (local.get $p0) (local.get $l1) (i32.const 0)))
    local.get $l1
  )
  (func $h9 (param $p0 i32) (param $p1 i32) (result (ref null $d1))
    (local $l1 (ref null $d1))
    (local $l2 i32)
    (if (i32.eq (local.get $p1) (i32.const -1)) (then (return (ref.null $d1))))
    (local.set $l1 (array.new_default $d1 (local.get $p1)))
    (block $b (loop $l (br_if $b (i32.ge_u (local.get $l2) (local.get $p1))) (array.set $d1 (local.get $l1) (local.get $l2) (i32.load8_u (i32.add (local.get $p0) (i32.mul (local.get $l2) (i32.const 1))))) (local.set $l2 (i32.add (local.get $l2) (i32.const 1))) (br $l)))
    local.get $l1
  )
  (func $h7 (param $p0 i32) (param $p1 externref) (param $p2 externref) (param $p3 i32) (param $p4 i32) (param $p5 externref) (result i32 (ref null $d0) (ref null $d0) (ref null $d1) externref)
    (local $l1 (ref null $d0))
    (local $l2 (ref $d0))
    (local $l3 (ref null $d0))
    (local $l4 (ref null $d1))
    local.get $p1
    call $h8
    local.set $l1
    (local.set $l2 (ref.as_non_null (local.get $l1)))
    local.get $p2
    call $h2
    local.set $l3
    local.get $p3
    local.get $p4
    call $h9
    local.set $l4
    local.get $p0
    local.get $l2
    local.get $l3
    local.get $l4
    local.get $p5
  )
  (func $f8 (export "f8") (param $p0 externref) (result i32 (ref $d0) (ref null $d0) (ref null $d1) externref)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 externref)
    (local $l103 externref)
    (local $l104 i32)
    (local $l105 i32)
    (local $l106 externref)
    (local $l107 i32)
    (local $l108 (ref null $d0))
    (local $l109 (ref null $d0))
    (local $l110 (ref null $d1))
    (local $l111 externref)
    (local $l112 (ref $d0))
    (local $l113 i32)
    (local $l114 (ref null $d0))
    (local $l115 (ref null $d0))
    (local $l116 (ref null $d1))
    (local $l117 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g8
      local.set $l106
      local.set $l105
      local.set $l104
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      local.get $l105
      local.get $l106
      call $h7
      local.set $l111
      local.set $l110
      local.set $l109
      local.set $l108
      local.set $l107
      (local.set $l112 (ref.as_non_null (local.get $l108)))
      (local.set $l113 (local.get $l107))
      (local.set $l114 (local.get $l112))
      (local.set $l115 (local.get $l109))
      (local.set $l116 (local.get $l110))
      (local.set $l117 (local.get $l111))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l113
    (ref.as_non_null (local.get $l114))
    local.get $l115
    local.get $l116
    local.get $l117
  )
  (func $h11 (param $p0 (ref null $d0)) (result externref)
    (if (result externref) (ref.is_null (local.get $p0)) (then (ref.null extern)) (else (call $js_from (local.get $p0) (i32.const 0) (array.len (local.get $p0)))))
  )
  (func $h12 (param $p0 (ref null $d1)) (result i32 i32)
    (local $l1 i32)
    (local $l2 i32)
    (local $l3 i32)
    (if (ref.is_null (local.get $p0)) (then (return (i32.const 0) (i32.const -1))))
    (local.set $l1 (array.len (local.get $p0)))
    (local.set $l2 (call $salloc (i32.mul (local.get $l1) (i32.const 1)) (i32.const 1)))
    (block $b (loop $l (br_if $b (i32.ge_u (local.get $l3) (local.get $l1))) (i32.store8 (i32.add (local.get $l2) (i32.mul (local.get $l3) (i32.const 1))) (array.get_u $d1 (local.get $p0) (local.get $l3))) (local.set $l3 (i32.add (local.get $l3) (i32.const 1))) (br $l)))
    local.get $l2
    local.get $l1
  )
  (func $h10 (param $p0 i32) (param $p1 (ref null $d0)) (param $p2 (ref null $d0)) (param $p3 (ref null $d1)) (param $p4 externref) (result i32 externref externref i32 i32 externref)
    (local $l1 externref)
    (local $l2 externref)
    (local $l3 i32)
    (local $l4 i32)
    local.get $p1
    call $h11
    local.set $l1
    local.get $p2
    call $h4
    local.set $l2
    local.get $p3
    call $h12
    local.set $l4
    local.set $l3
    local.get $p0
    local.get $l1
    local.get $l2
    local.get $l3
    local.get $l4
    local.get $p4
  )
  (func $f9 (export "f9") (param $p0 externref) (param $p1 i32) (param $p2 (ref $d0)) (param $p3 (ref null $d0)) (param $p4 (ref null $d1)) (param $p5 externref)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 externref)
    (local $l103 externref)
    (local $l104 i32)
    (local $l105 i32)
    (local $l106 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      local.get $p3
      local.get $p4
      local.get $p5
      call $h10
      local.set $l106
      local.set $l105
      local.set $l104
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      local.get $l105
      local.get $l106
      call $g9
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h13 (param $p0 f64) (param $p1 f64) (param $p2 externref) (param $p3 i32) (param $p4 f64) (param $p5 f64) (param $p6 externref) (param $p7 i32) (param $p8 externref) (param $p9 externref) (param $p10 i32) (param $p11 i32) (param $p12 externref) (param $p13 i32) (param $p14 i32) (result f64 f64 (ref null $d0) i32 f64 f64 (ref null $d0) i32 (ref null $d0) (ref null $d0) (ref null $d1) externref i32 i32)
    (local $l1 f64)
    (local $l2 f64)
    (local $l3 (ref null $d0))
    (local $l4 i32)
    (local $l5 f64)
    (local $l6 f64)
    (local $l7 (ref null $d0))
    (local $l8 i32)
    (local $l9 (ref null $d0))
    (local $l10 (ref null $d0))
    (local $l11 (ref null $d1))
    (local $l12 externref)
    (local $l13 (ref $d0))
    local.get $p0
    local.get $p1
    local.get $p2
    call $h1
    local.set $l3
    local.set $l2
    local.set $l1
    local.get $p3
    local.get $p4
    local.get $p5
    local.get $p6
    call $h5
    local.set $l7
    local.set $l6
    local.set $l5
    local.set $l4
    local.get $p7
    local.get $p8
    local.get $p9
    local.get $p10
    local.get $p11
    local.get $p12
    call $h7
    local.set $l12
    local.set $l11
    local.set $l10
    local.set $l9
    local.set $l8
    (local.set $l13 (ref.as_non_null (local.get $l9)))
    local.get $l1
    local.get $l2
    local.get $l3
    local.get $l4
    local.get $l5
    local.get $l6
    local.get $l7
    local.get $l8
    local.get $l13
    local.get $l10
    local.get $l11
    local.get $l12
    local.get $p13
    local.get $p14
  )
  (func $f10 (export "f10") (param $p0 externref) (result f64 f64 (ref null $d0) i32 f64 f64 (ref null $d0) i32 (ref $d0) (ref null $d0) (ref null $d1) externref i32 i32)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 f64)
    (local $l102 f64)
    (local $l103 externref)
    (local $l104 i32)
    (local $l105 f64)
    (local $l106 f64)
    (local $l107 externref)
    (local $l108 i32)
    (local $l109 externref)
    (local $l110 externref)
    (local $l111 i32)
    (local $l112 i32)
    (local $l113 externref)
    (local $l114 i32)
    (local $l115 i32)
    (local $l116 f64)
    (local $l117 f64)
    (local $l118 (ref null $d0))
    (local $l119 i32)
    (local $l120 f64)
    (local $l121 f64)
    (local $l122 (ref null $d0))
    (local $l123 i32)
    (local $l124 (ref null $d0))
    (local $l125 (ref null $d0))
    (local $l126 (ref null $d1))
    (local $l127 externref)
    (local $l128 i32)
    (local $l129 i32)
    (local $l130 (ref $d0))
    (local $l131 f64)
    (local $l132 f64)
    (local $l133 (ref null $d0))
    (local $l134 i32)
    (local $l135 f64)
    (local $l136 f64)
    (local $l137 (ref null $d0))
    (local $l138 i32)
    (local $l139 (ref null $d0))
    (local $l140 (ref null $d0))
    (local $l141 (ref null $d1))
    (local $l142 externref)
    (local $l143 i32)
    (local $l144 i32)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g10
      local.set $l115
      local.set $l114
      local.set $l113
      local.set $l112
      local.set $l111
      local.set $l110
      local.set $l109
      local.set $l108
      local.set $l107
      local.set $l106
      local.set $l105
      local.set $l104
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      local.get $l105
      local.get $l106
      local.get $l107
      local.get $l108
      local.get $l109
      local.get $l110
      local.get $l111
      local.get $l112
      local.get $l113
      local.get $l114
      local.get $l115
      call $h13
      local.set $l129
      local.set $l128
      local.set $l127
      local.set $l126
      local.set $l125
      local.set $l124
      local.set $l123
      local.set $l122
      local.set $l121
      local.set $l120
      local.set $l119
      local.set $l118
      local.set $l117
      local.set $l116
      (local.set $l130 (ref.as_non_null (local.get $l124)))
      (local.set $l131 (local.get $l116))
      (local.set $l132 (local.get $l117))
      (local.set $l133 (local.get $l118))
      (local.set $l134 (local.get $l119))
      (local.set $l135 (local.get $l120))
      (local.set $l136 (local.get $l121))
      (local.set $l137 (local.get $l122))
      (local.set $l138 (local.get $l123))
      (local.set $l139 (local.get $l130))
      (local.set $l140 (local.get $l125))
      (local.set $l141 (local.get $l126))
      (local.set $l142 (local.get $l127))
      (local.set $l143 (local.get $l128))
      (local.set $l144 (local.get $l129))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l131
    local.get $l132
    local.get $l133
    local.get $l134
    local.get $l135
    local.get $l136
    local.get $l137
    local.get $l138
    (ref.as_non_null (local.get $l139))
    local.get $l140
    local.get $l141
    local.get $l142
    local.get $l143
    local.get $l144
  )
  (func $h14 (param $p0 f64) (param $p1 f64) (param $p2 (ref null $d0)) (param $p3 i32) (param $p4 f64) (param $p5 f64) (param $p6 (ref null $d0)) (param $p7 i32) (param $p8 (ref null $d0)) (param $p9 (ref null $d0)) (param $p10 (ref null $d1)) (param $p11 externref) (param $p12 i32) (param $p13 i32) (result f64 f64 externref i32 f64 f64 externref i32 externref externref i32 i32 externref i32 i32)
    (local $l1 f64)
    (local $l2 f64)
    (local $l3 externref)
    (local $l4 i32)
    (local $l5 f64)
    (local $l6 f64)
    (local $l7 externref)
    (local $l8 i32)
    (local $l9 externref)
    (local $l10 externref)
    (local $l11 i32)
    (local $l12 i32)
    (local $l13 externref)
    local.get $p0
    local.get $p1
    local.get $p2
    call $h3
    local.set $l3
    local.set $l2
    local.set $l1
    local.get $p3
    local.get $p4
    local.get $p5
    local.get $p6
    call $h6
    local.set $l7
    local.set $l6
    local.set $l5
    local.set $l4
    local.get $p7
    local.get $p8
    local.get $p9
    local.get $p10
    local.get $p11
    call $h10
    local.set $l13
    local.set $l12
    local.set $l11
    local.set $l10
    local.set $l9
    local.set $l8
    local.get $l1
    local.get $l2
    local.get $l3
    local.get $l4
    local.get $l5
    local.get $l6
    local.get $l7
    local.get $l8
    local.get $l9
    local.get $l10
    local.get $l11
    local.get $l12
    local.get $l13
    local.get $p12
    local.get $p13
  )
  (func $f11 (export "f11") (param $p0 externref) (param $p1 f64) (param $p2 f64) (param $p3 (ref null $d0)) (param $p4 i32) (param $p5 f64) (param $p6 f64) (param $p7 (ref null $d0)) (param $p8 i32) (param $p9 (ref $d0)) (param $p10 (ref null $d0)) (param $p11 (ref null $d1)) (param $p12 externref) (param $p13 i32) (param $p14 i32)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 f64)
    (local $l102 f64)
    (local $l103 externref)
    (local $l104 i32)
    (local $l105 f64)
    (local $l106 f64)
    (local $l107 externref)
    (local $l108 i32)
    (local $l109 externref)
    (local $l110 externref)
    (local $l111 i32)
    (local $l112 i32)
    (local $l113 externref)
    (local $l114 i32)
    (local $l115 i32)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      local.get $p3
      local.get $p4
      local.get $p5
      local.get $p6
      local.get $p7
      local.get $p8
      local.get $p9
      local.get $p10
      local.get $p11
      local.get $p12
      local.get $p13
      local.get $p14
      call $h14
      local.set $l115
      local.set $l114
      local.set $l113
      local.set $l112
      local.set $l111
      local.set $l110
      local.set $l109
      local.set $l108
      local.set $l107
      local.set $l106
      local.set $l105
      local.set $l104
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      local.get $l105
      local.get $l106
      local.get $l107
      local.get $l108
      local.get $l109
      local.get $l110
      local.get $l111
      local.get $l112
      local.get $l113
      local.get $l114
      local.get $l115
      call $g11
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h15 (param $p0 i32) (param $p1 i32) (param $p2 externref) (param $p3 externref) (param $p4 i32) (param $p5 i32) (param $p6 externref) (result i32 i32 (ref null $d0) (ref null $d0) (ref null $d1) externref)
    (local $l1 (ref null $d0))
    (local $l2 (ref $d0))
    (local $l3 (ref null $d0))
    (local $l4 (ref null $d1))
    local.get $p2
    call $h8
    local.set $l1
    (local.set $l2 (ref.as_non_null (local.get $l1)))
    local.get $p3
    call $h2
    local.set $l3
    local.get $p4
    local.get $p5
    call $h9
    local.set $l4
    local.get $p0
    local.get $p1
    local.get $l2
    local.get $l3
    local.get $l4
    local.get $p6
  )
  (func $f12 (export "f12") (param $p0 externref) (result i32 i32 (ref $d0) (ref null $d0) (ref null $d1) externref)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l103 externref)
    (local $l104 externref)
    (local $l105 i32)
    (local $l106 i32)
    (local $l107 externref)
    (local $l108 i32)
    (local $l109 i32)
    (local $l110 (ref null $d0))
    (local $l111 (ref null $d0))
    (local $l112 (ref null $d1))
    (local $l113 externref)
    (local $l114 (ref $d0))
    (local $l115 i32)
    (local $l116 i32)
    (local $l117 (ref null $d0))
    (local $l118 (ref null $d0))
    (local $l119 (ref null $d1))
    (local $l120 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g12
      local.set $l107
      local.set $l106
      local.set $l105
      local.set $l104
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      local.get $l105
      local.get $l106
      local.get $l107
      call $h15
      local.set $l113
      local.set $l112
      local.set $l111
      local.set $l110
      local.set $l109
      local.set $l108
      (local.set $l114 (ref.as_non_null (local.get $l110)))
      (local.set $l115 (local.get $l108))
      (local.set $l116 (local.get $l109))
      (local.set $l117 (local.get $l114))
      (local.set $l118 (local.get $l111))
      (local.set $l119 (local.get $l112))
      (local.set $l120 (local.get $l113))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l115
    local.get $l116
    (ref.as_non_null (local.get $l117))
    local.get $l118
    local.get $l119
    local.get $l120
  )
  (func $h16 (param $p0 i32) (param $p1 i32) (param $p2 (ref null $d0)) (param $p3 (ref null $d0)) (param $p4 (ref null $d1)) (param $p5 externref) (result i32 i32 externref externref i32 i32 externref)
    (local $l1 externref)
    (local $l2 externref)
    (local $l3 i32)
    (local $l4 i32)
    local.get $p2
    call $h11
    local.set $l1
    local.get $p3
    call $h4
    local.set $l2
    local.get $p4
    call $h12
    local.set $l4
    local.set $l3
    local.get $p0
    local.get $p1
    local.get $l1
    local.get $l2
    local.get $l3
    local.get $l4
    local.get $p5
  )
  (func $f13 (export "f13") (param $p0 externref) (param $p1 i32) (param $p2 i32) (param $p3 (ref $d0)) (param $p4 (ref null $d0)) (param $p5 (ref null $d1)) (param $p6 externref)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l103 externref)
    (local $l104 externref)
    (local $l105 i32)
    (local $l106 i32)
    (local $l107 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      local.get $p3
      local.get $p4
      local.get $p5
      local.get $p6
      call $h16
      local.set $l107
      local.set $l106
      local.set $l105
      local.set $l104
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      local.get $l105
      local.get $l106
      local.get $l107
      call $g13
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h17 (param $p0 i32) (param $p1 externref) (result i32 (ref null $d0))
    (local $l1 (ref null $d0))
    local.get $p1
    call $h2
    local.set $l1
    local.get $p0
    local.get $l1
  )
  (func $f14 (export "f14") (param $p0 externref) (result i32 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 externref)
    (local $l103 i32)
    (local $l104 (ref null $d0))
    (local $l105 i32)
    (local $l106 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g14
      local.set $l102
      (local.set $l101 (i32.load offset=8 (i32.const 0)))
      local.get $l101
      local.get $l102
      call $h17
      local.set $l104
      local.set $l103
      (local.set $l105 (local.get $l103))
      (local.set $l106 (local.get $l104))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l105
    local.get $l106
  )
  (func $h18 (param $p0 i32) (param $p1 (ref null $d0)) (result i32 externref)
    (local $l1 externref)
    local.get $p1
    call $h4
    local.set $l1
    local.get $p0
    local.get $l1
  )
  (func $f15 (export "f15") (param $p0 externref) (param $p1 i32) (param $p2 (ref null $d0))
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
      call $h18
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      call $g15
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h19 (param $p0 externref) (param $p1 i32) (result (ref null $d0) i32)
    (local $l1 (ref null $d0))
    local.get $p0
    call $h2
    local.set $l1
    local.get $l1
    local.get $p1
  )
  (func $f16 (export "f16") (param $p0 externref) (result (ref null $d0) i32)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 externref)
    (local $l102 i32)
    (local $l103 (ref null $d0))
    (local $l104 i32)
    (local $l105 (ref null $d0))
    (local $l106 i32)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g16
      local.set $l101
      (local.set $l102 (i32.load offset=8 (i32.const 0)))
      local.get $l101
      local.get $l102
      call $h19
      local.set $l104
      local.set $l103
      (local.set $l105 (local.get $l103))
      (local.set $l106 (local.get $l104))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l105
    local.get $l106
  )
  (func $h20 (param $p0 (ref null $d0)) (param $p1 i32) (result externref i32)
    (local $l1 externref)
    local.get $p0
    call $h4
    local.set $l1
    local.get $l1
    local.get $p1
  )
  (func $f17 (export "f17") (param $p0 externref) (param $p1 (ref null $d0)) (param $p2 i32)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 externref)
    (local $l102 i32)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      call $h20
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      call $g17
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h21 (param $p0 i32) (param $p1 f64) (param $p2 f64) (param $p3 externref) (result i32 f64 f64 (ref null $d0))
    (local $l1 f64)
    (local $l2 f64)
    (local $l3 (ref null $d0))
    local.get $p1
    local.get $p2
    local.get $p3
    call $h1
    local.set $l3
    local.set $l2
    local.set $l1
    local.get $p0
    local.get $l1
    local.get $l2
    local.get $l3
  )
  (func $f18 (export "f18") (param $p0 externref) (result i32 f64 f64 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 f64)
    (local $l103 f64)
    (local $l104 externref)
    (local $l105 i32)
    (local $l106 f64)
    (local $l107 f64)
    (local $l108 (ref null $d0))
    (local $l109 i32)
    (local $l110 f64)
    (local $l111 f64)
    (local $l112 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g18
      local.set $l104
      (local.set $l101 (i32.load offset=8 (i32.const 0)))
      (local.set $l102 (f64.load offset=16 (i32.const 0)))
      (local.set $l103 (f64.load offset=24 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      call $h21
      local.set $l108
      local.set $l107
      local.set $l106
      local.set $l105
      (local.set $l109 (local.get $l105))
      (local.set $l110 (local.get $l106))
      (local.set $l111 (local.get $l107))
      (local.set $l112 (local.get $l108))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l109
    local.get $l110
    local.get $l111
    local.get $l112
  )
  (func $h22 (param $p0 i32) (param $p1 f64) (param $p2 f64) (param $p3 (ref null $d0)) (result i32 f64 f64 externref)
    (local $l1 f64)
    (local $l2 f64)
    (local $l3 externref)
    local.get $p1
    local.get $p2
    local.get $p3
    call $h3
    local.set $l3
    local.set $l2
    local.set $l1
    local.get $p0
    local.get $l1
    local.get $l2
    local.get $l3
  )
  (func $f19 (export "f19") (param $p0 externref) (param $p1 i32) (param $p2 f64) (param $p3 f64) (param $p4 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 f64)
    (local $l103 f64)
    (local $l104 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      local.get $p3
      local.get $p4
      call $h22
      local.set $l104
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      call $g19
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h23 (param $p0 i32) (param $p1 i32) (param $p2 i32) (result (ref null $d3))
    (local $l1 (ref null $d3))
    (local $l2 i32)
    (local $l3 i32)
    (local $l4 i32)
    (local $l5 f64)
    (local $l6 f64)
    (local $l7 externref)
    (local $l8 f64)
    (local $l9 f64)
    (local $l10 (ref null $d0))
    (local $l11 (ref null $d2))
    (if (i32.eq (local.get $p2) (i32.const -1)) (then (return (ref.null $d3))))
    (if (i32.eqz (local.get $p2)) (then (return (array.new_fixed $d3 0))))
    (block $b (loop $l
    (br_if $b (i32.ge_u (local.get $l2) (local.get $p2)))
    (local.set $l3 (i32.add (local.get $p0) (i32.mul (local.get $l2) (i32.const 16))))
    (local.set $l4 (i32.add (local.get $p1) (i32.mul (local.get $l2) (i32.const 1))))
    (local.set $l5 (f64.load offset=0 (local.get $l3)))
    (local.set $l6 (f64.load offset=8 (local.get $l3)))
    (local.set $l7 (table.get $st (i32.add (local.get $l4) (i32.const 0))))
    local.get $l5
    local.get $l6
    local.get $l7
    call $h1
    local.set $l10
    local.set $l9
    local.set $l8
    local.get $l8
    local.get $l9
    local.get $l10
    struct.new $d2
    local.set $l11
    (if (i32.eqz (local.get $l2)) (then (local.set $l1 (array.new $d3 (local.get $l11) (local.get $p2)))) (else (array.set $d3 (local.get $l1) (local.get $l2) (local.get $l11))))
    (local.set $l2 (i32.add (local.get $l2) (i32.const 1)))
    (br $l)))
    local.get $l1
  )
  (func $f20 (export "f20") (param $p0 externref) (result (ref $d3))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l103 i32)
    (local $l104 (ref null $d3))
    (local $l105 (ref $d3))
    (local $l106 (ref null $d3))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g20
      local.set $l101
      (local.set $l102 (i32.load offset=8 (i32.const 0)))
      (local.set $l103 (i32.load offset=16 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      call $h23
      local.set $l104
      (local.set $l105 (ref.as_non_null (local.get $l104)))
      (local.set $l106 (local.get $l105))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    (ref.as_non_null (local.get $l106))
  )
  (func $h24 (param $p0 (ref null $d3)) (result i32 i32 i32)
    (local $l1 i32)
    (local $l2 i32)
    (local $l3 i32)
    (local $l4 i32)
    (local $l5 i32)
    (local $l6 i32)
    (local $l7 (ref null $d2))
    (local $l8 f64)
    (local $l9 f64)
    (local $l10 (ref null $d0))
    (local $l11 f64)
    (local $l12 f64)
    (local $l13 externref)
    (if (ref.is_null (local.get $p0)) (then (return (i32.const 0) (i32.const 0) (i32.const -1))))
    (local.set $l1 (array.len (local.get $p0)))
    (local.set $l2 (call $salloc (i32.mul (local.get $l1) (i32.const 16)) (i32.const 8)))
    (local.set $l3 (call $stalloc (i32.mul (local.get $l1) (i32.const 1))))
    (block $b (loop $l
    (br_if $b (i32.ge_u (local.get $l4) (local.get $l1)))
    (local.set $l5 (i32.add (local.get $l2) (i32.mul (local.get $l4) (i32.const 16))))
    (local.set $l6 (i32.add (local.get $l3) (i32.mul (local.get $l4) (i32.const 1))))
    (array.get $d3 (local.get $p0) (local.get $l4))
    local.set $l7
    (local.set $l8 (struct.get $d2 0 (local.get $l7)))
    (local.set $l9 (struct.get $d2 1 (local.get $l7)))
    (local.set $l10 (struct.get $d2 2 (local.get $l7)))
    local.get $l8
    local.get $l9
    local.get $l10
    call $h3
    local.set $l13
    local.set $l12
    local.set $l11
    (f64.store offset=0 (local.get $l5) (local.get $l11))
    (f64.store offset=8 (local.get $l5) (local.get $l12))
    (table.set $st (i32.add (local.get $l6) (i32.const 0)) (local.get $l13))
    (local.set $l4 (i32.add (local.get $l4) (i32.const 1)))
    (br $l)))
    local.get $l2
    local.get $l3
    local.get $l1
  )
  (func $f21 (export "f21") (param $p0 externref) (param $p1 (ref $d3))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l103 i32)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      call $h24
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      call $g21
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h25 (param $p0 i32) (param $p1 i32) (param $p2 i32) (result (ref null $d5))
    (local $l1 (ref null $d5))
    (local $l2 i32)
    (local $l3 i32)
    (local $l4 i32)
    (local $l5 i32)
    (local $l6 f64)
    (local $l7 f64)
    (local $l8 externref)
    (local $l9 i32)
    (local $l10 f64)
    (local $l11 f64)
    (local $l12 (ref null $d0))
    (local $l13 (ref null $d4))
    (if (i32.eq (local.get $p2) (i32.const -1)) (then (return (ref.null $d5))))
    (if (i32.eqz (local.get $p2)) (then (return (array.new_fixed $d5 0))))
    (block $b (loop $l
    (br_if $b (i32.ge_u (local.get $l2) (local.get $p2)))
    (local.set $l3 (i32.add (local.get $p0) (i32.mul (local.get $l2) (i32.const 17))))
    (local.set $l4 (i32.add (local.get $p1) (i32.mul (local.get $l2) (i32.const 1))))
    (local.set $l5 (i32.load8_u offset=0 (local.get $l3)))
    (local.set $l6 (f64.load offset=1 (local.get $l3)))
    (local.set $l7 (f64.load offset=9 (local.get $l3)))
    (local.set $l8 (table.get $st (i32.add (local.get $l4) (i32.const 0))))
    local.get $l5
    local.get $l6
    local.get $l7
    local.get $l8
    call $h5
    local.set $l12
    local.set $l11
    local.set $l10
    local.set $l9
    local.get $l9
    local.get $l10
    local.get $l11
    local.get $l12
    struct.new $d4
    local.set $l13
    (if (i32.eqz (local.get $l2)) (then (local.set $l1 (array.new $d5 (local.get $l13) (local.get $p2)))) (else (array.set $d5 (local.get $l1) (local.get $l2) (local.get $l13))))
    (local.set $l2 (i32.add (local.get $l2) (i32.const 1)))
    (br $l)))
    local.get $l1
  )
  (func $f22 (export "f22") (param $p0 externref) (result (ref null $d5))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l103 i32)
    (local $l104 (ref null $d5))
    (local $l105 (ref null $d5))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g22
      local.set $l101
      (local.set $l102 (i32.load offset=8 (i32.const 0)))
      (local.set $l103 (i32.load offset=16 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      call $h25
      local.set $l104
      (local.set $l105 (local.get $l104))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l105
  )
  (func $h26 (param $p0 (ref null $d5)) (result i32 i32 i32)
    (local $l1 i32)
    (local $l2 i32)
    (local $l3 i32)
    (local $l4 i32)
    (local $l5 i32)
    (local $l6 i32)
    (local $l7 (ref null $d4))
    (local $l8 i32)
    (local $l9 f64)
    (local $l10 f64)
    (local $l11 (ref null $d0))
    (local $l12 i32)
    (local $l13 f64)
    (local $l14 f64)
    (local $l15 externref)
    (if (ref.is_null (local.get $p0)) (then (return (i32.const 0) (i32.const 0) (i32.const -1))))
    (local.set $l1 (array.len (local.get $p0)))
    (local.set $l2 (call $salloc (i32.mul (local.get $l1) (i32.const 17)) (i32.const 8)))
    (local.set $l3 (call $stalloc (i32.mul (local.get $l1) (i32.const 1))))
    (block $b (loop $l
    (br_if $b (i32.ge_u (local.get $l4) (local.get $l1)))
    (local.set $l5 (i32.add (local.get $l2) (i32.mul (local.get $l4) (i32.const 17))))
    (local.set $l6 (i32.add (local.get $l3) (i32.mul (local.get $l4) (i32.const 1))))
    (array.get $d5 (local.get $p0) (local.get $l4))
    local.set $l7
    (local.set $l8 (struct.get $d4 0 (local.get $l7)))
    (local.set $l9 (struct.get $d4 1 (local.get $l7)))
    (local.set $l10 (struct.get $d4 2 (local.get $l7)))
    (local.set $l11 (struct.get $d4 3 (local.get $l7)))
    local.get $l8
    local.get $l9
    local.get $l10
    local.get $l11
    call $h6
    local.set $l15
    local.set $l14
    local.set $l13
    local.set $l12
    (i32.store8 offset=0 (local.get $l5) (local.get $l12))
    (f64.store offset=1 (local.get $l5) (local.get $l13))
    (f64.store offset=9 (local.get $l5) (local.get $l14))
    (table.set $st (i32.add (local.get $l6) (i32.const 0)) (local.get $l15))
    (local.set $l4 (i32.add (local.get $l4) (i32.const 1)))
    (br $l)))
    local.get $l2
    local.get $l3
    local.get $l1
  )
  (func $f23 (export "f23") (param $p0 externref) (param $p1 (ref null $d5))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l103 i32)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      call $h26
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      call $g23
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h27 (param $p0 i32) (param $p1 i32) (param $p2 i32) (result (ref null $d7))
    (local $l1 (ref null $d7))
    (local $l2 i32)
    (local $l3 i32)
    (local $l4 i32)
    (local $l5 f64)
    (local $l6 f64)
    (local $l7 externref)
    (local $l8 i32)
    (local $l9 f64)
    (local $l10 f64)
    (local $l11 externref)
    (local $l12 i32)
    (local $l13 externref)
    (local $l14 externref)
    (local $l15 i32)
    (local $l16 i32)
    (local $l17 externref)
    (local $l18 i32)
    (local $l19 i32)
    (local $l20 f64)
    (local $l21 f64)
    (local $l22 (ref null $d0))
    (local $l23 i32)
    (local $l24 f64)
    (local $l25 f64)
    (local $l26 (ref null $d0))
    (local $l27 i32)
    (local $l28 (ref null $d0))
    (local $l29 (ref null $d0))
    (local $l30 (ref null $d1))
    (local $l31 externref)
    (local $l32 i32)
    (local $l33 i32)
    (local $l34 (ref $d0))
    (local $l35 (ref null $d6))
    (if (i32.eq (local.get $p2) (i32.const -1)) (then (return (ref.null $d7))))
    (if (i32.eqz (local.get $p2)) (then (return (array.new_fixed $d7 0))))
    (block $b (loop $l
    (br_if $b (i32.ge_u (local.get $l2) (local.get $p2)))
    (local.set $l3 (i32.add (local.get $p0) (i32.mul (local.get $l2) (i32.const 50))))
    (local.set $l4 (i32.add (local.get $p1) (i32.mul (local.get $l2) (i32.const 5))))
    (local.set $l5 (f64.load offset=0 (local.get $l3)))
    (local.set $l6 (f64.load offset=8 (local.get $l3)))
    (local.set $l7 (table.get $st (i32.add (local.get $l4) (i32.const 0))))
    (local.set $l8 (i32.load8_u offset=16 (local.get $l3)))
    (local.set $l9 (f64.load offset=17 (local.get $l3)))
    (local.set $l10 (f64.load offset=25 (local.get $l3)))
    (local.set $l11 (table.get $st (i32.add (local.get $l4) (i32.const 1))))
    (local.set $l12 (i32.load offset=33 (local.get $l3)))
    (local.set $l13 (table.get $st (i32.add (local.get $l4) (i32.const 2))))
    (local.set $l14 (table.get $st (i32.add (local.get $l4) (i32.const 3))))
    (local.set $l15 (i32.load offset=37 (local.get $l3)))
    (local.set $l16 (i32.load offset=41 (local.get $l3)))
    (local.set $l17 (table.get $st (i32.add (local.get $l4) (i32.const 4))))
    (local.set $l18 (i32.load offset=45 (local.get $l3)))
    (local.set $l19 (i32.load8_u offset=49 (local.get $l3)))
    local.get $l5
    local.get $l6
    local.get $l7
    local.get $l8
    local.get $l9
    local.get $l10
    local.get $l11
    local.get $l12
    local.get $l13
    local.get $l14
    local.get $l15
    local.get $l16
    local.get $l17
    local.get $l18
    local.get $l19
    call $h13
    local.set $l33
    local.set $l32
    local.set $l31
    local.set $l30
    local.set $l29
    local.set $l28
    local.set $l27
    local.set $l26
    local.set $l25
    local.set $l24
    local.set $l23
    local.set $l22
    local.set $l21
    local.set $l20
    (local.set $l34 (ref.as_non_null (local.get $l28)))
    local.get $l20
    local.get $l21
    local.get $l22
    local.get $l23
    local.get $l24
    local.get $l25
    local.get $l26
    local.get $l27
    local.get $l34
    local.get $l29
    local.get $l30
    local.get $l31
    local.get $l32
    local.get $l33
    struct.new $d6
    local.set $l35
    (if (i32.eqz (local.get $l2)) (then (local.set $l1 (array.new $d7 (local.get $l35) (local.get $p2)))) (else (array.set $d7 (local.get $l1) (local.get $l2) (local.get $l35))))
    (local.set $l2 (i32.add (local.get $l2) (i32.const 1)))
    (br $l)))
    local.get $l1
  )
  (func $f24 (export "f24") (param $p0 externref) (result (ref $d7))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l103 i32)
    (local $l104 (ref null $d7))
    (local $l105 (ref $d7))
    (local $l106 (ref null $d7))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g24
      local.set $l101
      (local.set $l102 (i32.load offset=8 (i32.const 0)))
      (local.set $l103 (i32.load offset=16 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      call $h27
      local.set $l104
      (local.set $l105 (ref.as_non_null (local.get $l104)))
      (local.set $l106 (local.get $l105))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    (ref.as_non_null (local.get $l106))
  )
  (func $h28 (param $p0 (ref null $d7)) (result i32 i32 i32)
    (local $l1 i32)
    (local $l2 i32)
    (local $l3 i32)
    (local $l4 i32)
    (local $l5 i32)
    (local $l6 i32)
    (local $l7 (ref null $d6))
    (local $l8 f64)
    (local $l9 f64)
    (local $l10 (ref null $d0))
    (local $l11 i32)
    (local $l12 f64)
    (local $l13 f64)
    (local $l14 (ref null $d0))
    (local $l15 i32)
    (local $l16 (ref $d0))
    (local $l17 (ref null $d0))
    (local $l18 (ref null $d1))
    (local $l19 externref)
    (local $l20 i32)
    (local $l21 i32)
    (local $l22 f64)
    (local $l23 f64)
    (local $l24 externref)
    (local $l25 i32)
    (local $l26 f64)
    (local $l27 f64)
    (local $l28 externref)
    (local $l29 i32)
    (local $l30 externref)
    (local $l31 externref)
    (local $l32 i32)
    (local $l33 i32)
    (local $l34 externref)
    (local $l35 i32)
    (local $l36 i32)
    (if (ref.is_null (local.get $p0)) (then (return (i32.const 0) (i32.const 0) (i32.const -1))))
    (local.set $l1 (array.len (local.get $p0)))
    (local.set $l2 (call $salloc (i32.mul (local.get $l1) (i32.const 50)) (i32.const 8)))
    (local.set $l3 (call $stalloc (i32.mul (local.get $l1) (i32.const 5))))
    (block $b (loop $l
    (br_if $b (i32.ge_u (local.get $l4) (local.get $l1)))
    (local.set $l5 (i32.add (local.get $l2) (i32.mul (local.get $l4) (i32.const 50))))
    (local.set $l6 (i32.add (local.get $l3) (i32.mul (local.get $l4) (i32.const 5))))
    (array.get $d7 (local.get $p0) (local.get $l4))
    local.set $l7
    (local.set $l8 (struct.get $d6 0 (local.get $l7)))
    (local.set $l9 (struct.get $d6 1 (local.get $l7)))
    (local.set $l10 (struct.get $d6 2 (local.get $l7)))
    (local.set $l11 (struct.get $d6 3 (local.get $l7)))
    (local.set $l12 (struct.get $d6 4 (local.get $l7)))
    (local.set $l13 (struct.get $d6 5 (local.get $l7)))
    (local.set $l14 (struct.get $d6 6 (local.get $l7)))
    (local.set $l15 (struct.get $d6 7 (local.get $l7)))
    (local.set $l16 (struct.get $d6 8 (local.get $l7)))
    (local.set $l17 (struct.get $d6 9 (local.get $l7)))
    (local.set $l18 (struct.get $d6 10 (local.get $l7)))
    (local.set $l19 (struct.get $d6 11 (local.get $l7)))
    (local.set $l20 (struct.get $d6 12 (local.get $l7)))
    (local.set $l21 (struct.get $d6 13 (local.get $l7)))
    local.get $l8
    local.get $l9
    local.get $l10
    local.get $l11
    local.get $l12
    local.get $l13
    local.get $l14
    local.get $l15
    local.get $l16
    local.get $l17
    local.get $l18
    local.get $l19
    local.get $l20
    local.get $l21
    call $h14
    local.set $l36
    local.set $l35
    local.set $l34
    local.set $l33
    local.set $l32
    local.set $l31
    local.set $l30
    local.set $l29
    local.set $l28
    local.set $l27
    local.set $l26
    local.set $l25
    local.set $l24
    local.set $l23
    local.set $l22
    (f64.store offset=0 (local.get $l5) (local.get $l22))
    (f64.store offset=8 (local.get $l5) (local.get $l23))
    (table.set $st (i32.add (local.get $l6) (i32.const 0)) (local.get $l24))
    (i32.store8 offset=16 (local.get $l5) (local.get $l25))
    (f64.store offset=17 (local.get $l5) (local.get $l26))
    (f64.store offset=25 (local.get $l5) (local.get $l27))
    (table.set $st (i32.add (local.get $l6) (i32.const 1)) (local.get $l28))
    (i32.store offset=33 (local.get $l5) (local.get $l29))
    (table.set $st (i32.add (local.get $l6) (i32.const 2)) (local.get $l30))
    (table.set $st (i32.add (local.get $l6) (i32.const 3)) (local.get $l31))
    (i32.store offset=37 (local.get $l5) (local.get $l32))
    (i32.store offset=41 (local.get $l5) (local.get $l33))
    (table.set $st (i32.add (local.get $l6) (i32.const 4)) (local.get $l34))
    (i32.store offset=45 (local.get $l5) (local.get $l35))
    (i32.store8 offset=49 (local.get $l5) (local.get $l36))
    (local.set $l4 (i32.add (local.get $l4) (i32.const 1)))
    (br $l)))
    local.get $l2
    local.get $l3
    local.get $l1
  )
  (func $f25 (export "f25") (param $p0 externref) (param $p1 (ref $d7))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l103 i32)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      call $h28
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      call $g25
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h29 (param $p0 i32) (param $p1 f64) (param $p2 f64) (param $p3 externref) (param $p4 externref) (param $p5 i32) (result i32 f64 f64 (ref null $d0) i32)
    (local $l1 f64)
    (local $l2 f64)
    (local $l3 (ref null $d0))
    (local $l4 i32)
    (local $l5 f64)
    (local $l6 f64)
    (local $l7 (ref null $d0))
    (local $l8 (ref null $d0))
    (local $l9 (ref $d0))
    (if (i32.eq (local.get $p0) (i32.const 1)) (then
    local.get $p1
    local.get $p2
    local.get $p3
    call $h1
    local.set $l7
    local.set $l6
    local.set $l5
    (local.set $l1 (local.get $l5))
    (local.set $l2 (local.get $l6))
    (local.set $l3 (local.get $l7))
    ))
    (if (i32.eq (local.get $p0) (i32.const 2)) (then
    local.get $p4
    call $h8
    local.set $l8
    (local.set $l9 (ref.as_non_null (local.get $l8)))
    (local.set $l3 (local.get $l9))
    ))
    (if (i32.eq (local.get $p0) (i32.const 3)) (then
    (local.set $l4 (local.get $p5))
    ))
    local.get $p0
    local.get $l1
    local.get $l2
    local.get $l3
    local.get $l4
  )
  (func $f26 (export "f26") (param $p0 externref) (result i32 f64 f64 (ref null $d0) i32)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 f64)
    (local $l103 f64)
    (local $l104 externref)
    (local $l105 externref)
    (local $l106 i32)
    (local $l107 i32)
    (local $l108 f64)
    (local $l109 f64)
    (local $l110 (ref null $d0))
    (local $l111 i32)
    (local $l112 i32)
    (local $l113 f64)
    (local $l114 f64)
    (local $l115 (ref null $d0))
    (local $l116 i32)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g26
      local.set $l106
      local.set $l105
      local.set $l104
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      local.get $l105
      local.get $l106
      call $h29
      local.set $l111
      local.set $l110
      local.set $l109
      local.set $l108
      local.set $l107
      (local.set $l112 (local.get $l107))
      (local.set $l113 (local.get $l108))
      (local.set $l114 (local.get $l109))
      (local.set $l115 (local.get $l110))
      (local.set $l116 (local.get $l111))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l112
    local.get $l113
    local.get $l114
    local.get $l115
    local.get $l116
  )
  (func $h30 (param $p0 i32) (param $p1 f64) (param $p2 f64) (param $p3 (ref null $d0)) (param $p4 i32) (result i32 f64 f64 externref externref i32)
    (local $l1 i32)
    (local $l2 f64)
    (local $l3 f64)
    (local $l4 externref)
    (local $l5 externref)
    (local $l6 i32)
    (local $l7 f64)
    (local $l8 f64)
    (local $l9 externref)
    (local $l10 externref)
    (local.set $l1 (local.get $p0))
    (if (i32.eq (local.get $p0) (i32.const 1)) (then
    local.get $p1
    local.get $p2
    local.get $p3
    call $h3
    local.set $l9
    local.set $l8
    local.set $l7
    (local.set $l2 (local.get $l7))
    (local.set $l3 (local.get $l8))
    (local.set $l4 (local.get $l9))
    ))
    (if (i32.eq (local.get $p0) (i32.const 2)) (then
    local.get $p3
    call $h11
    local.set $l10
    (local.set $l5 (local.get $l10))
    ))
    (if (i32.eq (local.get $p0) (i32.const 3)) (then
    (local.set $l6 (local.get $p4))
    ))
    local.get $l1
    local.get $l2
    local.get $l3
    local.get $l4
    local.get $l5
    local.get $l6
  )
  (func $f27 (export "f27") (param $p0 externref) (param $p1 i32) (param $p2 f64) (param $p3 f64) (param $p4 (ref null $d0)) (param $p5 i32)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 f64)
    (local $l103 f64)
    (local $l104 externref)
    (local $l105 externref)
    (local $l106 i32)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      local.get $p3
      local.get $p4
      local.get $p5
      call $h30
      local.set $l106
      local.set $l105
      local.set $l104
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      local.get $l105
      local.get $l106
      call $g27
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $f28 (export "f28") (param $p0 externref) (param $p1 f64) (param $p2 f64) (param $p3 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 f64)
    (local $l102 f64)
    (local $l103 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      local.get $p3
      call $h3
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      call $g28
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $f29 (export "f29") (param $p0 externref) (param $p1 (ref $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      call $h11
      local.set $l101
      local.get $p0
      local.get $l101
      call $g29
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h31 (param $p0 i32) (param $p1 i32) (param $p2 i32) (result (ref null $d9))
    (local $l1 (ref null $d9))
    (local $l2 i32)
    (local $l3 i32)
    (local $l4 i32)
    (local $l5 i32)
    (local $l6 f64)
    (local $l7 f64)
    (local $l8 externref)
    (local $l9 externref)
    (local $l10 i32)
    (local $l11 i32)
    (local $l12 f64)
    (local $l13 f64)
    (local $l14 (ref null $d0))
    (local $l15 i32)
    (local $l16 (ref null $d8))
    (if (i32.eq (local.get $p2) (i32.const -1)) (then (return (ref.null $d9))))
    (if (i32.eqz (local.get $p2)) (then (return (array.new_fixed $d9 0))))
    (block $b (loop $l
    (br_if $b (i32.ge_u (local.get $l2) (local.get $p2)))
    (local.set $l3 (i32.add (local.get $p0) (i32.mul (local.get $l2) (i32.const 24))))
    (local.set $l4 (i32.add (local.get $p1) (i32.mul (local.get $l2) (i32.const 2))))
    (local.set $l5 (i32.load offset=0 (local.get $l3)))
    (local.set $l6 (f64.load offset=4 (local.get $l3)))
    (local.set $l7 (f64.load offset=12 (local.get $l3)))
    (local.set $l8 (table.get $st (i32.add (local.get $l4) (i32.const 0))))
    (local.set $l9 (table.get $st (i32.add (local.get $l4) (i32.const 1))))
    (local.set $l10 (i32.load offset=20 (local.get $l3)))
    local.get $l5
    local.get $l6
    local.get $l7
    local.get $l8
    local.get $l9
    local.get $l10
    call $h29
    local.set $l15
    local.set $l14
    local.set $l13
    local.set $l12
    local.set $l11
    local.get $l11
    local.get $l12
    local.get $l13
    local.get $l14
    local.get $l15
    struct.new $d8
    local.set $l16
    (if (i32.eqz (local.get $l2)) (then (local.set $l1 (array.new $d9 (local.get $l16) (local.get $p2)))) (else (array.set $d9 (local.get $l1) (local.get $l2) (local.get $l16))))
    (local.set $l2 (i32.add (local.get $l2) (i32.const 1)))
    (br $l)))
    local.get $l1
  )
  (func $f31 (export "f31") (param $p0 externref) (result (ref $d9))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l103 i32)
    (local $l104 (ref null $d9))
    (local $l105 (ref $d9))
    (local $l106 (ref null $d9))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g31
      local.set $l101
      (local.set $l102 (i32.load offset=8 (i32.const 0)))
      (local.set $l103 (i32.load offset=16 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      call $h31
      local.set $l104
      (local.set $l105 (ref.as_non_null (local.get $l104)))
      (local.set $l106 (local.get $l105))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    (ref.as_non_null (local.get $l106))
  )
  (func $h32 (param $p0 (ref null $d9)) (result i32 i32 i32)
    (local $l1 i32)
    (local $l2 i32)
    (local $l3 i32)
    (local $l4 i32)
    (local $l5 i32)
    (local $l6 i32)
    (local $l7 (ref null $d8))
    (local $l8 i32)
    (local $l9 f64)
    (local $l10 f64)
    (local $l11 (ref null $d0))
    (local $l12 i32)
    (local $l13 i32)
    (local $l14 f64)
    (local $l15 f64)
    (local $l16 externref)
    (local $l17 externref)
    (local $l18 i32)
    (if (ref.is_null (local.get $p0)) (then (return (i32.const 0) (i32.const 0) (i32.const -1))))
    (local.set $l1 (array.len (local.get $p0)))
    (local.set $l2 (call $salloc (i32.mul (local.get $l1) (i32.const 24)) (i32.const 8)))
    (local.set $l3 (call $stalloc (i32.mul (local.get $l1) (i32.const 2))))
    (block $b (loop $l
    (br_if $b (i32.ge_u (local.get $l4) (local.get $l1)))
    (local.set $l5 (i32.add (local.get $l2) (i32.mul (local.get $l4) (i32.const 24))))
    (local.set $l6 (i32.add (local.get $l3) (i32.mul (local.get $l4) (i32.const 2))))
    (array.get $d9 (local.get $p0) (local.get $l4))
    local.set $l7
    (local.set $l8 (struct.get $d8 0 (local.get $l7)))
    (local.set $l9 (struct.get $d8 1 (local.get $l7)))
    (local.set $l10 (struct.get $d8 2 (local.get $l7)))
    (local.set $l11 (struct.get $d8 3 (local.get $l7)))
    (local.set $l12 (struct.get $d8 4 (local.get $l7)))
    local.get $l8
    local.get $l9
    local.get $l10
    local.get $l11
    local.get $l12
    call $h30
    local.set $l18
    local.set $l17
    local.set $l16
    local.set $l15
    local.set $l14
    local.set $l13
    (i32.store offset=0 (local.get $l5) (local.get $l13))
    (f64.store offset=4 (local.get $l5) (local.get $l14))
    (f64.store offset=12 (local.get $l5) (local.get $l15))
    (table.set $st (i32.add (local.get $l6) (i32.const 0)) (local.get $l16))
    (table.set $st (i32.add (local.get $l6) (i32.const 1)) (local.get $l17))
    (i32.store offset=20 (local.get $l5) (local.get $l18))
    (local.set $l4 (i32.add (local.get $l4) (i32.const 1)))
    (br $l)))
    local.get $l2
    local.get $l3
    local.get $l1
  )
  (func $f32 (export "f32") (param $p0 externref) (param $p1 (ref $d9))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l103 i32)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      call $h32
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      call $g32
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h33 (param $p0 anyref) (result externref)
    (extern.convert_any (local.get $p0))
  )
  (func $f35 (export "f35") (param $p0 externref) (param $p1 anyref)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      call $h33
      local.set $l101
      local.get $p0
      local.get $l101
      call $g35
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $f36 (export "f36") (param $p0 f64) (param $p1 f64) (param $p2 (ref null $d0)) (result externref)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 f64)
    (local $l102 f64)
    (local $l103 externref)
    (local $l104 externref)
    (local $l105 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      local.get $p1
      local.get $p2
      call $h3
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $l101
      local.get $l102
      local.get $l103
      call $g36
      local.set $l104
      (local.set $l105 (local.get $l104))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l105
  )
  (func $f37 (export "f37") (param $p0 i32) (param $p1 f64) (param $p2 f64) (param $p3 (ref null $d0)) (result externref)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 f64)
    (local $l103 f64)
    (local $l104 externref)
    (local $l105 externref)
    (local $l106 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      local.get $p1
      local.get $p2
      local.get $p3
      call $h6
      local.set $l104
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      call $g37
      local.set $l105
      (local.set $l106 (local.get $l105))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l106
  )
  (func $f38 (export "f38") (param $p0 externref) (result f64 f64 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 f64)
    (local $l102 f64)
    (local $l103 externref)
    (local $l104 f64)
    (local $l105 f64)
    (local $l106 (ref null $d0))
    (local $l107 f64)
    (local $l108 f64)
    (local $l109 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g38
      local.set $l103
      (local.set $l101 (f64.load offset=8 (i32.const 0)))
      (local.set $l102 (f64.load offset=16 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      call $h1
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
  (func $f39 (export "f39") (param $p0 externref) (result i32 f64 f64 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 f64)
    (local $l103 f64)
    (local $l104 externref)
    (local $l105 i32)
    (local $l106 f64)
    (local $l107 f64)
    (local $l108 (ref null $d0))
    (local $l109 i32)
    (local $l110 f64)
    (local $l111 f64)
    (local $l112 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g39
      local.set $l104
      (local.set $l101 (i32.load offset=8 (i32.const 0)))
      (local.set $l102 (f64.load offset=16 (i32.const 0)))
      (local.set $l103 (f64.load offset=24 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      call $h5
      local.set $l108
      local.set $l107
      local.set $l106
      local.set $l105
      (local.set $l109 (local.get $l105))
      (local.set $l110 (local.get $l106))
      (local.set $l111 (local.get $l107))
      (local.set $l112 (local.get $l108))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l109
    local.get $l110
    local.get $l111
    local.get $l112
  )
  (func $f40 (export "f40") (param $p0 externref) (result f64 f64 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 f64)
    (local $l102 f64)
    (local $l103 externref)
    (local $l104 f64)
    (local $l105 f64)
    (local $l106 (ref null $d0))
    (local $l107 f64)
    (local $l108 f64)
    (local $l109 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g40
      local.set $l103
      (local.set $l101 (f64.load offset=8 (i32.const 0)))
      (local.set $l102 (f64.load offset=16 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      call $h1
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
  (func $f41 (export "f41") (param $p0 externref) (param $p1 i32) (result f64 f64 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 f64)
    (local $l102 f64)
    (local $l103 externref)
    (local $l104 f64)
    (local $l105 f64)
    (local $l106 (ref null $d0))
    (local $l107 f64)
    (local $l108 f64)
    (local $l109 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      local.get $p1
      call $g41
      local.set $l103
      (local.set $l101 (f64.load offset=8 (i32.const 0)))
      (local.set $l102 (f64.load offset=16 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      call $h1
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
  (func $f42 (export "f42") (param $p0 externref) (param $p1 f64) (param $p2 f64) (param $p3 (ref null $d0)) (result f64 f64 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 f64)
    (local $l102 f64)
    (local $l103 externref)
    (local $l104 f64)
    (local $l105 f64)
    (local $l106 externref)
    (local $l107 f64)
    (local $l108 f64)
    (local $l109 (ref null $d0))
    (local $l110 f64)
    (local $l111 f64)
    (local $l112 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      local.get $p3
      call $h3
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      call $g42
      local.set $l106
      (local.set $l104 (f64.load offset=8 (i32.const 0)))
      (local.set $l105 (f64.load offset=16 (i32.const 0)))
      local.get $l104
      local.get $l105
      local.get $l106
      call $h1
      local.set $l109
      local.set $l108
      local.set $l107
      (local.set $l110 (local.get $l107))
      (local.set $l111 (local.get $l108))
      (local.set $l112 (local.get $l109))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l110
    local.get $l111
    local.get $l112
  )
  (func $h34 (param $p0 i32) (param $p1 f64) (param $p2 f64) (param $p3 externref) (result i32 f64 f64 (ref null $d0))
    (local $l1 f64)
    (local $l2 f64)
    (local $l3 (ref null $d0))
    local.get $p1
    local.get $p2
    local.get $p3
    call $h1
    local.set $l3
    local.set $l2
    local.set $l1
    local.get $p0
    local.get $l1
    local.get $l2
    local.get $l3
  )
  (func $f45 (export "f45") (param $p0 externref) (result i32 f64 f64 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 f64)
    (local $l103 f64)
    (local $l104 externref)
    (local $l105 i32)
    (local $l106 f64)
    (local $l107 f64)
    (local $l108 (ref null $d0))
    (local $l109 i32)
    (local $l110 f64)
    (local $l111 f64)
    (local $l112 (ref null $d0))
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p0
      call $g45
      local.set $l104
      (local.set $l101 (i32.load offset=8 (i32.const 0)))
      (local.set $l102 (f64.load offset=16 (i32.const 0)))
      (local.set $l103 (f64.load offset=24 (i32.const 0)))
      local.get $l101
      local.get $l102
      local.get $l103
      local.get $l104
      call $h34
      local.set $l108
      local.set $l107
      local.set $l106
      local.set $l105
      (local.set $l109 (local.get $l105))
      (local.set $l110 (local.get $l106))
      (local.set $l111 (local.get $l107))
      (local.set $l112 (local.get $l108))
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l109
    local.get $l110
    local.get $l111
    local.get $l112
  )
  (func $f46 (export "f46") (param $p0 externref) (param $p1 f64) (param $p2 f64) (param $p3 (ref null $d0))
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 f64)
    (local $l102 f64)
    (local $l103 externref)
    (local $l3 exnref)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    (block $done
    (local.set $l3 (block $catch (result exnref) (try_table (catch_all_ref $catch)
      local.get $p1
      local.get $p2
      local.get $p3
      call $h3
      local.set $l103
      local.set $l102
      local.set $l101
      local.get $p0
      local.get $l101
      local.get $l102
      local.get $l103
      call $g46
    ) (br $done)))
    (call $restore (local.get $l1) (local.get $l2))
    (throw_ref (local.get $l3)))
    (call $restore (local.get $l1) (local.get $l2))
  )
  (func $h35 (param $p0 externref) (result anyref)
    (any.convert_extern (local.get $p0))
  )
  (func $e0 (export "e0") (param $p0 externref) (param $p1 f64) (param $p2 f64) (param $p3 externref) (result f64 f64 externref)
    (local $l1 anyref)
    (local $l2 f64)
    (local $l3 f64)
    (local $l4 (ref null $d0))
    (local $l5 f64)
    (local $l6 f64)
    (local $l7 (ref null $d0))
    (local $l8 f64)
    (local $l9 f64)
    (local $l10 externref)
    local.get $p0
    call $h35
    local.set $l1
    local.get $p1
    local.get $p2
    local.get $p3
    call $h1
    local.set $l4
    local.set $l3
    local.set $l2
    (local.get $l1)
    (local.get $l2)
    (local.get $l3)
    (local.get $l4)
    (call_indirect $entries (type $ft0) (i32.const 0))
    local.set $l7
    local.set $l6
    local.set $l5
    local.get $l5
    local.get $l6
    local.get $l7
    call $h3
    local.set $l10
    local.set $l9
    local.set $l8
    local.get $l8
    local.get $l9
    local.get $l10
  )
  (func $e1 (export "e1") (param $p0 f64) (param $p1 f64) (param $p2 externref) (result f64 f64 externref)
    (local $l1 f64)
    (local $l2 f64)
    (local $l3 (ref null $d0))
    (local $l4 f64)
    (local $l5 f64)
    (local $l6 (ref null $d0))
    (local $l7 f64)
    (local $l8 f64)
    (local $l9 externref)
    local.get $p0
    local.get $p1
    local.get $p2
    call $h1
    local.set $l3
    local.set $l2
    local.set $l1
    (local.get $l1)
    (local.get $l2)
    (local.get $l3)
    (call_indirect $entries (type $ft1) (i32.const 1))
    local.set $l6
    local.set $l5
    local.set $l4
    local.get $l4
    local.get $l5
    local.get $l6
    call $h3
    local.set $l9
    local.set $l8
    local.set $l7
    local.get $l7
    local.get $l8
    local.get $l9
  )
  (func $e2 (export "e2") (param $p0 f64) (param $p1 f64) (param $p2 externref) (param $p3 i32) (param $p4 f64) (param $p5 f64) (param $p6 externref) (param $p7 i32) (param $p8 externref) (param $p9 externref) (param $p10 i32) (param $p11 i32) (param $p12 externref) (param $p13 i32) (param $p14 i32) (result f64 f64 externref i32 f64 f64 externref i32 externref externref i32 i32 externref i32 i32)
    (local $l1 f64)
    (local $l2 f64)
    (local $l3 (ref null $d0))
    (local $l4 i32)
    (local $l5 f64)
    (local $l6 f64)
    (local $l7 (ref null $d0))
    (local $l8 i32)
    (local $l9 (ref null $d0))
    (local $l10 (ref null $d0))
    (local $l11 (ref null $d1))
    (local $l12 externref)
    (local $l13 i32)
    (local $l14 i32)
    (local $l15 (ref $d0))
    (local $l16 f64)
    (local $l17 f64)
    (local $l18 (ref null $d0))
    (local $l19 i32)
    (local $l20 f64)
    (local $l21 f64)
    (local $l22 (ref null $d0))
    (local $l23 i32)
    (local $l24 (ref $d0))
    (local $l25 (ref null $d0))
    (local $l26 (ref null $d1))
    (local $l27 externref)
    (local $l28 i32)
    (local $l29 i32)
    (local $l30 f64)
    (local $l31 f64)
    (local $l32 externref)
    (local $l33 i32)
    (local $l34 f64)
    (local $l35 f64)
    (local $l36 externref)
    (local $l37 i32)
    (local $l38 externref)
    (local $l39 externref)
    (local $l40 i32)
    (local $l41 i32)
    (local $l42 externref)
    (local $l43 i32)
    (local $l44 i32)
    local.get $p0
    local.get $p1
    local.get $p2
    local.get $p3
    local.get $p4
    local.get $p5
    local.get $p6
    local.get $p7
    local.get $p8
    local.get $p9
    local.get $p10
    local.get $p11
    local.get $p12
    local.get $p13
    local.get $p14
    call $h13
    local.set $l14
    local.set $l13
    local.set $l12
    local.set $l11
    local.set $l10
    local.set $l9
    local.set $l8
    local.set $l7
    local.set $l6
    local.set $l5
    local.set $l4
    local.set $l3
    local.set $l2
    local.set $l1
    (local.set $l15 (ref.as_non_null (local.get $l9)))
    (local.get $l1)
    (local.get $l2)
    (local.get $l3)
    (local.get $l4)
    (local.get $l5)
    (local.get $l6)
    (local.get $l7)
    (local.get $l8)
    (local.get $l15)
    (local.get $l10)
    (local.get $l11)
    (local.get $l12)
    (local.get $l13)
    (local.get $l14)
    (call_indirect $entries (type $ft2) (i32.const 2))
    local.set $l29
    local.set $l28
    local.set $l27
    local.set $l26
    local.set $l25
    local.set $l24
    local.set $l23
    local.set $l22
    local.set $l21
    local.set $l20
    local.set $l19
    local.set $l18
    local.set $l17
    local.set $l16
    local.get $l16
    local.get $l17
    local.get $l18
    local.get $l19
    local.get $l20
    local.get $l21
    local.get $l22
    local.get $l23
    local.get $l24
    local.get $l25
    local.get $l26
    local.get $l27
    local.get $l28
    local.get $l29
    call $h14
    local.set $l44
    local.set $l43
    local.set $l42
    local.set $l41
    local.set $l40
    local.set $l39
    local.set $l38
    local.set $l37
    local.set $l36
    local.set $l35
    local.set $l34
    local.set $l33
    local.set $l32
    local.set $l31
    local.set $l30
    local.get $l30
    local.get $l31
    local.get $l32
    local.get $l33
    local.get $l34
    local.get $l35
    local.get $l36
    local.get $l37
    local.get $l38
    local.get $l39
    local.get $l40
    local.get $l41
    local.get $l42
    local.get $l43
    local.get $l44
  )
  (func $e3 (export "e3") (param $p0 i32) (param $p1 i32) (param $p2 externref) (param $p3 externref) (param $p4 i32) (param $p5 i32) (param $p6 externref) (result i32 i32 externref externref i32 i32 externref)
    (local $l1 i32)
    (local $l2 i32)
    (local $l3 (ref null $d0))
    (local $l4 (ref null $d0))
    (local $l5 (ref null $d1))
    (local $l6 externref)
    (local $l7 (ref $d0))
    (local $l8 i32)
    (local $l9 i32)
    (local $l10 (ref $d0))
    (local $l11 (ref null $d0))
    (local $l12 (ref null $d1))
    (local $l13 externref)
    (local $l14 i32)
    (local $l15 i32)
    (local $l16 externref)
    (local $l17 externref)
    (local $l18 i32)
    (local $l19 i32)
    (local $l20 externref)
    local.get $p0
    local.get $p1
    local.get $p2
    local.get $p3
    local.get $p4
    local.get $p5
    local.get $p6
    call $h15
    local.set $l6
    local.set $l5
    local.set $l4
    local.set $l3
    local.set $l2
    local.set $l1
    (local.set $l7 (ref.as_non_null (local.get $l3)))
    (local.get $l1)
    (local.get $l2)
    (local.get $l7)
    (local.get $l4)
    (local.get $l5)
    (local.get $l6)
    (call_indirect $entries (type $ft3) (i32.const 3))
    local.set $l13
    local.set $l12
    local.set $l11
    local.set $l10
    local.set $l9
    local.set $l8
    local.get $l8
    local.get $l9
    local.get $l10
    local.get $l11
    local.get $l12
    local.get $l13
    call $h16
    local.set $l20
    local.set $l19
    local.set $l18
    local.set $l17
    local.set $l16
    local.set $l15
    local.set $l14
    local.get $l14
    local.get $l15
    local.get $l16
    local.get $l17
    local.get $l18
    local.get $l19
    local.get $l20
  )
  (func $e4 (export "e4") (param $p0 i32) (param $p1 i32) (param $p2 i32) (result i32 i32 i32)
    (local $l1 (ref null $d3))
    (local $l2 (ref $d3))
    (local $l3 (ref $d3))
    (local $l4 i32)
    (local $l5 i32)
    (local $l6 i32)
    local.get $p0
    local.get $p1
    local.get $p2
    call $h23
    local.set $l1
    (local.set $l2 (ref.as_non_null (local.get $l1)))
    (local.get $l2)
    (call_indirect $entries (type $ft4) (i32.const 4))
    local.set $l3
    local.get $l3
    call $h24
    local.set $l6
    local.set $l5
    local.set $l4
    local.get $l4
    local.get $l5
    local.get $l6
  )
  (func $e5 (export "e5") (param $p0 i32) (param $p1 f64) (param $p2 f64) (param $p3 externref) (param $p4 externref) (param $p5 i32) (result i32 f64 f64 externref externref i32)
    (local $l1 i32)
    (local $l2 f64)
    (local $l3 f64)
    (local $l4 (ref null $d0))
    (local $l5 i32)
    (local $l6 i32)
    (local $l7 f64)
    (local $l8 f64)
    (local $l9 (ref null $d0))
    (local $l10 i32)
    (local $l11 i32)
    (local $l12 f64)
    (local $l13 f64)
    (local $l14 externref)
    (local $l15 externref)
    (local $l16 i32)
    local.get $p0
    local.get $p1
    local.get $p2
    local.get $p3
    local.get $p4
    local.get $p5
    call $h29
    local.set $l5
    local.set $l4
    local.set $l3
    local.set $l2
    local.set $l1
    (local.get $l1)
    (local.get $l2)
    (local.get $l3)
    (local.get $l4)
    (local.get $l5)
    (call_indirect $entries (type $ft5) (i32.const 5))
    local.set $l10
    local.set $l9
    local.set $l8
    local.set $l7
    local.set $l6
    local.get $l6
    local.get $l7
    local.get $l8
    local.get $l9
    local.get $l10
    call $h30
    local.set $l16
    local.set $l15
    local.set $l14
    local.set $l13
    local.set $l12
    local.set $l11
    local.get $l11
    local.get $l12
    local.get $l13
    local.get $l14
    local.get $l15
    local.get $l16
  )
)
