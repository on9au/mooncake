// Loops over values that can't be iterated, or with the wrong number of names.

let xs: MutArray<Int> = [1, 2];
let ages: MutMap<String, Int> = MutMap();
let pairs = xs.enumerate();
for x in 5 {}
for c in "moon" {}
for (i, x) in xs {}
for entry in ages {}
for (a, b) in 0..3 {}
for (i, x, y) in xs.enumerate() {}
let maybe: Array<Int>? = nil;
for x in maybe {}
