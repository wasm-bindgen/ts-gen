;; `tw:table` `dup` and `is_null` under `refs = index`, for a language that
;; can't `table.get`.
(module
  (import "tw:table" "dup" (func $dup (param i32) (result i32)))
  (import "tw:table" "is_null" (func $is_null (param i32) (result i32)))
  (import "tw:table" "copy" (func $copy (param i32 i32 i32)))
{RUNTIME}
  (global (export "test:index") i32 (i32.const 1))

  ;; The argument's slot is the language's, and the result's the bridge's.
  (func (export "app.dup(Any?)") (param $v i32) (result i32)
    (local $d i32)
    (local.set $d (call $dup (local.get $v)))
    (call $tfree (local.get $v) (i32.const 1))
    (local.get $d))

  (func (export "app.isNull(Any?)") (param $v i32) (result i32)
    (local $n i32)
    (local.set $n (call $is_null (local.get $v)))
    (call $tfree (local.get $v) (i32.const 1))
    (local.get $n))

  ;; A null element of a reference run is a null in its own slot, not slot 0.
  (func (export "app.nullAt(arr<Any?>,u32)") (param $base i32) (param $len i32) (param $i i32) (result i32)
    (local $n i32)
    (local.set $n (call $is_null (i32.add (local.get $base) (local.get $i))))
    (call $tfree (local.get $base) (local.get $len))
    (local.get $n))

  ;; A run the language builds: `xs`'s run copied whole, then null (slot 0)
  ;; and the `true` constant one slot at a time.
  (func (export "app.extend(arr<Any?>)") (param $base i32) (param $len i32) (result i32 i32)
    (local $out i32)
    (local.set $out (call $talloc (i32.add (local.get $len) (i32.const 2))))
    (call $copy (local.get $out) (local.get $base) (local.get $len))
    (call $copy (i32.add (local.get $out) (local.get $len)) (i32.const 0) (i32.const 1))
    (call $copy (i32.add (i32.add (local.get $out) (local.get $len)) (i32.const 1))
      (i32.add (global.get $const_base) (i32.const 2)) (i32.const 1))
    (call $tfree (local.get $base) (local.get $len))
    (local.get $out)
    (i32.add (local.get $len) (i32.const 2)))

  ;; `copy` into a slot that isn't the language's: one it freed, and a
  ;; constant. Both write the null already there.
  (func (export "test:copyFreed")
    (local $s i32)
    (local.set $s (call $talloc (i32.const 1)))
    (call $tfree (local.get $s) (i32.const 1))
    (call $copy (local.get $s) (i32.const 0) (i32.const 1)))
  (func (export "test:copyLow")
    (call $copy (i32.add (global.get $const_base) (i32.const 1)) (i32.const 0) (i32.const 1))))
