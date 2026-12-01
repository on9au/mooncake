// A final class with no superclass or interface is a plain table, and every call on it is static.

pub class Point(pub let x: Number, pub let y: Number);

impl Point {
    pub fn length(self) -> Number {
        math.sqrt(self.x * self.x + self.y * self.y)
    }

    pub fn plus(self, other: Point) -> Point {
        Point(self.x + other.x, self.y + other.y)
    }

    pub fn origin() -> Point {
        Point(0, 0)
    }
}

class Counter(start: Int) {
    let mut count: Int = start;
    let label: String = "counter";
}

impl Counter {
    fn bump(self) -> Int {
        self.count += 1;
        self.count
    }
}

let d = Point(3, 4).plus(Point.origin()).length();
let c = Counter(10);
c.bump();
print(d, c.bump(), c.label);

// expect-output: 5	12	counter
