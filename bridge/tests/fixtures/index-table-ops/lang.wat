;; `tw:table` `dup` and `is_null` under `refs = index`, for a language that
;; can't `table.get`.
(module
  (import "tw:table" "dup" (func $dup (param i32) (result i32)))
  (import "tw:table" "is_null" (func $is_null (param i32) (result i32)))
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
    (local.get $n)))
