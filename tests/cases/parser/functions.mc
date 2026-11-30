fn fib(n: Int) -> Int {
    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
}

fn average(xs: Array<Number>) -> Number? {
    if xs.len() == 0 { return nil; }
    let mut total: Number = 0;
    for x in xs { total += x; }
    total / xs.len()
}

fn grade(score: Int) -> String {
    when {
        score >= 90 => "A",
        score >= 75 => "B",
        else => "C",
    }
}

pub fn load(key: String) yields -> String? {
    await fetch(key)
}

fn nothing() {}
