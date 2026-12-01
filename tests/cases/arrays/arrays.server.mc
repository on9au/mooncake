// Arrays: 0-based reads and bounds-checked writes, the built-in methods and loops.

let xs: MutArray<Int> = [10, 20, 30];
print(xs[0], xs[2], xs[3], xs.len(), xs.isEmpty());
let i = 1;
xs[i] = 21;
xs[3] = 40;
xs.push(50);
print(xs[1], xs[3], xs[4], xs.first(), xs.last());
print(xs.contains(40), xs.indexOf(40), xs.indexOf(99));
xs.insert(0, 5);
print(xs.removeAt(1), xs.removeAt(99), xs.pop(), xs.len());
for x in xs {
    print("x=$x");
}
for (n, x) in xs.enumerate() {
    print(n, x);
}
for (n, x) in xs.enumerate() {
    print(xs[n] == x);
}
let view: Array<Number> = xs;
print(view.len());
let nested: MutArray<Array<Int>> = [[1, 2], [3]];
print(nested.len());
let empty: MutArray<String> = [];
print(empty.isEmpty(), empty.first());
xs.clear();
print(xs.len());

// expect-output: 10	30	nil	3	false
// expect-output: 21	40	50	10	50
// expect-output: true	3	nil
// expect-output: 10	nil	50	4
// expect-output: x=5
// expect-output: x=21
// expect-output: x=30
// expect-output: x=40
// expect-output: 0	5
// expect-output: 1	21
// expect-output: 2	30
// expect-output: 3	40
// expect-output: true
// expect-output: true
// expect-output: true
// expect-output: true
// expect-output: 4
// expect-output: 2
// expect-output: true	nil
// expect-output: 0
