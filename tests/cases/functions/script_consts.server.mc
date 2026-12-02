// A script's immutable top-level `let`s set to constants are visible inside its items, and are
// defined above them in the output.

fn describe(index: Int) -> String {
    "${NAMES[index] ?: "nobody"} is ${AGE_LIMIT - index} and owes ${DEBT}"
}

fn shadowed(LIMIT: Int) -> Int {
    LIMIT
}

class Counter {
    pub let mut count: Int = START;
}

impl Counter {
    pub fn bump(self) -> Int {
        self.count += STEP;
        if LOUD { self.count * 10 } else { self.count }
    }
}

let NAMES = ["ann", "bob"];
let AGE_LIMIT = 30;
let DEBT = -2.5;
let START = 100;
let STEP = 5;
let LOUD = false;
let LIMIT = 7;
let GRID = [[1, 2], [3]];

print(describe(0), describe(5));
print(shadowed(3), LIMIT, Counter().bump(), GRID[1]?.len() ?: -1);

// expect-output: ann is 30 and owes -2.5	nobody is 25 and owes -2.5
// expect-output: 3	7	105	1
