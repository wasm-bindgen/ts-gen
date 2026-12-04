(module
  (type $d0 (array (mut externref)))
  (type $d1 (array (mut i16)))
  (import "tw:glue" "wait" (func $wait (result i32)))
  (import "tw:glue" "stash" (func $stash (param i32 i32 i32 i32) (result externref)))
  (import "tw:glue" "unstash" (func $unstash (param externref)))
  (import "tw:glue" "abandon" (func $abandon))
  (import "tw:glue" "g1" (func $g1 (param externref) (result i32)))
  (import "tw:glue" "g2" (func $g2 (param i32 i32) (result i32)))
  (import "tw:glue" "throw_pending" (func $throw_pending))
  (import "tw:glue" "spill_fault" (func $fault (param i32)))
  (import "wasm:js-string" "length" (func $js_length (param externref) (result i32)))
  (import "wasm:js-string" "fromCharCodeArray" (func $js_from (param (ref null $d1)) (param i32 i32) (result (ref extern))))
  (import "wasm:js-string" "intoCharCodeArray" (func $js_into (param externref) (param (ref null $d1)) (param i32) (result i32)))
  (type $ft0 (func (param externref) (result externref)))
  (type $ft1 (func (param externref (ref $d1)) (result externref)))
  (type $ft2 (func (param externref) (result externref)))
  (type $ft3 (func (param externref externref) (result externref)))
  (memory $m (export "memory") 1)
  (table $st (export "table") 0 externref)
  (global (export "hdr") i32 (i32.const 512))
  (data (i32.const 512) "\48\02\00\00")
  (func $sp (result i32) (i32.load (i32.const 512)))
  (func $tsp (result i32) (i32.load offset=4 (i32.const 512)))
  (func $set_sp (param $v i32) (i32.store (i32.const 512) (local.get $v)))
  (func $set_tsp (param $v i32) (i32.store offset=4 (i32.const 512) (local.get $v)))
  ;; Grows the memory to `end`.
  (func $mgrow (param $end i32)
    (local $have i32)
    (local.set $have (i32.shl (memory.size) (i32.const 16)))
    (if (i32.gt_u (local.get $end) (local.get $have))
      (then (if (i32.eq (memory.grow (i32.shr_u (i32.add (i32.sub (local.get $end) (local.get $have)) (i32.const 65535)) (i32.const 16))) (i32.const -1)) (then unreachable)))))
  ;; Makes room for the scratch stack up to `end`, and returns its limit:
  ;; the table allocator's records, or the memory's end.
  (func $sreserve (export "sreserve") (param $end i32) (result i32)
    (call $mgrow (local.get $end))
    (i32.shl (memory.size) (i32.const 16)))
  (func $salloc (param $size i32) (param $align i32) (result i32)
    (local $p i32) (local $end i32)
    (local.set $p (i32.and (i32.add (call $sp) (i32.sub (local.get $align) (i32.const 1))) (i32.sub (i32.const 0) (local.get $align))))
    (local.set $end (i32.add (local.get $p) (local.get $size)))
    (if (i32.gt_u (local.get $end) (i32.shl (memory.size) (i32.const 16)))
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
  (global $rh (mut i32) (i32.const 128))
  (global $rt (mut i32) (i32.const 128))
  (global $nh (mut i32) (i32.const 0))
  (global $nt (mut i32) (i32.const 0))
  (func $settle
    (if (i32.eq (global.get $rh) (global.get $rt))
      (then (global.set $rh (i32.const 128)) (global.set $rt (i32.const 128))))
    (if (i32.eq (global.get $nh) (global.get $nt))
      (then (global.set $nh (i32.const 0)) (global.set $nt (i32.const 0)))))
  (func $nslot (result i32)
    (if (i32.ge_u (global.get $nt) (i32.const 64)) (then (call $fault (i32.const 1)) unreachable))
    (global.set $nt (i32.add (global.get $nt) (i32.const 1)))
    (i32.shl (i32.sub (global.get $nt) (i32.const 1)) (i32.const 3)))
  (func $nnext (result i32)
    (if (i32.ge_u (global.get $nh) (global.get $nt)) (then (call $fault (i32.const 0)) unreachable))
    (global.set $nh (i32.add (global.get $nh) (i32.const 1)))
    (i32.shl (i32.sub (global.get $nh) (i32.const 1)) (i32.const 3)))
  (func $push_externref (export "push_externref") (param $v externref)
    (if (i32.le_u (global.get $rt) (i32.const 1)) (then (call $fault (i32.const 1)) unreachable))
    (global.set $rt (i32.sub (global.get $rt) (i32.const 1)))
    (table.set $tw (global.get $rt) (local.get $v)))
  (func $pop_externref (export "pop_externref") (result externref)
    (local $v externref)
    (if (i32.le_u (global.get $rh) (global.get $rt)) (then (call $fault (i32.const 0)) unreachable))
    (global.set $rh (i32.sub (global.get $rh) (i32.const 1)))
    (local.set $v (table.get $tw (global.get $rh)))
    (table.set $tw (global.get $rh) (ref.null extern))
    (call $settle)
    (local.get $v))
  ;; Under `refs = index` a reference is a slot on the numbers' stream,
  ;; which a reset drops unfreed: a fault leaks it.
  (func $spill_reset (export "spill_reset")
    (table.fill $tw (global.get $rt) (ref.null extern) (i32.sub (i32.const 128) (global.get $rt)))
    (global.set $rh (i32.const 128))
    (global.set $rt (i32.const 128))
    (global.set $nh (i32.const 0))
    (global.set $nt (i32.const 0)))
  (func $spill_empty (export "spill_empty") (result i32)
    (i32.and (i32.eq (global.get $rh) (global.get $rt)) (i32.eq (global.get $nh) (global.get $nt))))
  (func $spill_check
    (if (i32.eqz (call $spill_empty)) (then (call $fault (i32.const 2)) unreachable)))
  (func $push_i32 (export "push_i32") (param $v i32) (i32.store (call $nslot) (local.get $v)))
  (func $pop_i32 (export "pop_i32") (result i32) (local $v i32) (local.set $v (i32.load (call $nnext))) (call $settle) (local.get $v))
  (func $push_i64 (export "push_i64") (param $v i64) (i64.store (call $nslot) (local.get $v)))
  (func $pop_i64 (export "pop_i64") (result i64) (local $v i64) (local.set $v (i64.load (call $nnext))) (call $settle) (local.get $v))
  (func $push_f32 (export "push_f32") (param $v f32) (f32.store (call $nslot) (local.get $v)))
  (func $pop_f32 (export "pop_f32") (result f32) (local $v f32) (local.set $v (f32.load (call $nnext))) (call $settle) (local.get $v))
  (func $push_f64 (export "push_f64") (param $v f64) (f64.store (call $nslot) (local.get $v)))
  (func $pop_f64 (export "pop_f64") (result f64) (local $v f64) (local.set $v (f64.load (call $nnext))) (call $settle) (local.get $v))
  (global $pending (export "pending") (mut i32) (i32.const 0))
  (global $base (export "base") (mut i32) (i32.const 0))
  (global $tbase (export "tbase") (mut i32) (i32.const 0))
  (global $suspended (export "suspended") (mut i32) (i32.const 0))
  (func $unpark (param $k externref) (param $sp i32) (param $tsp i32)
    (if (i32.eqz (ref.is_null (local.get $k))) (then (call $unstash (local.get $k))))
    (call $set_sp (local.get $sp))
    (call $set_tsp (local.get $tsp)))
  (func $parked (result i32)
    (local $b i32) (local $tb i32) (local $sp i32) (local $tsp i32) (local $k externref) (local $r i32)
    (local.set $b (global.get $base))
    (local.set $tb (global.get $tbase))
    (local.set $sp (call $sp))
    (local.set $tsp (call $tsp))
    (if (i32.or (i32.ne (local.get $sp) (local.get $b)) (i32.ne (local.get $tsp) (local.get $tb)))
      (then
        (local.set $k (call $stash (local.get $b) (local.get $sp) (local.get $tb) (local.get $tsp)))
        (call $restore (local.get $b) (local.get $tb))))
    try
      (local.set $r (call $wait))
    catch_all
      (call $abandon)
      (call $unpark (local.get $k) (local.get $sp) (local.get $tsp))
      rethrow 0
    end
    (call $unpark (local.get $k) (local.get $sp) (local.get $tsp))
    (global.set $base (local.get $b))
    (global.set $tbase (local.get $tb))
    (global.set $suspended (i32.const 1))
    (local.get $r))
  (func $leave
    (if (global.get $suspended)
      (then (call $restore (i32.const 584) (i32.const 0)) (global.set $suspended (i32.const 0)))))
  (table $entries (export "entries") 4 funcref)
  (func (export "a16get") (param $a (ref null $d1)) (param $i i32) (result i32) (array.get_u $d1 (local.get $a) (local.get $i)))
  (func (export "a16set") (param $a (ref null $d1)) (param $i i32) (param $v i32) (array.set $d1 (local.get $a) (local.get $i) (local.get $v)))
  (func $s1 (export "s1") (param $p0 externref) (result i32)
    (local $l1 i32)
    (local.set $l1 (call $g1 (local.get $p0)))
    (if (i32.eq (local.get $l1) (i32.const -2147483648)) (then (local.set $l1 (call $parked))))
    local.get $l1
  )
  (func $h1 (param $p0 (ref null $d0)) (result i32 i32)
    (local $l1 i32)
    (local $l2 i32)
    (local $l3 i32)
    (local $l4 i32)
    (local $l5 i32)
    (local $l6 i32)
    (local $l7 externref)
    (if (ref.is_null (local.get $p0)) (then (return (i32.const 0) (i32.const -1))))
    (local.set $l1 (array.len (local.get $p0)))
    (local.set $l3 (call $stalloc (i32.mul (local.get $l1) (i32.const 1))))
    (block $b (loop $l
    (br_if $b (i32.ge_u (local.get $l4) (local.get $l1)))
    (local.set $l5 (i32.add (local.get $l2) (i32.mul (local.get $l4) (i32.const 0))))
    (local.set $l6 (i32.add (local.get $l3) (i32.mul (local.get $l4) (i32.const 1))))
    (array.get $d0 (local.get $p0) (local.get $l4))
    local.set $l7
    (table.set $st (i32.add (local.get $l6) (i32.const 0)) (local.get $l7))
    (local.set $l4 (i32.add (local.get $l4) (i32.const 1)))
    (br $l)))
    local.get $l3
    local.get $l1
  )
  (func $f2 (export "f2") (param $p0 (ref $d0)) (result i32)
    (local $l1 i32)
    (local $l2 i32)
    (local $l101 i32)
    (local $l102 i32)
    (local $l103 i32)
    (local $l104 i32)
    (local.set $l1 (call $sp))
    (local.set $l2 (call $tsp))
    try
      local.get $p0
      call $h1
      local.set $l102
      local.set $l101
      local.get $l101
      local.get $l102
      call $g2
      local.set $l103
      (local.set $l104 (local.get $l103))
    catch_all
      (call $restore (local.get $l1) (local.get $l2))
      rethrow 0
    end
    (call $restore (local.get $l1) (local.get $l2))
    local.get $l104
  )
  (func $s2 (export "s2") (param $p0 (ref $d0)) (result i32)
    (local $l1 i32)
    (local.set $l1 (call $f2 (local.get $p0)))
    (if (i32.eq (local.get $l1) (i32.const -2147483648)) (then (local.set $l1 (call $parked))))
    local.get $l1
  )
  (func $p0 (export "p0") (param $p0 externref) (result externref)
    (local $l1 externref)
    (global.set $base (call $sp))
    (global.set $tbase (call $tsp))
    (global.set $suspended (i32.const 0))
    (call $spill_check)
    try
      (call_indirect $entries (type $ft0) (local.get $p0) (i32.const 0))
      local.set $l1
    catch_all
      (call $leave) (call $spill_reset)
      rethrow 0
    end
    (call $leave)
    (call $spill_check)
    local.get $l1
  )
  (func $h2 (param $p0 externref) (result (ref null $d1))
    (local $l1 (ref null $d1))
    (if (ref.is_null (local.get $p0)) (then (return (ref.null $d1))))
    (local.set $l1 (array.new_default $d1 (call $js_length (local.get $p0))))
    (drop (call $js_into (local.get $p0) (local.get $l1) (i32.const 0)))
    local.get $l1
  )
  (func $e1 (export "e1") (param $p0 externref) (param $p1 externref) (result externref)
    (local $l1 (ref null $d1))
    (local $l2 (ref $d1))
    (local $l3 externref)
    local.get $p1
    call $h2
    local.set $l1
    (local.set $l2 (ref.as_non_null (local.get $l1)))
    local.get $p0
    local.get $l2
    (call_indirect $entries (type $ft1) (i32.const 1))
    local.set $l3
    local.get $l3
  )
  (func $p1 (export "p1") (param $p0 externref) (param $p1 externref) (result externref)
    (local $l1 externref)
    (global.set $base (call $sp))
    (global.set $tbase (call $tsp))
    (global.set $suspended (i32.const 0))
    (call $spill_check)
    try
      (call $e1 (local.get $p0) (local.get $p1))
      local.set $l1
    catch_all
      (call $leave) (call $spill_reset)
      rethrow 0
    end
    (call $leave)
    (call $spill_check)
    local.get $l1
  )
  (func $p2 (export "p2") (param $p0 externref) (result externref)
    (local $l1 externref)
    (global.set $base (call $sp))
    (global.set $tbase (call $tsp))
    (global.set $suspended (i32.const 0))
    (call $spill_check)
    try
      (call_indirect $entries (type $ft2) (local.get $p0) (i32.const 2))
      local.set $l1
    catch_all
      (call $leave) (call $spill_reset)
      rethrow 0
    end
    (call $leave)
    (call $spill_check)
    local.get $l1
  )
  (func $p3 (export "p3") (param $p0 externref) (param $p1 externref) (result externref)
    (local $l1 externref)
    (global.set $base (call $sp))
    (global.set $tbase (call $tsp))
    (global.set $suspended (i32.const 0))
    (call $spill_check)
    (global.set $pending (i32.const 0))
    try
      (call_indirect $entries (type $ft3) (local.get $p0) (local.get $p1) (i32.const 3))
      local.set $l1
    catch_all
      (call $leave) (call $spill_reset)
      rethrow 0
    end
    (call $leave)
    (if (global.get $pending) (then (global.set $pending (i32.const 0)) (call $spill_reset) (call $throw_pending)))
    (call $spill_check)
    local.get $l1
  )
)
