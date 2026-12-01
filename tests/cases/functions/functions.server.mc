// Functions: recursion, calls to functions declared later, early returns and procedures.

fn fib(n: Int) -> Int {
    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
}

fn isEven(n: Int) -> Bool {
    if n == 0 { true } else { isOdd(n - 1) }
}

fn isOdd(n: Int) -> Bool {
    if n == 0 { false } else { isEven(n - 1) }
}

fn clamp(x: Number, lo: Number, hi: Number) -> Number {
    if x < lo { lo } else if x > hi { hi } else { x }
}

fn sign(x: Int) -> Int {
    if x < 0 {
        return -1;
    }
    if x == 0 {
        return 0;
    }
    1
}

fn report(label: String, value: Int) {
    if value < 0 {
        print("${label}: negative");
        return;
    }
    print("${label}: ${value}");
}

fn check(ok: Bool) -> Int {
    if ok { 1 } else { panic("not ok") }
}

print(fib(10));
print(isEven(10), isOdd(7));
print(clamp(12, 0, 10), clamp(-3, 0, 10), clamp(2.5, 0, 10));
print(sign(-5), sign(0), sign(9));
report("a", 3);
report("b", -1);
print(check(true));

// expect-output: 55
// expect-output: true	true
// expect-output: 10	0	2.5
// expect-output: -1	0	1
// expect-output: a: 3
// expect-output: b: negative
// expect-output: 1
