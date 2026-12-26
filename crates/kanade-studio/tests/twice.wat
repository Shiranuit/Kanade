;; An extension written by hand: makes its input as loud as `by` says.
(module (memory (export "memory") 1)
    (data (i32.const 0) "{\"name\":\"twice\",\"about\":\"Louder\",\"inputs\":[{\"name\":\"input\",\"low\":-1},{\"name\":\"by\",\"value\":2,\"high\":4}]}\00")
    (func (export "about") (result i32) i32.const 0)
    (func (export "inputs") (result i32) i32.const 1024)
    (func (export "outputs") (result i32) i32.const 4096)
    (func (export "run") (param $voice i32) (param $n i32) (local $i i32)
        (loop $l
            (f32.store (i32.add (i32.const 4096) (local.get $i)) (f32.mul (f32.load (i32.add (i32.const 1024) (local.get $i))) (f32.load (i32.add (i32.const 1152) (local.get $i)))))
            (local.set $i (i32.add (local.get $i) (i32.const 4)))
            (br_if $l (i32.lt_s (local.get $i) (i32.mul (local.get $n) (i32.const 4)))))))
