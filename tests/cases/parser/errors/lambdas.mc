// Mistakes around lambdas and function types.

fn either(a: Bool, b: Bool) -> Bool {
    a | b
}

fn later(a: Bool, b: Bool, c: Bool) -> Bool {
    a && b | c
}

fn unclosed() {
    let f = |x, y x + y;
    let g = |x| -> Int x;
    let h: fn(Int -> Int = |x| x;
}
