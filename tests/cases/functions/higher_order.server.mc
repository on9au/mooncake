// The prelude's higher-order methods. A lambda written in the call is lowered into the loop;
// any other function value is called from it.

fn isEven(x: Int) -> Bool {
    x % 2 == 0
}

fn log(label: String, value: Int) -> Int {
    print(label);
    value
}

let xs = [5, 2, 8, 3];
let doubled = xs.map(|x| x * 2);
let labels = xs.map(|x| "#$x");
print(doubled[0], doubled[3], labels[1]);
// expect-output: 10	6	#2
let evens = xs.filter(isEven);
print(evens.len(), evens[0], evens[1]);
// expect-output: 2	2	8
print(xs.any(|x| x > 7), xs.all(|x| x > 2), xs.any(isEven));
// expect-output: true	false	true
print(xs.find(|x| x > 4), xs.find(|x| x > 9), xs.findIndex(|x| x == 8), xs.findIndex(isEven));
// expect-output: 5	nil	2	1
print(xs.fold(0, |sum, x| sum + x), xs.fold("", |text, x| "$text$x"));
// expect-output: 18	5283

// A lambda with `return` becomes a function the loop calls.
let small = xs.filter(|x| {
    if x > 4 {
        return false;
    }
    true
});
print(small.len());
// expect-output: 2

xs.forEach(|x| {
    if x > 4 {
        print("big", x);
    }
});
// expect-output: big	5
// expect-output: big	8

let sorted = xs.map(|x| x);
sorted.sort(|a, b| a < b);
print(sorted[0], sorted[1], sorted[2], sorted[3]);
// expect-output: 2	3	5	8

let ages: MutMap<String, Int> = MutMap();
ages["ada"] = 36;
ages["bo"] = 7;
let adults = ages.filter(|name, age| age >= 18);
print(adults.containsKey("ada"), adults.containsKey("bo"));
// expect-output: true	false
ages.forEach(|name, age| {
    if age < 18 {
        print(name);
    }
});
// expect-output: bo

// The receiver is evaluated before the arguments.
let total = [log("receiver", 1)].fold(log("initial", 10), |sum, x| sum + x);
print(total);
// expect-output: receiver
// expect-output: initial
// expect-output: 11

// The value of `forEach`'s lambda is discarded.
let collected: MutArray<Int> = [];
xs.forEach(|x| collected.push(x));
print(collected.len());
// expect-output: 4
