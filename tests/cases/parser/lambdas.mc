// Lambdas and function types.

fn shapes(xs: Array<Int>, done: fn(), check: fn(Int, String) yields -> Bool?, maybe: (fn() -> Int)?) {
    let double = |x| x * 2;
    let typed = |x: Int, y: Int| x + y;
    let nothing = || print("hi");
    let block = |x: Int| -> Int {
        return x;
    };
    let nested = |a| |b| a + b;
    let both = xs.any(|x| x > 1 || x < -1);
    let called = (|x: Int| x)(1);
    xs.forEach(|x| {
        print(x);
    });
}

fn returns() -> fn(Int) -> Int? {
    |x| nil
}
