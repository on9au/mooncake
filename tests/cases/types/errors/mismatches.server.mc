// Values of the wrong type, values that may be nil, and functions whose results don't match
// their signatures.

let xs: MutArray<Int> = [1, 2];
let n: Int = "one";
let first: Int = xs[0];
let ratio: Int = 1.5;
let none: String = nil;
let half: Int = 7 / 2;

fn noResult(x: Int) {
    x + 1
}

fn returnsValue(x: Int) {
    if x > 0 {
        return x;
    }
}

fn missingValue(x: Int) -> Int {
    if x > 0 {
        return;
    }
    x
}

fn emptyBody() -> Int {
}

fn condition(x: Int) -> Int {
    if x { 1 } else { 2 }
}

fn wrongArg() {
    noResult("two");
}
