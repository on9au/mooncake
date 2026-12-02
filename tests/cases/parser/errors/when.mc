fn f(x: Int) -> Int {
    let a = when x {
        1 => 10
        2 => 20,
        3 20,
        else => 0,
    };
    let b = specialize x {
        is Circle => 1,
    };
    let c = specialize x {
        else => 1,
        is Circle => 2,
    };
    let d = specialize x {
        1 => 2,
        else => 3,
    };
    let mut e = 0;
    when x {
        1 => e += 1,
        2 => e = 2,
        else => e = x *
            2,
    }
    a
}
