// Expressions that need statements of their own: they are hoisted in order, and code after an
// expression that never finishes is dropped.

fn fail(message: String) -> Never {
    panic(message)
}

fn pick(n: Int) -> Int {
    let value = when n {
        0 => return -1,
        1 => {
            let doubled = n * 2;
            doubled
        },
        else => if n > 10 { fail("too big") } else { n },
    };
    value + 100
}

fn countdown(xs: MutArray<Int>) -> Int {
    let mut steps = 0;
    while xs.indexOf(0) == nil {
        xs.push(xs.len() - 3);
        steps += 1;
    }
    steps
}

fn order(log: MutArray<String>) -> String {
    let mut n = 0;
    let first = "${n}";
    let text = "${n} ${{
        n += 1;
        n
    }} ${{
        n += 1;
        log.push("second");
        n
    }}";
    "${first} ${text}"
}

fn classify(n: Int) -> String {
    if n < 0 {
        return when {
            n < -10 => "very negative",
            else => {
                let m = -n;
                "negative ${m}"
            },
        };
    }
    "non-negative"
}

print(pick(0), pick(1), pick(5));
print(classify(-20), classify(-3), classify(4));
let _ = 5;
for x in [1] {
    print(_ + x);
}
let xs: MutArray<Int> = [];
print(countdown(xs), xs.len());
let log: MutArray<String> = [];
print(order(log), log.len());
let nested = if xs.len() > 1 {
    if xs.contains(0) {
        let found = xs.indexOf(0);
        "found ${found}"
    } else {
        "none"
    }
} else {
    "short"
};
print(nested);

// expect-output: -1	102	105
// expect-output: very negative	negative 3	non-negative
// expect-output: 6
// expect-output: 4	4
// expect-output: 0 0 1 2	1
// expect-output: found 3
