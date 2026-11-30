fn statements(xs: MutArray<Int>, counts: MutMap<String, Int>) {
    let x = 1;
    let mut y: Int = 2;
    y = 3;
    y += 1; y -= 1; y *= 2; y /= 2; y %= 2;
    xs[0] = y;
    self.field = y;
    ;
    while y > 0 { y -= 1; }
    for i in 0..10 { continue; }
    for i in 0..=10 { break; }
    for (k, v) in counts { print(k); }
    for (i, x) in xs.enumerate() {}
    if x == 1 { print("one"); }
    if x == 1 { print("one"); } else if x == 2 { print("two"); } else { print("many"); }
    when x { 1 => print("one"), else => {} }
    { let scoped = 1; }
    return;
}

fn tails() -> Int {
    if true { return 1; }
    let result = when { else => 2 };
    result
}
