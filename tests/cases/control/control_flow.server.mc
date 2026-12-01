// if and when as statements and values, loops, and blocks with their own scope.

fn grade(score: Int) -> String {
    when {
        score >= 90 => "A",
        score >= 75 => "B",
        else => "C",
    }
}

fn describe(n: Int) -> String {
    when n {
        0 => "zero",
        1, 2 => "small",
        else => {
            let doubled = n * 2;
            "big, doubled ${doubled}"
        }
    }
}

fn flag(b: Bool?) -> String {
    when b {
        true => "yes",
        false => "no",
        nil => "unknown",
    }
}

fn firstOver(xs: Array<Int>, limit: Int) -> Int? {
    for x in xs {
        if x > limit {
            return x;
        }
    }
    nil
}

print(grade(95), grade(80), grade(10));
print(describe(0), describe(2), describe(7));
print(flag(true), flag(false), flag(nil));
print(firstOver([1, 5, 9], 4), firstOver([1], 4));

let x = 1;
let y = {
    let x = 2;
    x * 10
};
print(x, y);

let label = if x > 0 {
    let half = x / 2;
    "positive, half ${half}"
} else {
    "other"
};
print(label);

let mut n = 0;
while n < 10 {
    n += 1;
    if n % 2 == 0 {
        continue;
    }
    if n > 6 {
        break;
    }
    print("odd $n");
}

for i in 0..3 {
    print("up $i");
}
for i in 3..=4 {
    print("to $i");
}

let mut calls = 0;
let both = x > 5 && {
    calls += 1;
    true
};
let either = x > 0 || {
    calls += 1;
    false
};
print(both, either, calls);

when x > 0 {
    true => print("positive"),
    false => print("not positive"),
}

// expect-output: A	B	C
// expect-output: zero	small	big, doubled 14
// expect-output: yes	no	unknown
// expect-output: 5	nil
// expect-output: 1	20
// expect-output: positive, half 0.5
// expect-output: odd 1
// expect-output: odd 3
// expect-output: odd 5
// expect-output: up 0
// expect-output: up 1
// expect-output: up 2
// expect-output: to 3
// expect-output: to 4
// expect-output: false	true	0
// expect-output: positive
