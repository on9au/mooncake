// Locals, shadowing, prelude names and control flow in a script.

fn fib(n: Int) -> Int {
    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
}

fn grade(score: Int) -> String {
    when {
        score >= 90 => "A",
        score >= 75 => "B",
        else => "C",
    }
}

let limit = 10;
let mut total = 0;
for i in 0..limit {
    total += fib(i);
}
let limit = limit * 2;               // shadows the first `limit`
while total > limit {
    total -= 1;
    if total == 15 { break; }
}
for (i, x) in [1, 2] {
    print(i, x);
}
print("total ${total}, grade $total ${grade(total)}");
print(math.max(1, math.pi), math.floor(2.5));
