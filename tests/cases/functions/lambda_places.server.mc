// Lambdas in the places expressions go: interpolations, immediate calls, field initializers,
// arrays, `when` arms and safe calls.

fn apply(f: fn(Int) -> Int, x: Int) -> Int {
    f(x)
}

fn maybe(give: Bool) -> Array<Int>? {
    if give { [1, 2, 3] } else { nil }
}

class Timer(pub let name: String) {
    pub let onTick: fn(Int) -> String = |n| "$name tick $n";
}

print("got ${apply(|x| x + 1, 2)}");
// expect-output: got 3
print((|x: Int| x * 10)(4));
// expect-output: 40
print(Timer("t").onTick(3));
// expect-output: t tick 3

let mapped = maybe(true)?.map(|x| x + 1);
let none = maybe(false)?.map(|x| x + 1);
print(mapped?.len(), none?.len());
// expect-output: 3	nil

// Each loop iteration's lambda sees that iteration's variable.
let makers: MutArray<fn() -> Int> = [];
for i in 0..3 {
    makers.push(|| i * 100);
}
print(makers[0]!!(), makers[2]!!());
// expect-output: 0	200

let adder = |a: Int| |b: Int| a + b;
print(adder(1)(2));
// expect-output: 3
let flip = when {
    makers.len() > 2 => |x: Int| -x,
    else => |x: Int| x,
};
print(flip(5));
// expect-output: -5
let steps = [|x: Int| x + 1, |x: Int| x * 2];
print(steps[1]!!(4));
// expect-output: 8
let halves: Array<Number> = [1.5, 2.5];
print(halves.fold(0.0, |sum, x| sum + x), [1, 2].fold(0.5, |sum, x| sum + x));
// expect-output: 4	3.5
